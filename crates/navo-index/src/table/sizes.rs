//! Packed per-slot byte sizes: inline `u32` for sizes `< u32::MAX` and a sparse sorted
//! overflow table for `>= u32::MAX` (4 GiB - 1 and above).

use std::collections::TryReserveError;

use super::compact::Remap;
use super::growth::{grow_column, trim_column};

const LARGE_SENTINEL: u32 = u32::MAX;
const MIN_LARGE_GROWTH: usize = 64;

fn grow_large(large: &mut Vec<(u32, u64)>) {
    if large.len() == large.capacity() {
        large.reserve_exact((large.len() / 8).max(MIN_LARGE_GROWTH));
    }
}

/// Per-slot byte counts packed as `u32` inline with sparse `u64` overflow.
#[derive(Debug, Clone, Default)]
pub(crate) struct SizeColumn {
    lo: Vec<u32>,
    /// Sorted by slot id; holds `(id, bytes)` for every slot where `lo[id] == LARGE_SENTINEL`.
    large: Vec<(u32, u64)>,
}

impl SizeColumn {
    pub(super) fn with_capacity(entries: usize) -> Self {
        Self {
            lo: Vec::with_capacity(entries),
            large: Vec::new(),
        }
    }

    /// Reserves exact inline storage for `entries` slots during snapshot streaming.
    pub(crate) fn try_with_capacity(entries: usize) -> Result<Self, TryReserveError> {
        let mut lo = Vec::new();
        lo.try_reserve_exact(entries)?;
        Ok(Self {
            lo,
            large: Vec::new(),
        })
    }

    pub(super) fn len(&self) -> usize {
        self.lo.len()
    }

    /// Appends one slot during snapshot streaming, growing overflow fallibly when needed.
    pub(crate) fn push_exact(&mut self, value: u64) -> Result<(), TryReserveError> {
        let id = self.lo.len() as u32;
        if value < u64::from(LARGE_SENTINEL) {
            self.lo.push(value as u32);
            return Ok(());
        }
        self.lo.push(LARGE_SENTINEL);
        if self.large.len() == self.large.capacity() {
            self.large
                .try_reserve_exact((self.large.len() / 8).max(MIN_LARGE_GROWTH))?;
        }
        self.large.push((id, value));
        Ok(())
    }

    pub(super) fn push(&mut self, value: u64) {
        let id = self.lo.len() as u32;
        grow_column(&mut self.lo);
        if value < u64::from(LARGE_SENTINEL) {
            self.lo.push(value as u32);
            return;
        }
        self.lo.push(LARGE_SENTINEL);
        grow_large(&mut self.large);
        self.large.push((id, value));
    }

    pub(super) fn get(&self, id: u32) -> Option<u64> {
        let raw = *self.lo.get(id as usize)?;
        if raw != LARGE_SENTINEL {
            return Some(u64::from(raw));
        }
        Some(self.lookup_large(id))
    }

    pub(super) fn at(&self, id: u32) -> u64 {
        self.get(id).unwrap_or(0)
    }

    pub(super) fn set(&mut self, id: u32, value: u64) -> u64 {
        let at = id as usize;
        let Some(&raw) = self.lo.get(at) else {
            return 0;
        };
        let old = if raw != LARGE_SENTINEL {
            u64::from(raw)
        } else {
            self.lookup_large(id)
        };
        if value < u64::from(LARGE_SENTINEL) {
            self.lo[at] = value as u32;
            if raw == LARGE_SENTINEL {
                self.remove_large(id);
            }
        } else {
            self.lo[at] = LARGE_SENTINEL;
            self.put_large(id, value);
        }
        old
    }

    pub(super) fn add_saturating(&mut self, id: u32, delta: u64) {
        let at = id as usize;
        let Some(&raw) = self.lo.get(at) else {
            return;
        };
        if raw != LARGE_SENTINEL {
            let sum = u64::from(raw).saturating_add(delta);
            if sum < u64::from(LARGE_SENTINEL) {
                self.lo[at] = sum as u32;
                return;
            }
            self.lo[at] = LARGE_SENTINEL;
            self.put_large(id, sum);
            return;
        }
        let next = self.lookup_large(id).saturating_add(delta);
        self.put_large(id, next);
    }

    pub(super) fn sub_saturating(&mut self, id: u32, delta: u64) {
        let at = id as usize;
        let Some(&raw) = self.lo.get(at) else {
            return;
        };
        if raw != LARGE_SENTINEL {
            let next = u64::from(raw).saturating_sub(delta);
            self.lo[at] = next as u32;
            return;
        }
        let next = self.lookup_large(id).saturating_sub(delta);
        if next < u64::from(LARGE_SENTINEL) {
            self.lo[at] = next as u32;
            self.remove_large(id);
        } else {
            self.put_large(id, next);
        }
    }

    /// Zeros every slot selected by `counts`, pruning cleared overflow entries in one pass.
    pub(super) fn zero_folders(
        &mut self,
        counts: &[(u32, [u32; 2])],
        is_cleared: impl Fn(u32) -> bool,
    ) {
        for &(id, _) in counts {
            if let Some(slot) = self.lo.get_mut(id as usize) {
                *slot = 0;
            }
        }
        if !self.large.is_empty() {
            self.large.retain(|&(slot, _)| !is_cleared(slot));
        }
    }

    pub(super) fn compact(&mut self, map: &Remap, live: usize) {
        let mut lo = Vec::with_capacity(live);
        lo.extend(
            (0u32..)
                .zip(&self.lo)
                .filter(|&(id, _)| map.get(id).is_some())
                .map(|(_, &raw)| raw),
        );
        self.lo = lo;
        self.large.retain_mut(|(slot, _)| match map.get(*slot) {
            Some(new) => {
                *slot = new;
                true
            }
            None => false,
        });
    }

    /// Streams every slot's `u64` value in slot order without per-slot binary search.
    pub(crate) fn iter(&self) -> impl Iterator<Item = u64> + '_ {
        let mut large_at = 0usize;
        (0u32..).zip(&self.lo).map(move |(id, &raw)| {
            if raw != LARGE_SENTINEL {
                return u64::from(raw);
            }
            while self.large.get(large_at).is_some_and(|&(slot, _)| slot < id) {
                large_at += 1;
            }
            self.large
                .get(large_at)
                .filter(|&&(slot, _)| slot == id)
                .map_or(u64::from(LARGE_SENTINEL), |&(_, value)| value)
        })
    }

    pub(super) fn try_reserve_total(&mut self, entries: usize) -> Result<(), TryReserveError> {
        self.lo
            .try_reserve_exact(entries.saturating_sub(self.lo.len()))
    }

    pub(super) fn trim_slack(&mut self, slack: usize) {
        trim_column(&mut self.lo, slack);
        trim_column(&mut self.large, slack);
    }

    pub(super) fn shrink_to_fit(&mut self) {
        self.lo.shrink_to_fit();
        self.large.shrink_to_fit();
    }

    pub(super) fn memory_bytes(&self) -> usize {
        self.lo.capacity() * size_of::<u32>() + self.large.capacity() * size_of::<(u32, u64)>()
    }

    #[cfg(test)]
    pub(super) fn column_bytes(&self) -> [(&'static str, usize); 2] {
        [
            ("bytes", self.lo.capacity() * size_of::<u32>()),
            (
                "bytes.large",
                self.large.capacity() * size_of::<(u32, u64)>(),
            ),
        ]
    }

    #[cfg(test)]
    pub(super) fn capacity(&self) -> usize {
        self.lo.capacity()
    }

    #[cfg(test)]
    pub(super) fn large_len(&self) -> usize {
        self.large.len()
    }

    #[cfg(test)]
    pub(super) fn large_capacity(&self) -> usize {
        self.large.capacity()
    }

    #[cfg(test)]
    pub(super) fn spares(&self) -> [(usize, usize); 2] {
        [
            (self.lo.capacity(), self.lo.len()),
            (self.large.capacity(), self.large.len()),
        ]
    }

    fn lookup_large(&self, id: u32) -> u64 {
        self.large
            .binary_search_by_key(&id, |&(slot, _)| slot)
            .map_or(u64::from(LARGE_SENTINEL), |pos| self.large[pos].1)
    }

    fn put_large(&mut self, id: u32, value: u64) {
        match self.large.binary_search_by_key(&id, |&(slot, _)| slot) {
            Ok(pos) => self.large[pos].1 = value,
            Err(pos) => {
                grow_large(&mut self.large);
                self.large.insert(pos, (id, value));
            }
        }
    }

    fn remove_large(&mut self, id: u32) {
        if let Ok(pos) = self.large.binary_search_by_key(&id, |&(slot, _)| slot) {
            self.large.remove(pos);
        }
    }
}

impl From<Vec<u64>> for SizeColumn {
    fn from(values: Vec<u64>) -> Self {
        let mut column = Self::with_capacity(values.len());
        for (id, value) in (0u32..).zip(values) {
            if value < u64::from(LARGE_SENTINEL) {
                column.lo.push(value as u32);
            } else {
                column.lo.push(LARGE_SENTINEL);
                grow_large(&mut column.large);
                column.large.push((id, value));
            }
        }
        column.large.shrink_to_fit();
        column
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::table::{Flags, NO_PARENT, NameTable};

    #[test]
    fn size_column_handles_exact_u32_max_boundaries_and_overflow_shrink() {
        let boundary = u64::from(u32::MAX);
        let values = [0, boundary - 1, boundary, boundary + 1, u64::MAX];
        let mut col = SizeColumn::default();
        for &v in &values {
            col.push(v);
        }
        assert_eq!(col.large_len(), 3);
        for (id, &expected) in (0u32..).zip(&values) {
            assert_eq!(col.get(id), Some(expected));
        }
        assert_eq!(col.iter().collect::<Vec<_>>(), values);

        // Shrinking an overflow entry below u32::MAX removes it from overflow.
        assert_eq!(col.set(2, boundary - 1), boundary);
        assert_eq!(col.large_len(), 2);
        assert_eq!(col.get(2), Some(boundary - 1));

        // Growing an inline entry to u32::MAX moves it into overflow.
        assert_eq!(col.set(1, boundary), boundary - 1);
        assert_eq!(col.large_len(), 3);
        assert_eq!(col.get(1), Some(boundary));

        // Saturating add across boundary and sub back below boundary.
        col.add_saturating(0, boundary);
        assert_eq!(col.get(0), Some(boundary));
        assert_eq!(col.large_len(), 4);
        col.sub_saturating(0, 1);
        assert_eq!(col.get(0), Some(boundary - 1));
        assert_eq!(col.large_len(), 3);
    }

    #[test]
    fn table_large_file_sizes_survive_resize_remove_compact_and_snapshot() {
        let boundary = u64::from(u32::MAX);
        let mut table = NameTable::new();
        let root = table.push(NO_PARENT, "C:", Flags::FOLDER).unwrap();
        let dir = table.push(root, "isos", Flags::FOLDER).unwrap();
        let f0 = table.push(dir, "zero.bin", Flags::NONE).unwrap();
        let f1 = table.push(dir, "just-under.bin", Flags::NONE).unwrap();
        let f2 = table.push(dir, "at-boundary.bin", Flags::NONE).unwrap();
        let f3 = table.push(dir, "over.bin", Flags::NONE).unwrap();
        let f4 = table.push(dir, "huge.bin", Flags::NONE).unwrap();

        table.set_size(f0, 0).unwrap();
        table.set_size(f1, boundary - 1).unwrap();
        table.set_size(f2, boundary).unwrap();
        table.set_size(f3, boundary + 1).unwrap();
        table.set_size(f4, 10 * boundary).unwrap();

        let total = (boundary - 1) + boundary + (boundary + 1) + 10 * boundary;
        assert_eq!(table.totals(dir).unwrap().bytes, total);
        assert_eq!(table.totals(root).unwrap().bytes, total);
        assert_eq!(table.size(f1), Some(boundary - 1));
        assert_eq!(table.size(f2), Some(boundary));
        assert_eq!(table.size(f3), Some(boundary + 1));

        // Shrink f2 below u32::MAX and verify overflow cleanup and ancestor totals.
        table.set_size(f2, 100).unwrap();
        let total = total - boundary + 100;
        assert_eq!(table.totals(dir).unwrap().bytes, total);
        assert_eq!(table.totals(root).unwrap().bytes, total);

        // Remove f3 (>= u32::MAX) and compact; overflow keys must remap cleanly.
        table.remove(f3);
        let total = total - (boundary + 1);
        assert_eq!(table.totals(dir).unwrap().bytes, total);
        let map = table.compact();
        let dir = map.get(dir).unwrap();
        let f1 = map.get(f1).unwrap();
        let f2 = map.get(f2).unwrap();
        let f4 = map.get(f4).unwrap();
        assert_eq!(table.size(f1), Some(boundary - 1));
        assert_eq!(table.size(f2), Some(100));
        assert_eq!(table.size(f4), Some(10 * boundary));
        assert_eq!(table.totals(dir).unwrap().bytes, total);
        assert_eq!(table.totals(0).unwrap().bytes, total);

        // Round-trip through .idx v3 snapshot on disk.
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("large.idx");
        let header = crate::file::Header {
            volume_serial: 1,
            journal_id: 2,
            next_usn: 3,
            root: "C:".into(),
            built_at: 4,
        };
        crate::file::save(&path, &header, &table).unwrap();
        let (_, loaded) = crate::file::load(&path).unwrap();
        assert_eq!(loaded.size(f1), Some(boundary - 1));
        assert_eq!(loaded.size(f2), Some(100));
        assert_eq!(loaded.size(f4), Some(10 * boundary));
        assert_eq!(loaded.totals(dir).unwrap().bytes, total);
        assert_eq!(loaded.totals(0).unwrap().bytes, total);
    }
}
