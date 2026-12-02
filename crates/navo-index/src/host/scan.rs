use std::sync::{Arc, PoisonError, mpsc};
use std::time::Duration;

use navo_core::{FsError, Location, ProviderPath};
use navo_fs::{CancelToken, EntryKind, FsEntry, WatchChange, WatchEvent};

use super::Worker;
use super::lookup::BatchLookup;
use crate::ntfs::COMPACT_MIN_SLOTS;
use crate::table::{Flags, NO_PARENT, NameTable};
use crate::walker::{self, Outcome, Progress, WalkResult};

/// How long one batch may hold the write lock for lookups; later changes of the batch are
/// reconciled by rescanning their folders after the lock is released.
const LOCK_BUDGET: Duration = Duration::from_millis(20);

/// One watch change with its disk metadata already read, so applying it holds
/// the table write lock for table work only.
enum Prepared {
    Removed(Option<Location>),
    Refreshed(PreparedRefresh),
    Renamed(PreparedRename),
}

struct PreparedRefresh {
    location: Location,
    created: bool,
    entry: Result<FsEntry, FsError>,
}

struct PreparedRename {
    from: Option<Location>,
    to: Option<Location>,
    to_entry: Option<Result<FsEntry, FsError>>,
}

impl Worker {
    pub(super) fn scan(&mut self) {
        let root = self.options.root.clone();
        self.scan_root(&root);
    }

    fn scan_root(&mut self, root: &Location) {
        if self.cancel.is_cancelled() {
            return;
        }
        let (sender, result) = mpsc::channel();
        let options = self.options.clone();
        let cancel = self.cancel.clone();
        let updates = Arc::clone(&self.statuses);
        self.status.progress = Some(Progress::default());
        self.publish();
        let mut status = self.status.clone();
        let on_progress = move |_: &NameTable, progress: Progress| {
            if cancel.is_cancelled() {
                return;
            }
            status.entries = progress.entries;
            status.progress = Some(progress);
            updates.publish(status.clone());
        };
        let cancel = self.cancel.clone();
        let scan_root = root.clone();
        let job = move |_: &CancelToken| {
            let result = walker::walk(
                options.provider.as_ref(),
                &scan_root,
                options.limits.clone(),
                &cancel,
                on_progress,
            );
            drop((options, cancel));
            let _ = sender.send(result);
        };
        self.options.queue.submit(self.slot.clone(), Box::new(job));
        match result.recv() {
            Ok(Ok(result)) => self.finish_scan(root, result),
            Ok(Err(error)) => self.error(format!("scanning index: {error}")),
            _ if !self.cancel.is_cancelled() => self.error("scanning index: worker stopped".into()),
            _ => {}
        }
        self.status.progress = None;
        self.publish();
    }

    fn finish_scan(&mut self, root: &Location, result: WalkResult) {
        let incomplete = result.progress.skipped + result.progress.depth_limited > 0;
        if incomplete {
            self.error(format!("incomplete index scan: {:?}", result.progress));
        }
        if result.outcome == Outcome::EntryLimit {
            self.error("index entry limit reached".into());
        }
        if self.cancel.is_cancelled()
            || result.outcome != Outcome::Complete
            || result.progress.root_failed
        {
            return;
        }
        let walked = result.table;
        let shared = Arc::clone(&self.table);
        let mut table = shared.write().unwrap_or_else(PoisonError::into_inner);
        if root.same_place(&self.options.root) {
            *table = walked;
        } else {
            match self.merge_subtree(&mut table, root, &walked) {
                Ok(true) => {
                    drop(walked);
                    compact_if_sparse(&mut table);
                }
                Ok(false) => return,
                Err(error) => {
                    self.error(format!("updating index: {error}"));
                    return;
                }
            }
        }
        self.dirty = Some((self.clock)());
    }

    /// Replaces the subtree at `root` with `walked`, freeing the old subtree before the append.
    fn merge_subtree(
        &mut self,
        table: &mut NameTable,
        root: &Location,
        walked: &NameTable,
    ) -> Result<bool, String> {
        let old = BatchLookup::new(&self.options.root)
            .folder(table, root)
            .ok()
            .flatten()
            .ok_or("unknown index subtree")?;
        if table.len() - subtree_len(table, old) + walked.len() > self.options.limits.max_entries {
            return Err("index entry limit reached".into());
        }
        let parent = table.parent(old).unwrap_or(NO_PARENT);
        let name = table.name(old).unwrap_or_default().to_owned();
        let flags = table.flags(old).unwrap_or(Flags::FOLDER);
        table.remove(old);
        let compacted = table.is_sparse(1);
        let parent = if compacted {
            table.compact().get(parent).unwrap_or(NO_PARENT)
        } else {
            parent
        };
        if (compacted || walked.len() >= 1_024)
            && let Err(error) = reserve_append(table, walked, &name)
        {
            self.queue_rescan(root);
            return Err(error);
        }
        let new = match table.push(parent, &name, flags) {
            Ok(new) => new,
            Err(error) => {
                self.queue_rescan(root);
                return Err(error.to_string());
            }
        };
        let appended = append_children(table, new, walked);
        if appended.is_err() || self.cancel.is_cancelled() {
            table.remove(new);
            self.queue_rescan(root);
            return appended.map(|()| false);
        }
        Ok(true)
    }

    /// Leaves `root` for one more walk, unless this scan is already that walk.
    fn queue_rescan(&mut self, root: &Location) {
        if !self.retrying && !self.rescan.iter().any(|queued| queued.same_place(root)) {
            self.rescan.push(root.clone());
        }
    }

    /// Walks each queued root once; a second failure leaves it to the watcher.
    pub(super) fn scan_queued(&mut self) {
        if self.rescan.is_empty() {
            return;
        }
        self.retrying = true;
        for root in std::mem::take(&mut self.rescan) {
            self.scan_root(&root);
        }
        self.retrying = false;
    }

    pub(super) fn update(&mut self, event: WatchEvent) {
        let changes = match event {
            WatchEvent::Changed(changes) => changes,
            WatchEvent::Overflow => return self.scan(),
            WatchEvent::Failed(error) => {
                self.error(format!("watching root: {}", error.message()));
                return self.publish();
            }
        };
        let prepared = self.prepare(changes);
        let shared = Arc::clone(&self.table);
        let mut lookup = BatchLookup::until(&self.options.root, &self.clock, LOCK_BUDGET);
        let mut table = shared.write().unwrap_or_else(PoisonError::into_inner);
        let before = (table.len(), table.slots());
        let mut roots = Vec::new();
        for change in prepared {
            if let Err(error) = self.apply(&mut table, &mut lookup, change, &mut roots) {
                self.error(format!("updating index: {error}"));
            }
        }
        if before != (table.len(), table.slots()) {
            self.dirty = Some((self.clock)());
        }
        drop(table);
        // This worker is the only writer, so the batch's maps stay valid under a read lock.
        lookup.unbounded();
        let table = shared.read().unwrap_or_else(PoisonError::into_inner);
        let roots = self.rescan_roots(&table, &mut lookup, roots);
        drop(table);
        drop(lookup);
        self.publish();
        for root in roots {
            self.scan_root(&root);
        }
    }

    /// Reads the disk metadata of every created, modified, or renamed path before the
    /// table lock is taken, so the lock is held for table work only.
    fn prepare(&self, changes: Vec<WatchChange>) -> Vec<Prepared> {
        let mut prepared = Vec::with_capacity(changes.len());
        for change in changes {
            match change {
                WatchChange::Removed(path) => {
                    prepared.push(Prepared::Removed(self.resolve(&path)));
                }
                WatchChange::Created(path) => {
                    prepared.extend(self.prepared_refresh(&path, true));
                }
                WatchChange::Modified(path) => {
                    prepared.extend(self.prepared_refresh(&path, false));
                }
                WatchChange::Renamed { from, to } => {
                    let from = self.resolve(&from);
                    let to = self.resolve(&to);
                    let to_entry = to
                        .as_ref()
                        .map(|location| self.options.provider.metadata(location));
                    prepared.push(Prepared::Renamed(PreparedRename { from, to, to_entry }));
                }
            }
        }
        prepared
    }

    /// Resolves one created or modified path and reads its metadata.
    fn prepared_refresh(&self, path: &ProviderPath, created: bool) -> Option<Prepared> {
        let location = self.resolve(path)?;
        let entry = self.options.provider.metadata(&location);
        Some(Prepared::Refreshed(PreparedRefresh {
            location,
            created,
            entry,
        }))
    }

    /// Applies one change; a lookup past the lock budget leaves its folder for a rescan.
    fn apply(
        &self,
        table: &mut NameTable,
        lookup: &mut BatchLookup,
        change: Prepared,
        roots: &mut Vec<Location>,
    ) -> Result<(), String> {
        match change {
            Prepared::Removed(None) => {}
            Prepared::Removed(Some(location)) => match lookup.entry(table, &location) {
                Ok(id) => remove(table, lookup, id),
                Err(_) => roots.push(self.parent_of(&location)),
            },
            Prepared::Refreshed(change) => {
                if let Some(root) = self.refresh(table, lookup, change)? {
                    roots.push(root);
                }
            }
            Prepared::Renamed(rename) => {
                self.apply_rename(table, lookup, rename, roots)?;
            }
        }
        Ok(())
    }

    fn apply_rename(
        &self,
        table: &mut NameTable,
        lookup: &mut BatchLookup,
        rename: PreparedRename,
        roots: &mut Vec<Location>,
    ) -> Result<(), String> {
        let PreparedRename { from, to, to_entry } = rename;
        let from_id = match from.as_ref() {
            Some(location) => match lookup.entry(table, location) {
                Ok(id) => id,
                Err(_) => {
                    self.push_rename_parents(roots, from, to);
                    return Ok(());
                }
            },
            None => None,
        };
        let from_is_folder = from_id.is_some_and(|id| {
            table.flags(id).is_some_and(|flags| {
                flags.contains(Flags::FOLDER) && !flags.contains(Flags::REPARSE)
            })
        });
        let to_needs_rescan = match to_entry.as_ref() {
            Some(Ok(entry)) => entry.kind == EntryKind::Folder,
            Some(Err(error)) => error.kind != navo_core::FsErrorKind::NotFound,
            None => false,
        };
        if from_is_folder || to_needs_rescan {
            self.push_rename_parents(roots, from, to);
            return Ok(());
        }
        remove(table, lookup, from_id);
        if let (Some(location), Some(entry)) = (to, to_entry)
            && let Some(root) = self.refresh(
                table,
                lookup,
                PreparedRefresh {
                    location,
                    created: true,
                    entry,
                },
            )?
        {
            roots.push(root);
        }
        Ok(())
    }

    fn push_rename_parents(
        &self,
        roots: &mut Vec<Location>,
        from: Option<Location>,
        to: Option<Location>,
    ) {
        roots.extend(
            [from, to]
                .into_iter()
                .flatten()
                .map(|location| self.parent_of(&location)),
        );
    }

    fn parent_of(&self, location: &Location) -> Location {
        location
            .parent()
            .unwrap_or_else(|| self.options.root.clone())
    }

    fn refresh(
        &self,
        table: &mut NameTable,
        lookup: &mut BatchLookup,
        change: PreparedRefresh,
    ) -> Result<Option<Location>, String> {
        let PreparedRefresh {
            location,
            created,
            entry,
        } = change;
        let parent_location = self.parent_of(&location);
        let Ok(old) = lookup.entry(table, &location) else {
            return Ok(Some(parent_location));
        };
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) if error.kind == navo_core::FsErrorKind::NotFound => {
                remove(table, lookup, old);
                return Ok(None);
            }
            Err(error) => return Err(error.message()),
        };
        let flags = flags(&entry);
        if entry.kind == EntryKind::Folder {
            return self.refresh_folder(
                table,
                lookup,
                (&location, &parent_location),
                (old, created, &entry, flags),
            );
        }
        if old.is_some_and(|id| table.flags(id) == Some(flags)) {
            return Ok(None);
        }
        remove(table, lookup, old);
        self.insert_entry(table, lookup, &parent_location, (&entry, flags))
    }

    fn refresh_folder(
        &self,
        table: &mut NameTable,
        lookup: &mut BatchLookup,
        (location, parent_location): (&Location, &Location),
        (old, created, entry, flags): (Option<u32>, bool, &FsEntry, Flags),
    ) -> Result<Option<Location>, String> {
        if old == Some(0) {
            return Ok(created.then(|| location.clone()));
        }
        if let Some(id) = old {
            if table.flags(id) == Some(flags) {
                return Ok(created.then(|| location.clone()));
            }
            if table
                .flags(id)
                .is_some_and(|old_flags| old_flags.contains(Flags::FOLDER))
            {
                return Ok(Some(parent_location.clone()));
            }
            remove(table, lookup, Some(id));
        }
        if let Some(rescan) = self.insert_entry(table, lookup, parent_location, (entry, flags))? {
            return Ok(Some(rescan));
        }
        Ok(Some(location.clone()))
    }

    fn insert_entry(
        &self,
        table: &mut NameTable,
        lookup: &mut BatchLookup,
        parent_location: &Location,
        (entry, flags): (&FsEntry, Flags),
    ) -> Result<Option<Location>, String> {
        let Ok(Some(parent)) = lookup.folder(table, parent_location) else {
            return Ok(Some(parent_location.clone()));
        };
        if table
            .flags(parent)
            .is_some_and(|flags| flags.contains(Flags::REPARSE))
        {
            return Ok(None);
        }
        if table.len() >= self.options.limits.max_entries {
            return Err("index entry limit reached".into());
        }
        let id = table
            .push(parent, &entry.name.to_text(), flags)
            .map_err(|error| error.to_string())?;
        if let Some(name) = table.name(id) {
            lookup.pushed(table, parent, id, name);
        }
        Ok(None)
    }

    fn rescan_roots(
        &self,
        table: &NameTable,
        lookup: &mut BatchLookup,
        roots: Vec<Location>,
    ) -> Vec<Location> {
        if table.is_empty() {
            return Vec::new();
        }
        let mut resolved = Vec::new();
        for root in dedup_roots(roots) {
            let Some((ancestor, id)) = self.nearest_indexed_folder(table, lookup, root) else {
                continue;
            };
            if table
                .flags(id)
                .is_some_and(|flags| flags.contains(Flags::REPARSE))
            {
                continue;
            }
            resolved.push(ancestor);
        }
        dedup_roots(resolved)
    }

    /// Climbs from `start` to the nearest ancestor folder already present in `table` (bounded by
    /// `self.options.root`), so a change inside a new or ephemeral subtree rescans only that
    /// ancestor instead of the entire indexed root.
    fn nearest_indexed_folder(
        &self,
        table: &NameTable,
        lookup: &mut BatchLookup,
        start: Location,
    ) -> Option<(Location, u32)> {
        let mut current = start;
        loop {
            if let Ok(Some(id)) = lookup.folder(table, &current) {
                return Some((current, id));
            }
            if current.same_place(&self.options.root) {
                return None;
            }
            current = current.parent()?;
        }
    }
}

/// Keeps only the highest (most general) ancestor from `roots`.
fn dedup_roots(roots: Vec<Location>) -> Vec<Location> {
    let mut distinct = Vec::new();
    for root in roots {
        if distinct.iter().any(|parent| contains(parent, &root)) {
            continue;
        }
        distinct.retain(|child| !contains(&root, child));
        distinct.push(root);
    }
    distinct
}

/// Removes `id` from the table and from the batch's name maps.
fn remove(table: &mut NameTable, lookup: &mut BatchLookup, id: Option<u32>) {
    if let Some(id) = id {
        lookup.removing(table, id);
        table.remove(id);
    }
}

fn contains(parent: &Location, location: &Location) -> bool {
    std::iter::successors(Some(location.clone()), Location::parent)
        .any(|location| parent.same_place(&location))
}

/// Compacts once dead slots pass a third of all slots.
fn compact_if_sparse(table: &mut NameTable) {
    if table.is_sparse(COMPACT_MIN_SLOTS) {
        drop(table.compact());
    }
}

/// Reserves the whole append while the table is still small, so no column is copied beside
/// `walked`. The root name counts from both tables, so a differing one still fits.
fn reserve_append(table: &mut NameTable, walked: &NameTable, name: &str) -> Result<(), String> {
    table
        .try_reserve_total(
            table.slots() as usize + walked.len(),
            table.folder_count() + walked.folder_count(),
            table.raw_parts().0.len() + walked.live_name_bytes() + name.len() + 1,
        )
        .map_err(|error| format!("reserving index subtree: {error}"))
}

/// Live entries at or below `old`, for the limit check before the subtree goes.
fn subtree_len(table: &NameTable, old: u32) -> usize {
    let mut count = 0;
    let mut pending = vec![old];
    while let Some(id) = pending.pop() {
        count += 1;
        pending.extend(table.children(id));
    }
    count
}

fn append_children(table: &mut NameTable, root: u32, walked: &NameTable) -> Result<(), String> {
    let mut ids = vec![NO_PARENT; walked.slots() as usize];
    let Some(first) = ids.first_mut() else {
        return Err("empty index subtree".into());
    };
    *first = root;
    for (id, name) in walked.iter().skip(1) {
        let parent = walked.parent(id).ok_or("unknown index parent")?;
        ids[id as usize] = table
            .push(
                ids[parent as usize],
                name,
                walked.flags(id).unwrap_or(Flags::NONE),
            )
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn flags(entry: &FsEntry) -> Flags {
    [
        (
            entry.kind == EntryKind::Folder || entry.attributes.link_to_folder,
            Flags::FOLDER,
        ),
        (entry.kind == EntryKind::Link, Flags::REPARSE),
        (entry.attributes.hidden, Flags::HIDDEN),
        (entry.attributes.system, Flags::SYSTEM),
    ]
    .into_iter()
    .filter(|(set, _)| *set)
    .fold(Flags::NONE, |flags, (_, flag)| flags | flag)
}

#[cfg(test)]
#[path = "merge_tests.rs"]
mod merge_tests;
