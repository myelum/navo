use std::sync::PoisonError;
use std::sync::atomic::Ordering;
use std::time::Duration;

use super::answer::State;
use super::build_progress::BuildProgress;
use super::config::Drive;

use navo_index::file::{self, FileError, Header};
use navo_index::ntfs::{NtfsError, NtfsIndex, SizeHint};
use navo_index::pipe::{BuildReason, CancelToken, SIZES_UNKNOWN_PREFIX};
use navo_index::table::NameTable;
use navo_index::usn::FrnMap;

pub(super) const UPDATE_FAILURE: &str = "updating volume index: ";
pub(super) const UNRESOLVED: &str = "enumeration has unresolved ";
pub(super) const SAVE_FAILURE: &str = "saving volume index: ";

pub(super) fn clear_failures(errors: &mut Vec<String>, prefix: &str) {
    errors.retain(|message| !message.starts_with(prefix));
}

/// Marks a full build as started and resets its MFT cursor progress tracker.
/// `total_files` stays unknown when the MFT count could not be read.
pub(super) fn begin_build(state: &mut State, total_files: Option<u64>) {
    state.status.progress = Some(0);
    state.status.total_files = total_files;
    clear_failures(&mut state.status.errors, UNRESOLVED);
    state.build_cursor.store(0, Ordering::Relaxed);
    *state
        .build_progress
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = BuildProgress::new();
}

pub(super) fn report_unknown_sizes(errors: &mut Vec<String>, count: u64) {
    clear_failures(errors, SIZES_UNKNOWN_PREFIX);
    if count != 0 {
        errors.push(format!("{SIZES_UNKNOWN_PREFIX}{count}"));
    }
}

pub(super) fn guard_worker(
    cancel: &CancelToken,
    report: impl FnOnce(String),
    run: impl FnOnce() -> std::io::Result<()>,
) -> std::io::Result<()> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)) {
        Ok(result) => result,
        Err(payload) => {
            let message = payload
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| payload.downcast_ref::<&str>().copied())
                .unwrap_or("non-string panic");
            let message = format!("index worker panic: {message}");
            cancel.cancel();
            report(message.clone());
            Err(std::io::Error::other(message))
        }
    }
}

/// Restores the saved index, or builds one and tells `enumerate` why the snapshot was not used.
pub(super) fn restore_or_enumerate(
    saved: Result<(Header, NameTable, FrnMap), FileError>,
    drive: Drive,
    enumerate: impl FnOnce(BuildReason) -> Result<NtfsIndex, NtfsError>,
) -> Result<NtfsIndex, NtfsError> {
    let reason = match saved {
        Err(FileError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
            BuildReason::SnapshotMissing
        }
        Err(_) => BuildReason::SnapshotInvalid,
        Ok(saved) if saved.0.root != format!("{}:", drive.letter) => BuildReason::SnapshotInvalid,
        Ok(saved) => {
            let journal_id = saved.0.journal_id;
            match NtfsIndex::restore(saved, drive.serial, journal_id) {
                Ok(index) => return Ok(index),
                Err(NtfsError::Reenumerate(_)) => BuildReason::SnapshotStale,
                Err(_) => BuildReason::SnapshotInvalid,
            }
        }
    };
    enumerate(reason)
}

#[derive(Default)]
pub(super) struct SaveClock {
    changed: Option<Duration>,
    retry_at: Option<Duration>,
    failed: bool,
    /// A large batch or a fresh build: save on the next tick, not after 30 s.
    due_now: bool,
}

impl SaveClock {
    pub fn changed(&mut self, now: Duration) {
        self.changed = Some(now);
    }

    /// Marks a freshly built index as due at once, so a crash never waits on the save timer.
    pub fn built(&mut self, now: Duration) {
        self.changed(now);
        self.due_now = true;
    }

    pub fn batch(&mut self, now: Duration, records: usize) {
        self.changed(now);
        self.due_now |= records > 10_000;
    }

    pub fn due<T>(&self, now: Duration, snapshot: Option<&T>, stopping: bool) -> bool {
        snapshot.is_some()
            && self.changed.is_some_and(|changed| {
                stopping
                    || self.retry_at.map_or_else(
                        || self.due_now || now.saturating_sub(changed) >= Duration::from_secs(30),
                        |retry| now >= retry,
                    )
            })
    }

    pub fn saved(&mut self) {
        self.changed = None;
        self.retry_at = None;
        self.failed = false;
        self.due_now = false;
    }

    pub fn failed(&mut self, now: Duration) {
        self.retry_at = Some(now + Duration::from_secs(if self.failed { 300 } else { 30 }));
        self.failed = true;
    }

    pub fn save(
        &mut self,
        path: &std::path::Path,
        snapshot: (Header, &NameTable, &FrnMap),
        now: Duration,
    ) -> Result<(), FileError> {
        let (header, table, ids) = snapshot;
        if let Err(error) = file::save_with_ids(path, &header, table, ids) {
            self.failed(now);
            return Err(error);
        }
        self.saved();
        Ok(())
    }
}

/// Capacities for a rebuild: live entries and names plus a sixteenth, folders capped at entries.
pub(super) fn hint_from_counts(len: usize, folders: usize, live_name_bytes: usize) -> SizeHint {
    const MAX_ENTRIES: usize = u32::MAX as usize - 1;
    const MAX_NAME_BYTES: usize = u32::MAX as usize;
    let entries = len.saturating_add(len / 16).min(MAX_ENTRIES);
    SizeHint {
        entries,
        folders: folders.saturating_add(folders / 16).min(entries),
        name_bytes: live_name_bytes
            .saturating_add(live_name_bytes / 16)
            .min(MAX_NAME_BYTES),
    }
}

/// The hint a rebuild takes from the index it is about to replace.
pub(super) fn build_hint(old: Option<&NtfsIndex>) -> SizeHint {
    old.map_or_else(SizeHint::default, |old| {
        hint_from_counts(
            old.table.len(),
            old.table.folder_count(),
            old.table.live_name_bytes(),
        )
    })
}
