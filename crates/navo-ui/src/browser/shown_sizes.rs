use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use navo_core::{Tab, TabId, Window};
use navo_fs::{
    Classifier, EntryKind, JobKind, JobSlot, OwnerId, Priority, VolumeId, VolumeKind, drive_class,
    volume_of,
};

use super::measure::Asker;
use super::{Browser, Message};

const MOST_PER_LISTING: usize = 500;
const DEFAULT_PAGE_ROWS: usize = 20;
/// Short TTL so remounted drives or reassigned drive letters re-probe without session-long staleness.
const KIND_CACHE_TTL: Duration = Duration::from_secs(30);

/// D7: with the setting on, the folders shown in a listing on a local drive measure themselves.
pub(super) struct ShownSizes {
    is_on: bool,
    kind_of: Classifier,
    known_kinds: HashMap<VolumeId, (VolumeKind, Instant)>,
    pub(super) fallbacks: HashMap<TabId, (OwnerId, Vec<String>)>,
}

impl Default for ShownSizes {
    fn default() -> Self {
        Self {
            is_on: false,
            kind_of: Arc::new(volume_kind),
            known_kinds: HashMap::new(),
            fallbacks: HashMap::new(),
        }
    }
}

fn volume_kind(volume: &VolumeId) -> VolumeKind {
    volume
        .root()
        .map_or(VolumeKind::Unknown, |root| drive_class(&root).into())
}

fn is_local(kind: VolumeKind) -> bool {
    matches!(kind, VolumeKind::Ssd | VolumeKind::Hdd)
}

/// Orders row indices so the currently visible viewport (`start..end`) comes first, followed by
/// rows below the viewport and then rows above it (nearest first).
fn viewport_first_indices(total: usize, start: usize, end: usize) -> impl Iterator<Item = usize> {
    (start..end).chain(end..total).chain((0..start).rev())
}

fn listing_folder_names(tab: &Tab, page_rows: usize) -> Vec<String> {
    let Some(listing) = tab.listing() else {
        return Vec::new();
    };
    let entries = listing.entries();
    let total = entries.len();
    let start = usize::try_from(tab.view().scroll)
        .unwrap_or(total)
        .min(total);
    let end = start.saturating_add(page_rows).min(total);
    viewport_first_indices(total, start, end)
        .filter_map(|row| entries.get(row))
        .filter(|entry| entry.is_folder)
        .take(MOST_PER_LISTING)
        .map(|entry| entry.name.clone())
        .collect()
}

impl Browser {
    pub fn set_measures_shown_folders(&mut self, is_on: bool) {
        if self.sizes.shown.is_on == is_on {
            return;
        }
        self.sizes.shown.is_on = is_on;
        self.sizes.shown.known_kinds.clear();
        let tabs: Vec<TabId> = self.sizes.work.keys().copied().collect();
        for tab in tabs {
            if is_on {
                self.plan_shown_sizes(tab);
            } else {
                self.stop_shown_sizes(tab);
            }
        }
    }

    /// Cancels the queued shown-folder sizes; folders a Space asked for are measured again on their own.
    fn stop_shown_sizes(&mut self, tab: TabId) {
        self.sizes.shown.fallbacks.remove(&tab);
        let Some(work) = self.sizes.work.get_mut(&tab) else {
            return;
        };
        work.shown_owner = None;
        work.shown_pending = 0;
        work.shown_planned = false;
        let spaced: Vec<String> = work
            .asked
            .iter()
            .filter(|(_, asked)| asked.asker == Asker::ShownThenSpace)
            .map(|(name, _)| name.clone())
            .collect();
        work.asked.retain(|_, asked| asked.asker == Asker::Space);
        let Some(tab) = self.state.tab(tab).cloned() else {
            return;
        };
        for name in spaced {
            self.measure_entry(&tab, name, Asker::Space);
        }
    }

    #[cfg(test)]
    pub(super) fn set_volume_kinds(&mut self, kind_of: Classifier) {
        self.sizes.shown.kind_of = kind_of;
        self.sizes.shown.known_kinds.clear();
    }

    #[cfg(test)]
    pub(super) fn expire_cached_volume_kinds(&mut self) {
        let expired = Instant::now()
            .checked_sub(KIND_CACHE_TTL + Duration::from_secs(1))
            .unwrap_or_else(Instant::now);
        for (_, cached_at) in self.sizes.shown.known_kinds.values_mut() {
            *cached_at = expired;
        }
    }

    /// Uses a cached volume kind immediately when known and fresh; otherwise classifies the volume
    /// off the UI thread and finishes planning when `Message::ShownKind` arrives.
    pub(super) fn plan_shown_sizes(&mut self, tab: TabId) {
        if !self.sizes.shown.is_on || !self.shows_folders(tab) {
            return;
        }
        let Some(volume) = self
            .sizes
            .work
            .get(&tab)
            .filter(|work| !work.shown_planned)
            .map(|work| volume_of(&work.location))
        else {
            return;
        };
        if let Some((kind, cached_at)) = self.sizes.shown.known_kinds.get(&volume).copied() {
            if cached_at.elapsed() < KIND_CACHE_TTL {
                self.plan_known_shown_kind(tab, kind);
                return;
            }
            self.sizes.shown.known_kinds.remove(&volume);
        }
        self.classify_shown_volume(tab, volume);
    }

    fn plan_known_shown_kind(&mut self, tab: TabId, kind: VolumeKind) {
        let queue = self.pools.queue(JobKind::Size);
        let Some(work) = self.sizes.work.get_mut(&tab) else {
            return;
        };
        work.shown_planned = true;
        if !is_local(kind) {
            return;
        }
        work.shown_owner.get_or_insert_with(|| queue.owner());
        self.start_shown_sizes(tab);
    }

    fn classify_shown_volume(&mut self, tab: TabId, volume: VolumeId) {
        let queue = self.pools.queue(JobKind::Size);
        let Some(work) = self.sizes.work.get_mut(&tab) else {
            return;
        };
        work.shown_planned = true;
        work.shown_pending += 1;
        let owner = work.shown_owner.get_or_insert_with(|| queue.owner()).id();
        let slot = JobSlot {
            volume: volume.clone(),
            priority: Priority::Idle,
            owner,
        };
        let kind_of = Arc::clone(&self.sizes.shown.kind_of);
        let (sender, wake) = (self.sender.clone(), Arc::clone(&self.wake));
        queue.submit_then(
            slot,
            move |_| kind_of(&volume),
            move |kind| {
                let _ = sender.send(Message::ShownKind(owner, tab, kind));
                wake();
            },
        );
    }

    pub(super) fn accept_shown_kind(&mut self, owner: OwnerId, tab: TabId, kind: VolumeKind) {
        let Some(work) = self
            .sizes
            .work
            .get_mut(&tab)
            .filter(|work| work.owns(owner))
        else {
            return;
        };
        work.shown_pending = work.shown_pending.saturating_sub(1);
        let volume = volume_of(&work.location);
        if kind != VolumeKind::Unknown {
            self.sizes
                .shown
                .known_kinds
                .insert(volume, (kind, Instant::now()));
        }
        if !self.sizes.shown.is_on || !is_local(kind) {
            return;
        }
        self.start_shown_sizes(tab);
    }

    fn start_shown_sizes(&mut self, tab_id: TabId) {
        self.sizes.shown.fallbacks.remove(&tab_id);
        let Some(tab) = self.state.tab(tab_id).cloned() else {
            return;
        };
        let names = self.shown_folder_names(&tab);
        self.measure_shown(&tab, names);
    }

    fn shown_folder_names(&self, tab: &Tab) -> Vec<String> {
        let page_rows = self.pane_page_rows(tab.id());
        let rows = self.rows(tab.id());
        if rows.is_empty() {
            return listing_folder_names(tab, page_rows);
        }
        let total = rows.len();
        let start = usize::try_from(tab.view().scroll)
            .unwrap_or(total)
            .min(total);
        let end = start.saturating_add(page_rows).min(total);
        viewport_first_indices(total, start, end)
            .filter_map(|row| rows.get(row))
            .filter(|entry| entry.kind == EntryKind::Folder)
            .take(MOST_PER_LISTING)
            .map(|entry| entry.name.to_text())
            .collect()
    }

    fn pane_page_rows(&self, tab: TabId) -> usize {
        self.state
            .window_ids()
            .into_iter()
            .filter_map(|id| self.state.window(id))
            .flat_map(Window::panes)
            .find(|pane| pane.tabs().iter().any(|item| item.id() == tab))
            .map_or(DEFAULT_PAGE_ROWS, |pane| {
                usize::try_from(pane.page_rows().max(1)).unwrap_or(usize::MAX)
            })
    }

    fn shows_folders(&self, tab: TabId) -> bool {
        self.state
            .tab(tab)
            .and_then(|tab| tab.listing())
            .is_some_and(|listing| listing.entries().iter().any(|entry| entry.is_folder))
    }
}
