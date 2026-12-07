use std::collections::HashMap;
use std::sync::{Arc, Weak};

use navo_core::{Selection, TabId};
use navo_fs::EntryKind;
use navo_fs::view::{Rows, WeakRows};

use crate::settings::WindowParts;
use crate::status_bar::{FooterParts, StatusBarProps};

pub(super) fn footer_parts(parts: WindowParts) -> FooterParts {
    FooterParts {
        free_space: parts.free_space,
        marked_totals: parts.marked_totals,
        contents: parts.contents,
    }
}

#[derive(Clone, Copy, Default)]
struct Totals {
    folders: u64,
    files: u64,
    bytes: u64,
}

#[derive(Clone, Copy, Default)]
struct MarkedTotals {
    marked: u64,
    marked_bytes: u64,
}

struct CachedTab {
    rows: WeakRows,
    totals: Totals,
    selection: Weak<Selection>,
    marked: MarkedTotals,
}

#[derive(Default)]
pub(super) struct TotalsCache {
    tabs: HashMap<TabId, CachedTab>,
    #[cfg(test)]
    computed: u32,
    #[cfg(test)]
    marked_computed: u32,
}

impl TotalsCache {
    pub(super) fn status_of(
        &mut self,
        tab: TabId,
        rows: &Rows,
        marked: &Arc<Selection>,
    ) -> StatusBarProps {
        let _span = tracing::debug_span!("status.totals").entered();
        let (totals, marked_totals) = self.cached_or_compute(tab, rows, marked);
        StatusBarProps {
            folders: totals.folders,
            files: totals.files,
            bytes: totals.bytes,
            marked: marked_totals.marked,
            marked_bytes: marked_totals.marked_bytes,
            ..StatusBarProps::default()
        }
    }

    fn cached_or_compute(
        &mut self,
        tab: TabId,
        rows: &Rows,
        marked: &Arc<Selection>,
    ) -> (Totals, MarkedTotals) {
        if let Some(cached) = self
            .tabs
            .get_mut(&tab)
            .filter(|cached| cached.rows.is_view_of(rows))
        {
            let same_selection = cached
                .selection
                .upgrade()
                .is_some_and(|prev| Arc::ptr_eq(&prev, marked));
            if !same_selection {
                cached.marked = marked_totals_of(rows, marked);
                cached.selection = Arc::downgrade(marked);
            }
            let result = (cached.totals, cached.marked);
            if !same_selection {
                self.bump_marked();
            }
            return result;
        }
        let totals = totals_of(rows);
        let marked_totals = marked_totals_of(rows, marked);
        self.bump_both();
        self.tabs
            .retain(|_, cached| cached.selection.strong_count() > 0);
        self.tabs.insert(
            tab,
            CachedTab {
                rows: rows.downgrade(),
                totals,
                selection: Arc::downgrade(marked),
                marked: marked_totals,
            },
        );
        (totals, marked_totals)
    }

    fn bump_marked(&mut self) {
        #[cfg(test)]
        {
            self.marked_computed += 1;
        }
    }

    fn bump_both(&mut self) {
        #[cfg(test)]
        {
            self.computed += 1;
            self.marked_computed += 1;
        }
    }

    #[cfg(test)]
    pub(super) fn counts(&self) -> (u32, u32) {
        (self.computed, self.marked_computed)
    }
}

fn marked_totals_of(rows: &Rows, marked: &Selection) -> MarkedTotals {
    let mut totals = MarkedTotals::default();
    for row in marked.marked_rows() {
        let Some(entry) = usize::try_from(row).ok().and_then(|i| rows.get(i)) else {
            continue;
        };
        totals.marked += 1;
        totals.marked_bytes += entry.size;
    }
    totals
}

fn totals_of(rows: &Rows) -> Totals {
    let mut totals = Totals::default();
    for entry in rows.iter() {
        let is_folder = entry.kind == EntryKind::Folder;
        totals.folders += u64::from(is_folder);
        totals.files += u64::from(!is_folder);
        totals.bytes += entry.size;
    }
    totals
}

#[cfg(test)]
#[path = "status_tests.rs"]
mod tests;
