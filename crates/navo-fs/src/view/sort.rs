use std::cmp::Ordering;
use std::ops::Range;

use crate::{CancelToken, EntryKind, FsEntry};

use super::natural::{NaturalArena, NaturalRef, natural_cmp};
use super::{SortBy, SortKey};

const CHECK_EVERY: usize = 4_096;
const INLINE_EXT_CAP: usize = 8;
const EXT_SPILLED: u8 = u8::MAX;

/// Shared buffers for extension sorting: spilled long extensions and natural-order keys.
#[derive(Default)]
struct ExtArena {
    text: String,
    spills: Vec<Range<usize>>,
    natural: NaturalArena,
}

impl ExtArena {
    fn store_ext(&mut self, lower: &str, is_file: bool) -> (u8, [u8; INLINE_EXT_CAP]) {
        let mut inline = [0u8; INLINE_EXT_CAP];
        if !is_file {
            return (0, inline);
        }
        let Some(dot) = lower.rfind('.').filter(|&dot| dot > 0) else {
            return (0, inline);
        };
        let ext = &lower[dot + 1..];
        let bytes = ext.as_bytes();
        if bytes.len() <= INLINE_EXT_CAP {
            inline[..bytes.len()].copy_from_slice(bytes);
            return (u8::try_from(bytes.len()).unwrap_or(0), inline);
        }
        let start = self.text.len();
        self.text.push_str(ext);
        let spill = u32::try_from(self.spills.len()).unwrap_or(u32::MAX);
        self.spills.push(start..self.text.len());
        inline[..4].copy_from_slice(&spill.to_ne_bytes());
        (EXT_SPILLED, inline)
    }

    fn ext_bytes<'a>(&'a self, key: &'a ExtKey) -> &'a [u8] {
        if key.ext_len != EXT_SPILLED {
            return &key.ext_inline[..usize::from(key.ext_len)];
        }
        let spill = u32::from_ne_bytes([
            key.ext_inline[0],
            key.ext_inline[1],
            key.ext_inline[2],
            key.ext_inline[3],
        ]);
        self.spills
            .get(spill as usize)
            .map_or(b"", |range| self.text[range.clone()].as_bytes())
    }
}

struct NameKey {
    is_file: bool,
    natural: NaturalRef,
    index: u32,
}

struct ExtKey {
    natural: NaturalRef,
    ext_inline: [u8; INLINE_EXT_CAP],
    is_file: bool,
    ext_len: u8,
    index: u32,
}

#[derive(Clone, Copy)]
struct PrimaryRow {
    is_file: bool,
    primary: Primary,
    index: u32,
}

#[derive(Default)]
struct TieScratch {
    lower_a: String,
    lower_b: String,
    natural: NaturalArena,
    tied: Vec<(NaturalRef, u32)>,
}

/// Appends the lowercase form of `text` to `out` without allocating per entry.
///
/// Uses the vectorized ASCII path whenever possible and preserves `str::to_lowercase()`
/// semantics (including Greek final sigma) for non-ASCII names.
fn push_lower(out: &mut String, text: &str) {
    if text.is_ascii() {
        let start = out.len();
        out.push_str(text);
        out[start..].make_ascii_lowercase();
        return;
    }
    if text.contains('Σ') {
        out.push_str(&text.to_lowercase());
        return;
    }
    out.reserve(text.len());
    for ch in text.chars() {
        if ch.is_ascii() {
            out.push(ch.to_ascii_lowercase());
        } else {
            out.extend(ch.to_lowercase());
        }
    }
}

pub fn sort_order(
    rows: &[FsEntry],
    key: SortKey,
    folders_first: bool,
    cancel: &CancelToken,
) -> Option<Vec<u32>> {
    let _span = tracing::debug_span!("listing.sort").entered();
    match key.by {
        SortBy::Name => name_order(rows, key.descending, folders_first, cancel),
        SortBy::Ext => ext_order(rows, key.descending, folders_first, cancel),
        SortBy::Size | SortBy::Date => primary_order(rows, key, folders_first, cancel),
    }
}

fn name_order(
    rows: &[FsEntry],
    descending: bool,
    folders_first: bool,
    cancel: &CancelToken,
) -> Option<Vec<u32>> {
    let mut keys = Vec::with_capacity(rows.len());
    let mut natural = NaturalArena::default();
    let mut lower = String::with_capacity(128);
    for (at, entry) in rows.iter().enumerate() {
        if at % CHECK_EVERY == 0 && cancel.is_cancelled() {
            return None;
        }
        lower.clear();
        push_lower(&mut lower, &entry.name.display());
        keys.push(NameKey {
            is_file: is_file(entry),
            natural: natural.add(&lower),
            index: u32::try_from(at).ok()?,
        });
    }
    keys.sort_unstable_by(|a, b| {
        let groups = group_order(a.is_file, b.is_file, folders_first);
        groups.then_with(|| {
            let by_name = maybe_reverse(natural.compare(&a.natural, &b.natural), descending);
            by_name.then_with(|| a.index.cmp(&b.index))
        })
    });
    if cancel.is_cancelled() {
        return None;
    }
    Some(keys.into_iter().map(|row| row.index).collect())
}

fn ext_order(
    rows: &[FsEntry],
    descending: bool,
    folders_first: bool,
    cancel: &CancelToken,
) -> Option<Vec<u32>> {
    let mut keys = Vec::with_capacity(rows.len());
    let mut arena = ExtArena::default();
    let mut lower = String::with_capacity(128);
    for (at, entry) in rows.iter().enumerate() {
        if at % CHECK_EVERY == 0 && cancel.is_cancelled() {
            return None;
        }
        lower.clear();
        push_lower(&mut lower, &entry.name.display());
        let file = is_file(entry);
        let (ext_len, ext_inline) = arena.store_ext(&lower, file);
        keys.push(ExtKey {
            natural: arena.natural.add(&lower),
            ext_inline,
            is_file: file,
            ext_len,
            index: u32::try_from(at).ok()?,
        });
    }
    keys.sort_unstable_by(|a, b| {
        let groups = group_order(a.is_file, b.is_file, folders_first);
        groups.then_with(|| {
            let by_ext = arena
                .ext_bytes(a)
                .cmp(arena.ext_bytes(b))
                .then_with(|| arena.natural.compare(&a.natural, &b.natural));
            maybe_reverse(by_ext, descending).then_with(|| a.index.cmp(&b.index))
        })
    });
    if cancel.is_cancelled() {
        return None;
    }
    Some(keys.into_iter().map(|row| row.index).collect())
}

fn primary_order(
    rows: &[FsEntry],
    key: SortKey,
    folders_first: bool,
    cancel: &CancelToken,
) -> Option<Vec<u32>> {
    let mut keys = Vec::with_capacity(rows.len());
    for (at, entry) in rows.iter().enumerate() {
        if at % CHECK_EVERY == 0 && cancel.is_cancelled() {
            return None;
        }
        keys.push(PrimaryRow {
            is_file: is_file(entry),
            primary: primary_key(entry, key.by),
            index: u32::try_from(at).ok()?,
        });
    }
    keys.sort_unstable_by(|a, b| {
        let groups = group_order(a.is_file, b.is_file, folders_first);
        groups.then_with(|| maybe_reverse(a.primary.cmp(&b.primary), key.descending))
    });
    if cancel.is_cancelled() {
        return None;
    }
    resolve_primary_ties(rows, &keys, folders_first, cancel)
}

fn resolve_primary_ties(
    rows: &[FsEntry],
    keys: &[PrimaryRow],
    folders_first: bool,
    cancel: &CancelToken,
) -> Option<Vec<u32>> {
    let mut order = Vec::with_capacity(keys.len());
    let mut scratch = TieScratch::default();
    let mut start = 0;
    while start < keys.len() {
        let first = keys[start];
        let mut end = start + 1;
        while end < keys.len() && same_bucket(first, keys[end], folders_first) {
            end += 1;
        }
        if !emit_tie_run(rows, &keys[start..end], &mut scratch, &mut order, cancel) {
            return None;
        }
        start = end;
    }
    Some(order)
}

fn emit_tie_run(
    rows: &[FsEntry],
    run: &[PrimaryRow],
    scratch: &mut TieScratch,
    order: &mut Vec<u32>,
    cancel: &CancelToken,
) -> bool {
    match run {
        [only] => {
            order.push(only.index);
            return true;
        }
        [first, second] => {
            emit_pair_tie(rows, first.index, second.index, scratch, order);
            return true;
        }
        _ => {}
    }
    if cancel.is_cancelled() {
        return false;
    }
    scratch.tied.clear();
    for (offset, row) in run.iter().enumerate() {
        if offset % CHECK_EVERY == 0 && cancel.is_cancelled() {
            return false;
        }
        scratch.lower_a.clear();
        push_lower(
            &mut scratch.lower_a,
            &rows[row.index as usize].name.display(),
        );
        let natural = scratch.natural.add(&scratch.lower_a);
        scratch.tied.push((natural, row.index));
    }
    scratch.tied.sort_unstable_by(|a, b| {
        scratch
            .natural
            .compare(&a.0, &b.0)
            .then_with(|| a.1.cmp(&b.1))
    });
    order.extend(scratch.tied.iter().map(|&(_, index)| index));
    true
}

fn emit_pair_tie(rows: &[FsEntry], a: u32, b: u32, scratch: &mut TieScratch, order: &mut Vec<u32>) {
    scratch.lower_a.clear();
    push_lower(&mut scratch.lower_a, &rows[a as usize].name.display());
    scratch.lower_b.clear();
    push_lower(&mut scratch.lower_b, &rows[b as usize].name.display());
    let cmp = natural_cmp(&scratch.lower_a, &scratch.lower_b).then_with(|| a.cmp(&b));
    if cmp == Ordering::Greater {
        order.push(b);
        order.push(a);
    } else {
        order.push(a);
        order.push(b);
    }
}

fn group_order(a_file: bool, b_file: bool, folders_first: bool) -> Ordering {
    if folders_first {
        a_file.cmp(&b_file)
    } else {
        Ordering::Equal
    }
}

fn maybe_reverse(ordering: Ordering, descending: bool) -> Ordering {
    if descending {
        ordering.reverse()
    } else {
        ordering
    }
}

fn same_bucket(a: PrimaryRow, b: PrimaryRow, folders_first: bool) -> bool {
    (!folders_first || a.is_file == b.is_file) && a.primary == b.primary
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Primary {
    Size(u64),
    Date(Option<i64>),
}

fn primary_key(entry: &FsEntry, by: SortBy) -> Primary {
    match by {
        SortBy::Size => Primary::Size(entry.size),
        SortBy::Date => Primary::Date(entry.modified_ms),
        SortBy::Name | SortBy::Ext => Primary::Size(0),
    }
}

fn is_file(entry: &FsEntry) -> bool {
    entry.kind != EntryKind::Folder
}

#[cfg(test)]
mod tests;
