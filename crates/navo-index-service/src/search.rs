use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock, PoisonError, RwLock};
use std::time::Instant;

use navo_index::pipe::{self, CancelToken, Hit, Request};
use navo_index::table::NameTable;
use navo_store::Search;

use super::profiles::{PROFILE_LOOKUP_BUDGET, ProfileIds, ProfileScope, TimeoutNotice};

const MAX_DEPTH: usize = 4096;
const MAX_CACHED_FOLDERS: usize = 16_384;

/// Identifies one `NameTable` generation so cached folder ids never cross table swaps or resizes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TableStamp {
    ptr: usize,
    slots: u32,
    live: usize,
}

impl TableStamp {
    fn of(table: &NameTable) -> Self {
        Self {
            ptr: std::ptr::from_ref(table).addr(),
            slots: table.slots(),
            live: table.len(),
        }
    }
}

#[derive(Default)]
struct FolderIdCache {
    stamp: Option<TableStamp>,
    entries: HashMap<String, u32>,
}

impl FolderIdCache {
    fn clear(&mut self) {
        self.stamp = None;
        self.entries.clear();
    }
}

pub(super) struct SearchIndex {
    config: Search,
    names: Vec<String>,
    paths: Vec<String>,
    profiles: Option<ProfileScope>,
    timeouts: Option<Arc<TimeoutNotice>>,
    /// The scope's ids in the volume's current table, keyed by the table's address (a cache
    /// filled under the read lock); `forget_profile_ids` empties it whenever the table changes.
    /// Never holds `Closed`.
    profile_cache: OnceLock<(usize, ProfileIds)>,
    /// Resolved normalized folder paths -> table ids for the current table generation, bounded
    /// by `MAX_CACHED_FOLDERS` and cleared on every table mutation/replacement.
    folder_ids: RwLock<FolderIdCache>,
    /// Counts profile scope resolutions, so tests can prove a cache hit.
    #[cfg(test)]
    resolutions: std::sync::atomic::AtomicUsize,
    /// Counts fresh `FolderLookup` constructions for totals queries, so tests can prove reuse.
    #[cfg(test)]
    folder_lookups: std::sync::atomic::AtomicUsize,
}

impl Default for SearchIndex {
    fn default() -> Self {
        Self::new(&Search::default())
    }
}

impl SearchIndex {
    pub fn new(config: &Search) -> Self {
        let (paths, names): (Vec<_>, Vec<_>) = config
            .exclude
            .iter()
            .cloned()
            .partition(|skip| skip.contains(['\\', '/']));
        Self {
            config: config.clone(),
            names,
            paths: paths.iter().map(|path| normalized_path(path)).collect(),
            profiles: None,
            timeouts: None,
            profile_cache: OnceLock::new(),
            folder_ids: RwLock::new(FolderIdCache::default()),
            #[cfg(test)]
            resolutions: std::sync::atomic::AtomicUsize::new(0),
            #[cfg(test)]
            folder_lookups: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// Hides other users' profile folders from hits; `None` hides nothing.
    pub fn with_profiles(mut self, profiles: Option<ProfileScope>) -> Self {
        self.profiles = profiles;
        self
    }

    /// Logs, once per service start, when a profile lookup timeout hides this volume's hits.
    pub fn with_timeout_notice(mut self, notice: Arc<TimeoutNotice>) -> Self {
        self.timeouts = Some(notice);
        self
    }

    /// Maps the profile scope to ids in `table` before `deadline`, under the caller's read lock,
    /// once per table change; a lookup that runs out of time hides every hit, is not cached and
    /// is logged once per service start.
    pub fn profile_ids(&self, table: &NameTable, deadline: Instant) -> Cow<'_, ProfileIds> {
        // The table's address keys the cache, so ids from another table are never reused.
        let key = std::ptr::from_ref(table).addr();
        if let Some((cached, ids)) = self.profile_cache.get()
            && *cached == key
        {
            return Cow::Borrowed(ids);
        }
        #[cfg(test)]
        self.resolutions
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let ids =
            ProfileIds::resolve_with(self.profiles.as_ref(), &mut table.folder_lookup(), deadline);
        if ids != ProfileIds::Closed {
            // Readers racing here hold the same read lock, so they resolved the same table.
            let (cached, kept) = self.profile_cache.get_or_init(|| (key, ids.clone()));
            if *cached == key {
                return Cow::Borrowed(kept);
            }
            return Cow::Owned(ids);
        }
        if let Some(notice) = &self.timeouts {
            notice.timed_out();
        }
        Cow::Owned(ids)
    }

    /// Drops the cached profile and folder lookup ids; call it under the write lock before the
    /// table changes.
    pub fn forget_profile_ids(&mut self) {
        self.profile_cache.take();
        self.folder_ids
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// Returns a cached folder table id for `normalized_path` when the cache matches `table`.
    pub fn cached_folder_id(&self, table: &NameTable, normalized_path: &str) -> Option<u32> {
        let cache = self
            .folder_ids
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        (cache.stamp == Some(TableStamp::of(table)))
            .then(|| cache.entries.get(normalized_path).copied())
            .flatten()
    }

    /// Stores newly resolved `(normalized_path, id)` pairs for `table`, resetting when the table
    /// generation changed or the cache would outgrow `MAX_CACHED_FOLDERS`.
    pub fn cache_folder_ids(&self, table: &NameTable, found: Vec<(String, u32)>) {
        if found.is_empty() {
            return;
        }
        let stamp = TableStamp::of(table);
        let mut cache = self
            .folder_ids
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        let stale = cache.stamp != Some(stamp);
        let full = cache.entries.len().saturating_add(found.len()) > MAX_CACHED_FOLDERS;
        if stale || full {
            cache.entries.clear();
            cache.stamp = Some(stamp);
        }
        cache.entries.extend(found);
    }

    /// Records a fresh `FolderLookup` build for totals queries.
    #[cfg(test)]
    pub fn note_folder_lookup(&self) {
        self.folder_lookups
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// How many times totals queries constructed a fresh `FolderLookup`.
    #[cfg(test)]
    pub fn folder_lookup_builds(&self) -> usize {
        self.folder_lookups
            .load(std::sync::atomic::Ordering::Relaxed)
    }

    /// How many times the profile scope was mapped to table ids.
    #[cfg(test)]
    pub fn profile_resolutions(&self) -> usize {
        self.resolutions.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub fn hits(&self, table: &NameTable, request: &Request, cancel: &CancelToken) -> Vec<Hit> {
        let profiles = self.profile_ids(table, Instant::now() + PROFILE_LOOKUP_BUDGET);
        navo_index::search::search_filtered_with(
            table,
            &request.terms(),
            &navo_index::search::SearchOptions {
                limit: pipe::MAX_HITS,
                cancel: &|| cancel.is_cancelled(),
                include: &|| {
                    let mut eligibility = Eligibility::new(table, self, &profiles);
                    move |id| eligibility.includes(id)
                },
            },
        )
        .into_iter()
        .filter_map(|hit| {
            Some(Hit {
                path: table.path_with(hit.id, '\\')?,
                flags: table.flags(hit.id)?.bits(),
                score: hit.score,
                indices: hit.indices,
            })
        })
        .collect()
    }
}

struct Eligibility<'a> {
    table: &'a NameTable,
    index: &'a SearchIndex,
    profiles: &'a ProfileIds,
    folders: HashMap<u32, bool>,
    #[cfg(test)]
    evaluated: usize,
}

impl<'a> Eligibility<'a> {
    fn new(table: &'a NameTable, index: &'a SearchIndex, profiles: &'a ProfileIds) -> Self {
        Self {
            table,
            index,
            profiles,
            folders: HashMap::new(),
            #[cfg(test)]
            evaluated: 0,
        }
    }

    fn includes(&mut self, id: u32) -> bool {
        if self.self_excluded(id) {
            return false;
        }
        match self.table.parent(id) {
            Some(parent) => self.folder_included(parent),
            None => selected_root(self.table, id, &self.index.config.drives),
        }
    }

    fn folder_included(&mut self, start: u32) -> bool {
        let mut chain = Vec::new();
        let mut current = start;
        let keep = loop {
            if let Some(&known) = self.folders.get(&current) {
                break known;
            }
            chain.push(current);
            if chain.len() >= MAX_DEPTH || self.self_excluded(current) {
                break false;
            }
            #[cfg(test)]
            {
                self.evaluated += 1;
            }
            match self.table.parent(current) {
                Some(parent) => current = parent,
                None => break selected_root(self.table, current, &self.index.config.drives),
            }
        };
        for id in chain {
            self.folders.insert(id, keep);
        }
        keep
    }

    /// True when `id` itself is excluded by name, by path or as another user's profile.
    fn self_excluded(&self, id: u32) -> bool {
        self.profiles.hides(id, self.table.parent(id))
            || self
                .table
                .name(id)
                .is_none_or(|name| self.index.excluded(self.table, id, name))
    }
}

fn selected_root(table: &NameTable, id: u32, drives: &[String]) -> bool {
    drives.is_empty()
        || drives.iter().any(|drive| {
            table
                .name(id)
                .is_some_and(|root| root.eq_ignore_ascii_case(drive.trim_end_matches(['\\', '/'])))
        })
}

impl SearchIndex {
    fn excluded(&self, table: &NameTable, id: u32, name: &str) -> bool {
        if self
            .names
            .iter()
            .any(|skip| name.eq_ignore_ascii_case(skip))
        {
            return true;
        }
        !self.paths.is_empty()
            && table.path_with(id, '\\').is_some_and(|path| {
                self.paths
                    .iter()
                    .any(|skip| path.eq_ignore_ascii_case(skip))
            })
    }
}

#[cfg(test)]
static NORMALIZATIONS: std::sync::LazyLock<std::sync::Mutex<HashMap<String, usize>>> =
    std::sync::LazyLock::new(Default::default);

fn normalized_path(path: &str) -> String {
    #[cfg(test)]
    {
        let mut counts = NORMALIZATIONS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *counts.entry(path.to_owned()).or_default() += 1;
    }
    path.replace('/', "\\").trim_end_matches('\\').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use navo_index::pipe::QueryTerm;
    use navo_index::table::{Flags, NO_PARENT};

    #[test]
    fn excluded_matches_and_unselected_drives_never_take_the_top_five_hundred() {
        let mut table = NameTable::new();
        let root = table.push(NO_PARENT, "C:", Flags::FOLDER).unwrap();
        let skip = table.push(root, "skip", Flags::FOLDER).unwrap();
        let other = table.push(NO_PARENT, "D:", Flags::FOLDER).unwrap();
        for parent in [skip, other] {
            for _ in 0..600 {
                table.push(parent, "match", Flags::NONE).unwrap();
            }
        }
        for name in ["match-allowed-a", "match-allowed-b", "match-allowed-c"] {
            table.push(root, name, Flags::NONE).unwrap();
        }
        let request = Request {
            terms: vec![QueryTerm::Name("match".into())],
        };
        for exclusion in ["skip", "c:/skip/"] {
            let config = Search {
                drives: vec!["C:\\".into()],
                exclude: vec![exclusion.into()],
                ..Search::default()
            };
            let selected = SearchIndex::new(&config);
            let hits = selected.hits(&table, &request, &CancelToken::new());
            assert_eq!(hits.len(), 3);
            assert!(
                hits.iter()
                    .all(|hit| hit.path.starts_with("C:\\match-allowed"))
            );
        }
    }

    #[test]
    fn a_query_checks_each_ancestor_once_and_never_scans_every_slot() {
        let mut table = NameTable::new();
        let root = table.push(NO_PARENT, "C:", Flags::FOLDER).unwrap();
        let folder = table.push(root, "work", Flags::FOLDER).unwrap();
        for _ in 0..5_000 {
            table.push(folder, "noise", Flags::NONE).unwrap();
        }
        let matches: Vec<u32> = (0..300)
            .map(|_| table.push(folder, "match", Flags::NONE).unwrap())
            .collect();
        let config = Search {
            exclude: vec!["skip".into()],
            ..Search::default()
        };
        let index = SearchIndex::new(&config);
        let mut eligibility = Eligibility::new(&table, &index, &ProfileIds::Open);
        assert!(matches.iter().all(|&id| eligibility.includes(id)));
        assert_eq!(eligibility.evaluated, 2);
    }

    #[test]
    fn a_million_candidates_normalize_each_path_exclusion_only_once() {
        let exclusion = "c:/million-candidate-exclusion/";
        NORMALIZATIONS.lock().unwrap().remove(exclusion);
        let mut table = NameTable::new();
        let root = table.push(NO_PARENT, "C:", Flags::FOLDER).unwrap();
        let folder = table.push(root, "work", Flags::FOLDER).unwrap();
        for _ in 0..1_000_000 {
            table.push(folder, "match", Flags::NONE).unwrap();
        }
        let index = SearchIndex::new(&Search {
            exclude: vec![exclusion.into()],
            ..Search::default()
        });
        let request = Request {
            terms: vec![QueryTerm::Name("match".into())],
        };
        assert_eq!(
            index.hits(&table, &request, &CancelToken::new()).len(),
            pipe::MAX_HITS
        );
        assert_eq!(NORMALIZATIONS.lock().unwrap().get(exclusion), Some(&1));
    }

    #[test]
    fn moving_a_folder_rebuilds_its_descendants_eligibility() {
        let mut table = NameTable::new();
        let root = table.push(NO_PARENT, "C:", Flags::FOLDER).unwrap();
        let folder = table.push(root, "allowed", Flags::FOLDER).unwrap();
        table.push(folder, "match", Flags::NONE).unwrap();
        let config = Search {
            exclude: vec!["skip".into()],
            ..Search::default()
        };
        let request = Request {
            terms: vec![QueryTerm::Name("match".into())],
        };
        assert_eq!(
            SearchIndex::new(&config)
                .hits(&table, &request, &CancelToken::new())
                .len(),
            1
        );
        table.rename(folder, root, "skip").unwrap();
        assert!(
            SearchIndex::new(&config)
                .hits(&table, &request, &CancelToken::new())
                .is_empty()
        );
    }
}

#[cfg(test)]
mod default_tests {
    use super::*;
    use navo_index::{
        pipe::QueryTerm,
        table::{Flags, NO_PARENT},
    };
    #[test]
    fn default_construction_keeps_the_default_folder_exclusions() {
        let mut table = NameTable::new();
        let root = table.push(NO_PARENT, "C:", Flags::FOLDER).unwrap();
        let skipped = table.push(root, "$Recycle.Bin", Flags::FOLDER).unwrap();
        table.push(skipped, "match", Flags::NONE).unwrap();
        let query = Request {
            terms: vec![QueryTerm::Name("match".into())],
        };
        assert!(
            SearchIndex::default()
                .hits(&table, &query, &CancelToken::new())
                .is_empty()
        );
    }
}
