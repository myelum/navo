//! Computes signed byte, region, section, and symbol deltas between firmware builds.

mod snapshot;

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};

use crate::elf::Elf;
use crate::map::MapModel;
use crate::mdf::RegionTable;

use self::snapshot::{RawSection, RawSymbol, Snapshot};
use super::{Kind, Region, Regions};

/// Default cap for [`FirmwareDiff::top_changed_symbols`].
pub const TOP_CHANGED_LIMIT: usize = 50;

/// Status of a region, section, or symbol across two firmware builds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Removed,
    Grown,
    Shrunk,
    Unchanged,
}

/// Signed byte deltas for one memory region between two builds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegionDelta {
    pub name: String,
    pub status: ChangeKind,
    pub before_used: u64,
    pub after_used: u64,
    pub delta_used: i64,
    pub before_reserved: u64,
    pub after_reserved: u64,
    pub delta_reserved: i64,
    pub before_total: Option<u64>,
    pub after_total: Option<u64>,
    pub delta_total: Option<i64>,
    pub before_free: Option<u64>,
    pub after_free: Option<u64>,
    pub delta_free: Option<i64>,
    pub by_kind_delta: [i64; Kind::COUNT],
}

/// Signed byte delta for one named section between two builds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SectionDelta {
    pub name: String,
    pub region: Option<String>,
    pub kind: Kind,
    pub status: ChangeKind,
    pub before_size: u64,
    pub after_size: u64,
    pub delta: i64,
}

/// Signed byte delta for one symbol between two builds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolDelta {
    pub name: String,
    pub section: Option<String>,
    pub status: ChangeKind,
    pub before_size: u64,
    pub after_size: u64,
    pub delta: i64,
}

/// Firmware build source passed to [`diff_builds`].
#[derive(Debug, Clone, Copy)]
pub enum BuildInput<'a> {
    Elf {
        elf: &'a Elf,
        mdf: Option<&'a RegionTable>,
    },
    Map {
        map: &'a MapModel,
        mdf: Option<&'a RegionTable>,
        elf: Option<&'a Elf>,
    },
}

impl<'a> BuildInput<'a> {
    /// Wraps an ELF build without an external memory definition table.
    #[must_use]
    pub fn elf(elf: &'a Elf) -> Self {
        Self::Elf { elf, mdf: None }
    }

    /// Wraps an ELF build with an optional memory definition table.
    #[must_use]
    pub fn elf_with_mdf(elf: &'a Elf, mdf: Option<&'a RegionTable>) -> Self {
        Self::Elf { elf, mdf }
    }

    /// Wraps a linker map build without companion MDF or ELF files.
    #[must_use]
    pub fn map(map: &'a MapModel) -> Self {
        Self::Map {
            map,
            mdf: None,
            elf: None,
        }
    }

    /// Wraps a linker map build with optional companion MDF and ELF files.
    #[must_use]
    pub fn map_with(map: &'a MapModel, mdf: Option<&'a RegionTable>, elf: Option<&'a Elf>) -> Self {
        Self::Map { map, mdf, elf }
    }
}

/// Complete semantic size comparison between two firmware builds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FirmwareDiff {
    pub total_before_used: u64,
    pub total_after_used: u64,
    pub total_delta_used: i64,
    pub by_kind_delta: [i64; Kind::COUNT],
    pub regions: Vec<RegionDelta>,
    pub sections: Vec<SectionDelta>,
    pub symbols: Vec<SymbolDelta>,
    pub added_symbols: Vec<SymbolDelta>,
    pub removed_symbols: Vec<SymbolDelta>,
    pub top_changed_symbols: Vec<SymbolDelta>,
}

impl FirmwareDiff {
    /// Returns up to `limit` largest positive symbol size regressions (`delta > 0`).
    #[must_use]
    pub fn top_regressions(&self, limit: usize) -> Vec<&SymbolDelta> {
        let mut items: Vec<_> = self.symbols.iter().filter(|s| s.delta > 0).collect();
        items.sort_by(|a, b| b.delta.cmp(&a.delta).then_with(|| a.name.cmp(&b.name)));
        items.truncate(limit);
        items
    }

    /// Returns up to `limit` largest symbol size reductions (`delta < 0`, most negative first).
    #[must_use]
    pub fn top_savings(&self, limit: usize) -> Vec<&SymbolDelta> {
        let mut items: Vec<_> = self.symbols.iter().filter(|s| s.delta < 0).collect();
        items.sort_by(|a, b| a.delta.cmp(&b.delta).then_with(|| a.name.cmp(&b.name)));
        items.truncate(limit);
        items
    }

    /// Returns up to `limit` largest positive section size regressions (`delta > 0`).
    #[must_use]
    pub fn top_section_regressions(&self, limit: usize) -> Vec<&SectionDelta> {
        let mut items: Vec<_> = self.sections.iter().filter(|s| s.delta > 0).collect();
        items.sort_by(|a, b| b.delta.cmp(&a.delta).then_with(|| a.name.cmp(&b.name)));
        items.truncate(limit);
        items
    }

    /// Iterates over all symbols whose size did not change between builds.
    pub fn unchanged_symbols(&self) -> impl Iterator<Item = &SymbolDelta> {
        self.symbols
            .iter()
            .filter(|symbol| symbol.status == ChangeKind::Unchanged)
    }
}

/// Computes `after - before` as a signed 64-bit delta, saturating on `i64` bounds.
#[must_use]
pub fn signed_delta(before: u64, after: u64) -> i64 {
    signed_delta_wide(u128::from(before), u128::from(after))
}

/// Computes per-region signed byte deltas between two [`Regions`] tables.
#[must_use]
pub fn diff_regions(before: &Regions, after: &Regions) -> Vec<RegionDelta> {
    let mut after_map: HashMap<String, &Region> = HashMap::with_capacity(after.items.len());
    for region in &after.items {
        after_map
            .entry(region.name.to_ascii_lowercase())
            .or_insert(region);
    }
    let mut out = Vec::with_capacity(before.items.len().max(after.items.len()));
    let mut seen = HashMap::with_capacity(before.items.len());
    for left in &before.items {
        let key = left.name.to_ascii_lowercase();
        if seen.insert(key.clone(), ()).is_none() {
            out.push(region_delta(Some(left), after_map.get(&key).copied()));
        }
    }
    for right in &after.items {
        if seen.insert(right.name.to_ascii_lowercase(), ()).is_none() {
            out.push(region_delta(None, Some(right)));
        }
    }
    out
}

/// Compares two firmware builds using [`TOP_CHANGED_LIMIT`] for `top_changed_symbols`.
#[must_use]
pub fn diff_builds(before: BuildInput<'_>, after: BuildInput<'_>) -> FirmwareDiff {
    diff_builds_with_limit(before, after, TOP_CHANGED_LIMIT)
}

/// Compares two firmware builds with a custom cap for `top_changed_symbols`.
#[must_use]
pub fn diff_builds_with_limit(
    before: BuildInput<'_>,
    after: BuildInput<'_>,
    top_limit: usize,
) -> FirmwareDiff {
    let (left, right) = (Snapshot::from_input(before), Snapshot::from_input(after));
    let regions = diff_regions(&left.regions, &right.regions);
    let (total_before_used, total_after_used, total_delta_used, by_kind_delta) =
        aggregate_totals(&left.regions, &right.regions);
    let sections = diff_sections(&left.sections, &right.sections);
    let symbols = diff_symbols(&left.symbols, &right.symbols);
    let added_symbols = collect_status(&symbols, ChangeKind::Added, |s| s.after_size);
    let removed_symbols = collect_status(&symbols, ChangeKind::Removed, |s| s.before_size);
    let top_changed_symbols = symbols
        .iter()
        .filter(|s| s.delta != 0)
        .take(top_limit)
        .cloned()
        .collect();
    FirmwareDiff {
        total_before_used,
        total_after_used,
        total_delta_used,
        by_kind_delta,
        regions,
        sections,
        symbols,
        added_symbols,
        removed_symbols,
        top_changed_symbols,
    }
}

struct SizeDiff {
    before_size: u64,
    after_size: u64,
    delta: i64,
    status: ChangeKind,
}

fn region_delta(before: Option<&Region>, after: Option<&Region>) -> RegionDelta {
    let name = after
        .or(before)
        .map_or_else(String::new, |r| r.name.clone());
    let (before_used, after_used) = (before.map_or(0, |r| r.used), after.map_or(0, |r| r.used));
    let delta_used = signed_delta(before_used, after_used);
    let before_reserved = before.and_then(|r| r.reserved).unwrap_or(0);
    let after_reserved = after.and_then(|r| r.reserved).unwrap_or(0);
    let (before_total, after_total) = (before.and_then(|r| r.total), after.and_then(|r| r.total));
    let (before_free, after_free) = (before.and_then(Region::free), after.and_then(Region::free));
    let by_kind_delta = std::array::from_fn(|idx| {
        signed_delta(
            before.map_or(0, |r| r.by_kind[idx]),
            after.map_or(0, |r| r.by_kind[idx]),
        )
    });
    RegionDelta {
        name,
        status: classify_change(before.is_some(), after.is_some(), delta_used),
        before_used,
        after_used,
        delta_used,
        before_reserved,
        after_reserved,
        delta_reserved: signed_delta(before_reserved, after_reserved),
        before_total,
        after_total,
        delta_total: before_total
            .zip(after_total)
            .map(|(b, a)| signed_delta(b, a)),
        before_free,
        after_free,
        delta_free: before_free.zip(after_free).map(|(b, a)| signed_delta(b, a)),
        by_kind_delta,
    }
}

fn aggregate_totals(before: &Regions, after: &Regions) -> (u64, u64, i64, [i64; Kind::COUNT]) {
    let left_used: u128 = before.items.iter().map(|r| u128::from(r.used)).sum();
    let right_used: u128 = after.items.iter().map(|r| u128::from(r.used)).sum();
    let by_kind = std::array::from_fn(|idx| {
        let left: u128 = before
            .items
            .iter()
            .map(|r| u128::from(r.by_kind[idx]))
            .sum();
        let right: u128 = after.items.iter().map(|r| u128::from(r.by_kind[idx])).sum();
        signed_delta_wide(left, right)
    });
    (
        u64::try_from(left_used).unwrap_or(u64::MAX),
        u64::try_from(right_used).unwrap_or(u64::MAX),
        signed_delta_wide(left_used, right_used),
        by_kind,
    )
}

fn diff_sections(
    before: &BTreeMap<String, RawSection>,
    after: &BTreeMap<String, RawSection>,
) -> Vec<SectionDelta> {
    let mut out = diff_named(
        before,
        after,
        |s| s.size,
        |name, left, right, sd| SectionDelta {
            name: name.to_owned(),
            region: right
                .and_then(|s| s.region.clone())
                .or_else(|| left.and_then(|s| s.region.clone())),
            kind: right.or(left).map_or(Kind::Other, |s| s.kind),
            status: sd.status,
            before_size: sd.before_size,
            after_size: sd.after_size,
            delta: sd.delta,
        },
    );
    out.sort_by(|a, b| cmp_by_impact(a.delta, &a.name, b.delta, &b.name));
    out
}

fn diff_symbols(
    before: &BTreeMap<String, RawSymbol>,
    after: &BTreeMap<String, RawSymbol>,
) -> Vec<SymbolDelta> {
    let mut out = diff_named(
        before,
        after,
        |s| s.size,
        |name, left, right, sd| SymbolDelta {
            name: name.to_owned(),
            section: right
                .and_then(|s| s.section.clone())
                .or_else(|| left.and_then(|s| s.section.clone())),
            status: sd.status,
            before_size: sd.before_size,
            after_size: sd.after_size,
            delta: sd.delta,
        },
    );
    out.sort_by(|a, b| cmp_by_impact(a.delta, &a.name, b.delta, &b.name));
    out
}

fn diff_named<V, Out>(
    before: &BTreeMap<String, V>,
    after: &BTreeMap<String, V>,
    size_of: impl Fn(&V) -> u64,
    build: impl Fn(&str, Option<&V>, Option<&V>, SizeDiff) -> Out,
) -> Vec<Out> {
    let make = |name: &str, left: Option<&V>, right: Option<&V>| {
        let (before_size, after_size) = (left.map_or(0, &size_of), right.map_or(0, &size_of));
        let delta = signed_delta(before_size, after_size);
        let status = classify_change(left.is_some(), right.is_some(), delta);
        build(
            name,
            left,
            right,
            SizeDiff {
                before_size,
                after_size,
                delta,
                status,
            },
        )
    };
    let mut out: Vec<Out> = before
        .iter()
        .map(|(name, left)| make(name, Some(left), after.get(name)))
        .collect();
    out.extend(
        after
            .iter()
            .filter(|(name, _)| !before.contains_key(*name))
            .map(|(name, right)| make(name, None, Some(right))),
    );
    out
}

fn collect_status(
    symbols: &[SymbolDelta],
    status: ChangeKind,
    weight: impl Fn(&SymbolDelta) -> u64,
) -> Vec<SymbolDelta> {
    let mut items: Vec<_> = symbols
        .iter()
        .filter(|s| s.status == status)
        .cloned()
        .collect();
    items.sort_by(|a, b| weight(b).cmp(&weight(a)).then_with(|| a.name.cmp(&b.name)));
    items
}

fn classify_change(in_before: bool, in_after: bool, delta: i64) -> ChangeKind {
    match (in_before, in_after) {
        (false, true) => ChangeKind::Added,
        (true, false) => ChangeKind::Removed,
        _ if delta > 0 => ChangeKind::Grown,
        _ if delta < 0 => ChangeKind::Shrunk,
        _ => ChangeKind::Unchanged,
    }
}

fn cmp_by_impact(a_delta: i64, a_name: &str, b_delta: i64, b_name: &str) -> Ordering {
    b_delta
        .unsigned_abs()
        .cmp(&a_delta.unsigned_abs())
        .then_with(|| b_delta.cmp(&a_delta))
        .then_with(|| a_name.cmp(b_name))
}

/// Computes `after - before` across wide unsigned totals, clamping safely to `i64`.
fn signed_delta_wide(before: u128, after: u128) -> i64 {
    if after >= before {
        i64::try_from(after - before).unwrap_or(i64::MAX)
    } else {
        match i64::try_from(before - after) {
            Ok(mag) => -mag,
            Err(_) => i64::MIN,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_delta_handles_64bit_extremes_without_overflow() {
        assert_eq!(signed_delta(100, 140), 40);
        assert_eq!(signed_delta(140, 100), -40);
        assert_eq!(signed_delta(42, 42), 0);
        assert_eq!(signed_delta(0, i64::MAX as u64), i64::MAX);
        assert_eq!(signed_delta(0, u64::MAX), i64::MAX);
        assert_eq!(signed_delta((i64::MAX as u64) + 1, 0), i64::MIN);
        assert_eq!(signed_delta(u64::MAX, 0), i64::MIN);
        assert_eq!(signed_delta(u64::MAX, u64::MAX), 0);
        assert_eq!(signed_delta(u64::MAX - 5, u64::MAX), 5);
        assert_eq!(signed_delta(u64::MAX, u64::MAX - 5), -5);
    }

    #[test]
    fn impact_ordering_handles_i64_min_without_panic() {
        assert_eq!(
            cmp_by_impact(i64::MIN, "a", i64::MAX, "b"),
            Ordering::Less,
            "i64::MIN has unsigned magnitude 2^63 > i64::MAX (2^63 - 1)"
        );
        assert_eq!(
            cmp_by_impact(100, "a", -100, "b"),
            Ordering::Less,
            "positive regression ranks ahead of equal-magnitude saving"
        );
    }
}
