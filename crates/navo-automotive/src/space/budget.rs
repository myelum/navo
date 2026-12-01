//! Computes per-region memory budgets, overflow status, gaps, and top consumers.

use std::cmp::Reverse;

use super::{Block, Group, Kind, Region, Regions};

/// A contiguous unallocated address span inside a memory region.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FreeSpan {
    pub start: u64,
    pub size: u64,
}

impl FreeSpan {
    /// Returns the exclusive end address of this span, saturating on `u64::MAX`.
    #[must_use]
    pub fn end(self) -> u64 {
        self.start.saturating_add(self.size)
    }
}

/// One top memory consumer within a region budget.
#[derive(Debug, Clone, PartialEq)]
pub struct Consumer {
    pub name: String,
    pub bytes: u64,
    pub by_kind: [u64; Kind::COUNT],
    pub share_of_region: Option<f64>,
    pub share_of_used: Option<f64>,
}

/// Capacity, overflow, fragmentation, and top-consumer summary for a memory region.
#[derive(Debug, Clone, PartialEq)]
pub struct RegionBudget {
    pub name: String,
    pub used: u64,
    pub fill: u64,
    pub reserved: u64,
    pub total: Option<u64>,
    pub free: Option<u64>,
    /// Signed remaining capacity (`total - (used + reserved)`), negative on overflow.
    pub headroom: Option<i64>,
    /// True when `used + reserved > total`.
    pub overflow: bool,
    /// Bytes past `total` when overflowing, or `0` otherwise.
    pub overflow_bytes: u64,
    pub used_pct: Option<f64>,
    pub free_pct: Option<f64>,
    pub reserved_pct: Option<f64>,
    /// Number of inter-section gaps between consecutive placed blocks.
    pub gap_count: usize,
    /// Total bytes across inter-section gaps.
    pub gap_bytes: u64,
    /// Largest contiguous unallocated address span inside the region.
    pub largest_free_span: Option<FreeSpan>,
    /// All inter-section alignment/fragmentation gaps in ascending address order.
    pub gaps: Vec<FreeSpan>,
    /// Top consumers by byte footprint (populated via [`RegionBudget::with_top_consumers`]).
    pub top_consumers: Vec<Consumer>,
}

struct CapacityMetrics {
    free: Option<u64>,
    headroom: Option<i64>,
    overflow: bool,
    overflow_bytes: u64,
    used_pct: Option<f64>,
    free_pct: Option<f64>,
    reserved_pct: Option<f64>,
}

/// Computes the [`RegionBudget`] for a single [`Region`].
#[must_use]
pub fn region_budget(region: &Region) -> RegionBudget {
    RegionBudget::for_region(region)
}

/// Computes [`RegionBudget`] entries for every region in [`Regions`].
#[must_use]
pub fn region_budgets(regions: &Regions) -> Vec<RegionBudget> {
    regions.items.iter().map(RegionBudget::for_region).collect()
}

impl RegionBudget {
    /// Builds capacity, overflow, and gap metrics from a single [`Region`].
    #[must_use]
    pub fn for_region(region: &Region) -> Self {
        let reserved = region.reserved.unwrap_or(0);
        let fill = region.by_kind[Kind::Fill.index()];
        let cap = capacity_metrics(region.used, reserved, region.total);
        let occupied = merged_occupied_spans(&region.blocks);
        let gaps = intersection_gaps(&occupied);
        let gap_bytes = gaps
            .iter()
            .fold(0u64, |sum, span| sum.saturating_add(span.size));
        let largest_free_span = largest_free_in_region(region, &occupied, &gaps);
        Self {
            name: region.name.clone(),
            used: region.used,
            fill,
            reserved,
            total: region.total,
            free: cap.free,
            headroom: cap.headroom,
            overflow: cap.overflow,
            overflow_bytes: cap.overflow_bytes,
            used_pct: cap.used_pct,
            free_pct: cap.free_pct,
            reserved_pct: cap.reserved_pct,
            gap_count: gaps.len(),
            gap_bytes,
            largest_free_span,
            gaps,
            top_consumers: Vec::new(),
        }
    }

    /// Attaches up to `limit` largest non-empty consumers from grouped region ownership.
    #[must_use]
    pub fn with_top_consumers(mut self, groups: &[Group], limit: usize) -> Self {
        self.top_consumers = build_consumers(groups, self.used, self.total, limit);
        self
    }
}

/// Computes free bytes, signed headroom, overflow status, and percentages in `u128`/`i128`.
fn capacity_metrics(used: u64, reserved: u64, total: Option<u64>) -> CapacityMetrics {
    let Some(total) = total else {
        return CapacityMetrics {
            free: None,
            headroom: None,
            overflow: false,
            overflow_bytes: 0,
            used_pct: None,
            free_pct: None,
            reserved_pct: None,
        };
    };
    let taken = u128::from(used) + u128::from(reserved);
    let total_wide = u128::from(total);
    let overflow = taken > total_wide;
    let overflow_bytes = if overflow {
        u64::try_from(taken - total_wide).unwrap_or(u64::MAX)
    } else {
        0
    };
    let free_bytes = if overflow {
        0
    } else {
        u64::try_from(total_wide - taken).unwrap_or(0)
    };
    let headroom = signed_headroom(total_wide, taken);
    CapacityMetrics {
        free: Some(free_bytes),
        headroom: Some(headroom),
        overflow,
        overflow_bytes,
        used_pct: percentage(used, total),
        free_pct: percentage(free_bytes, total),
        reserved_pct: percentage(reserved, total),
    }
}

/// Returns `total - taken` clamped safely to `i64`.
fn signed_headroom(total: u128, taken: u128) -> i64 {
    if total >= taken {
        i64::try_from(total - taken).unwrap_or(i64::MAX)
    } else {
        match i64::try_from(taken - total) {
            Ok(excess) => -excess,
            Err(_) => i64::MIN,
        }
    }
}

fn percentage(part: u64, whole: u64) -> Option<f64> {
    (whole > 0).then(|| (part as f64) * 100.0 / (whole as f64))
}

/// Merges non-fill, non-empty blocks into sorted, non-overlapping half-open `u128` intervals.
fn merged_occupied_spans(blocks: &[Block]) -> Vec<(u128, u128)> {
    let mut raw: Vec<(u128, u128)> = blocks
        .iter()
        .filter(|block| block.kind != Kind::Fill && block.size > 0)
        .map(|block| {
            let start = u128::from(block.start);
            (start, start + u128::from(block.size))
        })
        .collect();
    raw.sort_unstable();
    let mut merged: Vec<(u128, u128)> = Vec::with_capacity(raw.len());
    for (start, end) in raw {
        match merged.last_mut() {
            Some((_, last_end)) if start <= *last_end => *last_end = (*last_end).max(end),
            _ => merged.push((start, end)),
        }
    }
    merged
}

/// Collects address-space holes strictly between consecutive occupied intervals.
fn intersection_gaps(occupied: &[(u128, u128)]) -> Vec<FreeSpan> {
    let mut gaps = Vec::new();
    for pair in occupied.windows(2) {
        let gap_start = pair[0].1;
        let gap_end = pair[1].0;
        if gap_end > gap_start
            && let Ok(start) = u64::try_from(gap_start)
        {
            let size = u64::try_from(gap_end - gap_start).unwrap_or(u64::MAX);
            gaps.push(FreeSpan { start, size });
        }
    }
    gaps
}

/// Finds the largest contiguous free span inside a declared region window, or among gaps.
fn largest_free_in_region(
    region: &Region,
    occupied: &[(u128, u128)],
    gaps: &[FreeSpan],
) -> Option<FreeSpan> {
    if region.total == Some(0) {
        return None;
    }
    let (Some(start), Some(total)) = (region.start, region.total) else {
        return gaps.iter().copied().fold(None, pick_larger);
    };
    let win_start = u128::from(start);
    let win_end = win_start + u128::from(total);
    let mut cursor = win_start;
    let mut best: Option<FreeSpan> = None;
    for &(occ_start, occ_end) in occupied {
        if occ_end <= win_start {
            continue;
        }
        if occ_start >= win_end {
            break;
        }
        if occ_start > cursor {
            best = consider_wide_span(best, cursor, occ_start);
        }
        cursor = cursor.max(occ_end.min(win_end));
    }
    if win_end > cursor {
        best = consider_wide_span(best, cursor, win_end);
    }
    best
}

fn consider_wide_span(best: Option<FreeSpan>, start: u128, end: u128) -> Option<FreeSpan> {
    let Ok(span_start) = u64::try_from(start) else {
        return best;
    };
    let size = u64::try_from(end.saturating_sub(start)).unwrap_or(u64::MAX);
    if size == 0 {
        return best;
    }
    pick_larger(
        best,
        FreeSpan {
            start: span_start,
            size,
        },
    )
}

fn pick_larger(best: Option<FreeSpan>, candidate: FreeSpan) -> Option<FreeSpan> {
    match best {
        Some(current) if current.size >= candidate.size => Some(current),
        _ => Some(candidate),
    }
}

fn build_consumers(groups: &[Group], used: u64, total: Option<u64>, limit: usize) -> Vec<Consumer> {
    if limit == 0 {
        return Vec::new();
    }
    let mut active: Vec<&Group> = groups.iter().filter(|group| group.bytes > 0).collect();
    active.sort_by(|a, b| {
        Reverse(a.bytes)
            .cmp(&Reverse(b.bytes))
            .then_with(|| a.name.cmp(&b.name))
    });
    active
        .into_iter()
        .take(limit)
        .map(|group| Consumer {
            name: group.name.clone(),
            bytes: group.bytes,
            by_kind: group.by_kind,
            share_of_region: total.and_then(|cap| percentage(group.bytes, cap)),
            share_of_used: percentage(group.bytes, used),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::space::{OwnerRef, RegionSource};

    fn synthetic_region(
        start: Option<u64>,
        total: Option<u64>,
        reserved: Option<u64>,
        blocks: Vec<(u64, u64, Kind)>,
    ) -> Region {
        let mut by_kind = [0u64; Kind::COUNT];
        let mut used = 0u64;
        let blocks = blocks
            .into_iter()
            .enumerate()
            .map(|(idx, (addr, size, kind))| {
                if kind != Kind::Fill {
                    used = used.saturating_add(size);
                }
                by_kind[kind.index()] = by_kind[kind.index()].saturating_add(size);
                Block {
                    start: addr,
                    size,
                    kind,
                    owner: OwnerRef::ElfSection(idx),
                }
            })
            .collect();
        Region {
            name: "FLASH".to_owned(),
            start,
            start_estimated: false,
            total,
            chip: None,
            reserved,
            used,
            by_kind,
            blocks,
            source: RegionSource::Mdf,
        }
    }

    #[test]
    fn high_64bit_addresses_compute_gaps_without_overflow() {
        let base = u64::MAX - 0xFFF;
        let region = synthetic_region(
            Some(base),
            Some(0x1000),
            None,
            vec![
                (base, 0x100, Kind::Code),
                (base + 0x140, 0x200, Kind::Rodata),
            ],
        );
        let budget = region_budget(&region);
        assert!(!budget.overflow);
        assert_eq!(budget.free, Some(0x1000 - 0x300));
        assert_eq!(budget.headroom, Some(0xD00));
        assert_eq!(budget.gap_count, 1);
        assert_eq!(budget.gap_bytes, 0x40);
        assert_eq!(
            budget.gaps,
            vec![FreeSpan {
                start: base + 0x100,
                size: 0x40
            }]
        );
        assert_eq!(
            budget.largest_free_span,
            Some(FreeSpan {
                start: base + 0x340,
                size: 0x1000 - 0x340,
            })
        );
    }

    #[test]
    fn huge_overflow_saturates_headroom_safely() {
        let mut region = synthetic_region(Some(0), Some(100), Some(u64::MAX), Vec::new());
        region.used = u64::MAX;
        let budget = region_budget(&region);
        assert!(budget.overflow);
        assert_eq!(budget.overflow_bytes, u64::MAX);
        assert_eq!(budget.free, Some(0));
        assert_eq!(budget.headroom, Some(i64::MIN));
    }

    #[test]
    fn zero_capacity_region_avoids_nan_percentages() {
        let empty = synthetic_region(Some(0x1000), Some(0), None, Vec::new());
        let b_empty = region_budget(&empty);
        assert!(!b_empty.overflow);
        assert_eq!(b_empty.headroom, Some(0));
        assert_eq!(b_empty.used_pct, None);
        assert_eq!(b_empty.free_pct, None);
        assert_eq!(b_empty.largest_free_span, None);

        let over = synthetic_region(Some(0x1000), Some(0), None, vec![(0x1000, 16, Kind::Code)]);
        let b_over = region_budget(&over);
        assert!(b_over.overflow);
        assert_eq!(b_over.overflow_bytes, 16);
        assert_eq!(b_over.headroom, Some(-16));
        assert_eq!(b_over.used_pct, None);
    }
}
