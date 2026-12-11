use super::{NameTable, StoredFlags};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TableMemory {
    pub names: usize,
    pub tree: usize,
    pub totals: usize,
}

impl TableMemory {
    pub fn total(self) -> usize {
        self.names + self.tree + self.totals
    }
}

impl NameTable {
    pub fn memory_parts(&self) -> TableMemory {
        TableMemory {
            names: self.names.capacity() + self.offsets.capacity() * size_of::<u32>(),
            tree: self.parents.capacity() * size_of::<u32>()
                + self.flags.capacity() * size_of::<StoredFlags>()
                + self.children.memory_bytes(),
            totals: self.bytes.memory_bytes()
                + self.counts.capacity() * size_of::<(u32, [u32; 2])>(),
        }
    }

    pub fn memory_bytes(&self) -> usize {
        self.memory_parts().total()
    }

    #[cfg(test)]
    pub(crate) fn column_bytes(&self) -> Vec<(&'static str, usize)> {
        let mut columns = vec![
            ("names", self.names.capacity()),
            ("offsets", self.offsets.capacity() * size_of::<u32>()),
            ("parents", self.parents.capacity() * size_of::<u32>()),
            ("flags", self.flags.capacity() * size_of::<StoredFlags>()),
            (
                "counts",
                self.counts.capacity() * size_of::<(u32, [u32; 2])>(),
            ),
        ];
        columns.extend(self.bytes.column_bytes());
        columns.extend(self.children.column_bytes());
        columns
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::table::{Flags, NO_PARENT};

    fn table(files: usize) -> NameTable {
        let mut table = NameTable::new();
        let root = table.push(NO_PARENT, "C:", Flags::FOLDER).unwrap();
        let folder = table.push(root, "work", Flags::FOLDER).unwrap();
        for at in 0..files {
            let id = table
                .push(folder, &format!("file-{at}.txt"), Flags::NONE)
                .unwrap();
            table.set_size(id, at as u64).unwrap();
        }
        table
    }

    #[test]
    fn an_empty_table_holds_no_memory() {
        assert_eq!(NameTable::new().memory_parts(), TableMemory::default());
    }

    #[test]
    fn column_bytes_sum_to_memory_bytes() {
        let table = table(10_000);
        assert_eq!(
            table
                .column_bytes()
                .iter()
                .map(|(_, bytes)| bytes)
                .sum::<usize>(),
            table.memory_bytes()
        );
    }

    #[test]
    fn a_table_with_entries_reports_every_part() {
        let mut built = table(10);
        built.shrink_to_fit();
        let parts = built.memory_parts();
        assert!(parts.names >= 10 * "file-0.txt".len());
        assert!(parts.tree >= 12 * (size_of::<u32>() + size_of::<StoredFlags>()));
        assert!(parts.totals >= 12 * size_of::<u32>());
        assert_eq!(parts.total(), built.memory_bytes());
    }

    #[test]
    fn folder_only_children_and_packed_sizes_save_twelve_bytes_per_file() {
        let mut built = table(100_000);
        built.shrink_to_fit();
        let bytes_per_slot = built.bytes.memory_bytes() as f64 / built.slots() as f64;
        assert!(bytes_per_slot <= 4.01, "bytes: {bytes_per_slot:.3} B/slot");
        assert!(
            built.children.memory_bytes() <= 64,
            "two folders only: {} B",
            built.children.memory_bytes()
        );
    }

    #[test]
    fn parts_grow_with_the_table() {
        // Growth by an eighth keeps the first capacities fixed until the minimum steps fill.
        let mut last = table(1_000).memory_parts();
        for files in [10_000, 100_000] {
            let next = table(files).memory_parts();
            assert!(next.names > last.names, "names at {files}");
            assert!(next.tree > last.tree, "tree at {files}");
            assert!(next.totals > last.totals, "totals at {files}");
            last = next;
        }
    }
}
