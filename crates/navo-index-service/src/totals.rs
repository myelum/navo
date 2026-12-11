//! Answers positional folder totals while distinguishing rebuilds from deadline failure; a late
//! deadline keeps the resolved positions, and a folder hidden by the profile scope answers like
//! one that does not exist.

use std::borrow::Cow;
use std::time::{Duration, Instant};

use navo_index::pipe::{FolderTotals, FolderTotalsReply, Reply, folder_paths_within_limits};
use navo_index::table::{FolderLookup, FolderLookupExpired, NameTable};

use super::answer::{SharedVolume, State, read_before};
use super::profiles::ProfileIds;

/// Answers requested paths within the service's 20 ms read budget.
pub(super) fn answer(volumes: &[SharedVolume], paths: &[String]) -> Reply {
    answer_before(volumes, paths, Instant::now() + Duration::from_millis(20))
}

/// Returns positional totals. When the deadline or a lookup expires, the resolved positions stay
/// and the rest are unavailable, never Busy; a closed profile scope clears every position.
fn answer_before(volumes: &[SharedVolume], paths: &[String], deadline: Instant) -> Reply {
    if !folder_paths_within_limits(paths) {
        return unavailable(0);
    }
    let mut answering = Answering {
        totals: vec![None; paths.len()],
        busy: false,
    };
    let mut expired = false;
    for volume in volumes {
        match answer_volume(volume, paths, &mut answering, deadline) {
            VolumeAnswer::Continue => {}
            VolumeAnswer::Expired => {
                expired = true;
                break;
            }
            VolumeAnswer::Closed => return unavailable(paths.len()),
        }
    }
    let expired = expired || Instant::now() >= deadline;
    Reply {
        totals: Some(FolderTotalsReply {
            totals: answering.totals,
            busy: answering.busy && !expired,
        }),
        ..Reply::default()
    }
}

/// The positions resolved so far and whether a search-only volume left some of them busy.
struct Answering {
    totals: Vec<Option<FolderTotals>>,
    busy: bool,
}

/// How one volume's pass ended: go on, stop at the deadline, or clear every position.
enum VolumeAnswer {
    Continue,
    Expired,
    Closed,
}

/// Fills the positions of `paths` on `volume` before `deadline`.
fn answer_volume(
    volume: &SharedVolume,
    paths: &[String],
    answering: &mut Answering,
    deadline: Instant,
) -> VolumeAnswer {
    let state = (Instant::now() < deadline)
        .then(|| read_before(&volume.shared, deadline))
        .flatten();
    let Some(state) = state else {
        return VolumeAnswer::Expired;
    };
    let mut lookup = None;
    let mut outcome = VolumeAnswer::Continue;
    for (path, total) in paths.iter().zip(&mut answering.totals) {
        if !matches_volume(&state, path) {
            continue;
        }
        if is_search_only(&state) {
            answering.busy = true;
            continue;
        }
        if lookup.is_none() {
            lookup = volume_lookup(&state, deadline);
        }
        if lookup
            .as_ref()
            .is_some_and(|lookup| *lookup.profiles == ProfileIds::Closed)
        {
            return VolumeAnswer::Closed;
        }
        match total_for_path(&mut lookup, &state, path, deadline) {
            Ok(Some(found)) => *total = Some(found),
            Ok(None) => {}
            Err(FolderLookupExpired) => {
                outcome = VolumeAnswer::Expired;
                break;
            }
        }
    }
    if let (Some(index), Some(lookup)) = (&state.index, lookup) {
        state.search.cache_folder_ids(&index.table, lookup.resolved);
    }
    outcome
}

/// Returns an unavailable reply with one empty position per validated path.
fn unavailable(count: usize) -> Reply {
    Reply {
        totals: Some(FolderTotalsReply {
            totals: vec![None; count],
            busy: false,
        }),
        ..Reply::default()
    }
}

/// True while the volume's index is a search-only generation that has no totals yet.
fn is_search_only(state: &State) -> bool {
    state
        .index
        .as_ref()
        .is_some_and(|index| index.is_search_only())
}

/// Checks the volume prefix and separator before accessing its totals storage.
fn matches_volume(state: &State, path: &str) -> bool {
    let root = state.status.root.trim_end_matches(['/', '\\']);
    path.get(..root.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(root))
        && matches!(path.as_bytes().get(root.len()), None | Some(b'/' | b'\\'))
}

/// One volume's lazy folder lookup, cached profile ids, and newly resolved folder ids for this
/// request; the underlying `FolderLookup` is only constructed on a cache miss.
struct VolumeLookup<'a> {
    folders: Option<FolderLookup<'a>>,
    profiles: Cow<'a, ProfileIds>,
    resolved: Vec<(String, u32)>,
}

/// Takes the volume's cached profile ids before `deadline` and defers constructing
/// `FolderLookup` until a requested path misses `SearchIndex`'s per-generation folder cache.
fn volume_lookup(state: &State, deadline: Instant) -> Option<VolumeLookup<'_>> {
    let table = &state.index.as_ref()?.table;
    let profiles = state.search.profile_ids(table, deadline);
    Some(VolumeLookup {
        folders: None,
        profiles,
        resolved: Vec::new(),
    })
}

/// Normalizes a folder path the way `FolderLookup` folds segments (trailing slashes trimmed,
/// forward slashes normalized to `\`, lowercased).
fn normalize_folder_path(path: &str) -> String {
    path.trim_end_matches(['/', '\\'])
        .replace('/', "\\")
        .to_lowercase()
}

fn folds_to(name: &str, folded: &str) -> bool {
    if name.is_ascii() {
        folded.is_ascii() && name.eq_ignore_ascii_case(folded)
    } else {
        name.to_lowercase() == folded
    }
}

/// Verifies in O(depth) that `id` is still a live folder rooted at slot 0 whose ancestor names
/// match `normalized`; protects against even untracked in-place renames.
fn matches_cached_path(table: &NameTable, id: u32, normalized: &str) -> bool {
    if table.totals(id).is_none() {
        return false;
    }
    let mut current = Some(id);
    let mut last = id;
    for part in normalized.rsplit('\\') {
        let Some(at) = current else {
            return false;
        };
        let Some(name) = table.name(at) else {
            return false;
        };
        if !folds_to(name, part) {
            return false;
        }
        last = at;
        current = table.parent(at);
    }
    current.is_none() && last == 0
}

fn resolve_folder_id<'a>(
    lookup: &mut VolumeLookup<'a>,
    state: &'a State,
    table: &'a NameTable,
    path: &str,
    deadline: Instant,
) -> Result<Option<u32>, FolderLookupExpired> {
    let key = normalize_folder_path(path);
    if let Some(id) = state
        .search
        .cached_folder_id(table, &key)
        .filter(|&id| matches_cached_path(table, id, &key))
    {
        return Ok(Some(id));
    }
    let folders = lookup.folders.get_or_insert_with(|| {
        #[cfg(test)]
        state.search.note_folder_lookup();
        table.folder_lookup()
    });
    let found = folders.find_folder(path, deadline)?;
    if let Some(id) = found {
        lookup.resolved.push((key, id));
    }
    Ok(found)
}

/// Looks up a matched full-generation path, failing when its deadline expires; a path at or
/// under a folder the profile scope hides is treated as missing.
fn total_for_path<'a>(
    lookup: &mut Option<VolumeLookup<'a>>,
    state: &'a State,
    path: &str,
    deadline: Instant,
) -> Result<Option<FolderTotals>, FolderLookupExpired> {
    if Instant::now() >= deadline {
        return Err(FolderLookupExpired);
    }
    let complete =
        state.status.progress.is_none() && state.status.errors.is_empty() && state.index.is_some();
    let id = match (lookup, state.index.as_ref()) {
        (Some(lookup), Some(index)) => {
            resolve_folder_id(lookup, state, &index.table, path, deadline)?
                .filter(|&id| !lookup.profiles.hides_path(&index.table, id))
        }
        _ => None,
    };
    let found = state
        .index
        .as_ref()
        .and_then(|index| index.table.totals(id?));
    Ok(match found {
        Some(found) => Some(FolderTotals {
            bytes: found.bytes,
            files: found.files,
            folders: found.folders,
            complete,
        }),
        None if !complete => Some(FolderTotals::default()),
        None => None,
    })
}

#[cfg(test)]
#[path = "totals_tests.rs"]
mod tests;
