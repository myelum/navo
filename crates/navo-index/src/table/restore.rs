//! Structural validation and raw-parts restoration for [`NameTable`].

use super::{Children, Flags, NAME_END, NO_PARENT, NameTable, SizeColumn, StoredFlags};

impl NameTable {
    pub(crate) fn from_raw_parts(
        names: String,
        arrays: (Vec<u32>, Vec<u32>, Vec<StoredFlags>),
        totals: (impl Into<SizeColumn>, Vec<(u32, [u32; 2])>),
    ) -> Option<Self> {
        let (offsets, parents, flags) = arrays;
        let bytes: SizeColumn = totals.0.into();
        if offsets.len() != parents.len()
            || offsets.len() != flags.len()
            || offsets.len() != bytes.len()
            || u32::try_from(offsets.len()).is_err()
            || u32::try_from(names.len()).is_err()
            || (!names.is_empty() && !names.ends_with(NAME_END))
            || flags.iter().any(|bits| bits & !Flags::VALID != 0)
        {
            return None;
        }
        if offsets.iter().any(|&offset| {
            let at = offset as usize;
            at >= names.len()
                || !names.is_char_boundary(at)
                || (at != 0 && names.as_bytes()[at - 1] != 0)
        }) {
            return None;
        }
        let live = flags
            .iter()
            .filter(|&&bits| bits & Flags::DELETED == 0)
            .count();
        let mut table = Self {
            bytes: SizeColumn::default(),
            counts: Vec::new(),
            names,
            live_names: None,
            offsets,
            parents,
            flags,
            children: Children::default(),
            live,
        };
        if !table.valid_structure() {
            return None;
        }
        table.relink();
        if !table.restore_totals(bytes, totals.1) {
            return None;
        }
        Some(table)
    }

    pub(crate) fn valid_structure(&self) -> bool {
        if self.slots() == 0 {
            return true;
        }
        let root_live = self.is_live(0);
        if root_live
            && (self.parents[0] != NO_PARENT
                || self
                    .flags(0)
                    .is_none_or(|flags| !flags.contains(Flags::FOLDER)))
        {
            return false;
        }
        if self.live_ids().any(|id| {
            let parent = self.parents[id as usize];
            if parent == NO_PARENT {
                return id != 0;
            }
            self.flags(parent)
                .is_none_or(|flags| !flags.contains(Flags::FOLDER))
        }) {
            return false;
        }
        let mut state = Vec::new();
        if state.try_reserve_exact(self.parents.len()).is_err() {
            return false;
        }
        state.resize(self.parents.len(), 0u8);
        for start in self.live_ids() {
            let mut id = start;
            while id != NO_PARENT && state[id as usize] == 0 {
                state[id as usize] = 1;
                id = self.parents[id as usize];
            }
            if id != NO_PARENT && state[id as usize] == 1 {
                return false;
            }
            id = start;
            while id != NO_PARENT && state[id as usize] == 1 {
                state[id as usize] = 2;
                id = self.parents[id as usize];
            }
        }
        true
    }
}
