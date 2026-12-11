mod bulk;
mod copy;
mod ops;
mod permissions;
mod record;
mod tree;
mod watch;

use std::collections::HashMap;
use std::ops::ControlFlow;
use std::sync::{Mutex, MutexGuard, PoisonError};

use navo_core::{FsError, FsErrorKind, Location, ProviderId, ProviderPath};

use crate::watch::Depth;
use crate::{
    CancelToken, Capabilities, EntryBatch, FsEntry, LinkKey, ListSink, Provider, SizeEntry, Watch,
    WatchChange, WatchSink,
};
use tree::Tree;
use watch::Watchers;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FakeOp {
    List,
    Metadata,
    Identity,
    Mount,
    Space,
    Create,
    Copy,
    Rename,
    Replace,
    Remove,
    Recycle,
    Secure,
    Watch,
    Read,
    Flush,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    Fail(FsErrorKind),
    FailOs { kind: FsErrorKind, code: i32 },
    FailAfterEntries { kind: FsErrorKind, entries: usize },
    FailAfterBytes { kind: FsErrorKind, bytes: u64 },
    Collide,
    LinkThenFail(FsErrorKind),
    RenameThenFail(FsErrorKind),
}

type CallKey = (String, FakeOp);

#[derive(Debug, Clone, Copy, Default)]
struct SizeMetadata {
    on_disk: Option<u64>,
    link: Option<LinkKey>,
    hash: Option<[u8; 32]>,
}

#[derive(Debug)]
pub struct FakeFs {
    tree: Mutex<Tree>,
    faults: Mutex<HashMap<CallKey, Vec<(u32, Fault)>>>,
    calls: Mutex<HashMap<CallKey, u32>>,
    recycled: Mutex<Vec<String>>,
    links: Mutex<HashMap<String, String>>,
    volumes: Mutex<HashMap<String, Option<u64>>>,
    mounts: Mutex<HashMap<String, Option<u64>>>,
    without_ids: Mutex<Vec<String>>,
    path_details: Mutex<Option<(i64, u32)>>,
    aliases: Mutex<Vec<(String, String)>>,
    space: Mutex<HashMap<String, Option<u64>>>,
    sizes: Mutex<HashMap<u64, SizeMetadata>>,
    permissions: Mutex<permissions::Permissions>,
    pauses: Mutex<(usize, Vec<usize>)>,
    clock: Mutex<record::Clock>,
    batch_size: usize,
    watchable: bool,
    watchers: Watchers,
}

const DEFAULT_BATCH: usize = 512;
const ID: &str = "fake";

fn normalize(path: &str) -> &str {
    path.trim_start_matches('/')
}

fn error(kind: FsErrorKind, location: &Location) -> FsError {
    FsError {
        location: Some(location.clone()),
        ..FsError::new(kind)
    }
}

fn provider_id() -> ProviderId {
    ProviderId::new(ID).unwrap_or_else(|_| ProviderId::local())
}

impl FakeFs {
    #[must_use]
    pub fn new() -> Self {
        Self {
            tree: Mutex::new(Tree::new(false)),
            faults: Mutex::new(HashMap::new()),
            calls: Mutex::new(HashMap::new()),
            recycled: Mutex::new(Vec::new()),
            links: Mutex::new(HashMap::new()),
            volumes: Mutex::new(HashMap::new()),
            mounts: Mutex::new(HashMap::new()),
            without_ids: Mutex::new(Vec::new()),
            path_details: Mutex::new(None),
            aliases: Mutex::new(Vec::new()),
            space: Mutex::new(HashMap::new()),
            sizes: Mutex::new(HashMap::new()),
            permissions: Mutex::default(),
            pauses: Mutex::new((0, Vec::new())),
            clock: Mutex::default(),
            batch_size: DEFAULT_BATCH,
            watchable: false,
            watchers: Watchers::default(),
        }
    }

    #[must_use]
    pub fn case_insensitive(self) -> Self {
        Self {
            tree: Mutex::new(Tree::new(true)),
            ..self
        }
    }

    #[must_use]
    pub fn with_batch_size(self, size: usize) -> Self {
        Self {
            batch_size: size.max(1),
            ..self
        }
    }

    #[must_use]
    pub fn location(&self, path: &str) -> Location {
        let path = match normalize(path) {
            "" => "/".to_owned(),
            rest => rest.replace('\0', "\u{fffd}"),
        };
        Location::with_provider(provider_id(), ProviderPath::from_text(&path))
            .unwrap_or_else(|_| Location::provider_root(provider_id()))
    }

    pub fn add_folder(&self, path: &str) {
        let (existed, missing) = (self.exists(path), self.missing_folders(path));
        self.tree().add_folder(path);
        self.announce(&missing);
        self.added(path, existed);
    }

    pub fn add_file(&self, path: &str, size: u64) {
        let (existed, missing) = (self.exists(path), self.missing_folders(path));
        self.tree().add_file(path, size);
        self.announce(&missing);
        self.added(path, existed);
    }

    pub fn add_entry(&self, folder: &str, entry: FsEntry) {
        let path = format!("{}/{}", normalize(folder), entry.name.to_text());
        let (existed, missing) = (self.exists(&path), self.missing_folders(&path));
        self.tree().insert(folder, entry);
        self.announce(&missing);
        self.added(&path, existed);
    }

    pub fn remove(&self, path: &str) {
        self.tree().remove(path);
        lock(&self.links).remove(normalize(path));
        self.changed(path, WatchChange::Removed);
    }

    /// Makes `path` a second name of `of`: both report one file identity, like a hard link, a
    /// mapped drive and its share, or a SUBST drive. The two entries keep their own contents.
    pub fn share_identity(&self, path: &str, of: &str) {
        let mut tree = self.tree();
        if let Some(identity) = tree.identity(normalize(of)) {
            tree.set_identity(normalize(path), identity);
        }
    }

    pub fn rename_entry(&self, from: &str, to: &str) {
        self.tree().move_node(normalize(from), normalize(to));
        self.moved(from, to);
    }

    fn exists(&self, path: &str) -> bool {
        self.tree().metadata(normalize(path)).is_some()
    }

    fn added(&self, path: &str, existed: bool) {
        let change = if existed {
            WatchChange::Modified
        } else {
            WatchChange::Created
        };
        self.changed(path, change);
    }

    pub fn fault(&self, path: &str, op: FakeOp, on_call: u32, fault: Fault) {
        lock(&self.faults)
            .entry((normalize(path).to_owned(), op))
            .or_default()
            .push((on_call, fault));
    }

    pub fn set_on_disk(&self, path: &str, bytes: u64) {
        if let Some(id) = self.tree().identity(path) {
            lock(&self.sizes).entry(id).or_default().on_disk = Some(bytes);
        }
    }

    pub fn set_hash(&self, path: &str, hash: [u8; 32]) {
        if let Some(id) = self.tree().identity(normalize(path)) {
            lock(&self.sizes).entry(id).or_default().hash = Some(hash);
        }
    }

    pub fn set_link(&self, path: &str, key: LinkKey) {
        if let Some(id) = self.tree().identity(path) {
            lock(&self.sizes).entry(id).or_default().link = Some(key);
        }
    }

    pub fn set_volume(&self, path: &str, serial: u64) {
        self.set_volume_serial(path, Some(serial));
    }

    pub fn set_mount_identity(&self, path: &str, mount: Option<u64>) {
        lock(&self.mounts).insert(normalize(path).trim_end_matches('/').to_owned(), mount);
    }

    /// Makes the entries at and below `path` report no stable file ID, like FAT or exFAT; their
    /// volume serial still reads.
    pub fn set_without_ids(&self, path: &str) {
        lock(&self.without_ids).push(normalize(path).trim_end_matches('/').to_owned());
    }

    /// Makes every by-path source read report this creation time and these attributes, like the
    /// Windows read, so a proof without a file ID can match.
    pub fn set_path_details(&self, created_ms: i64, attributes: u32) {
        *lock(&self.path_details) = Some((created_ms, attributes));
    }

    /// Makes `path` and everything below it resolve to `real` in `canonical`, like a SUBST drive
    /// or a second mapping of one folder.
    pub fn set_alias(&self, path: &str, real: &str) {
        let trim = |at: &str| normalize(at).trim_end_matches('/').to_owned();
        lock(&self.aliases).push((trim(path), trim(real)));
    }

    /// True when `path` sits at or below one of `prefixes`.
    fn under(path: &str, prefixes: &[String]) -> bool {
        prefixes
            .iter()
            .any(|at| path == at || path.starts_with(&format!("{at}/")))
    }

    pub fn set_available_space(&self, path: &str, bytes: Option<u64>) {
        lock(&self.space).insert(normalize(path).trim_end_matches('/').to_owned(), bytes);
    }

    pub fn set_volume_serial(&self, path: &str, serial: Option<u64>) {
        lock(&self.volumes).insert(normalize(path).trim_end_matches('/').to_owned(), serial);
    }

    #[must_use]
    pub fn recycled(&self) -> Vec<String> {
        lock(&self.recycled).clone()
    }

    #[must_use]
    pub fn link_target(&self, path: &str) -> Option<String> {
        let path = normalize(path);
        let entry = self.tree().metadata(path)?;
        if entry.kind != crate::EntryKind::Link {
            return None;
        }
        lock(&self.links).get(path).cloned()
    }

    fn move_links(&self, from: &str, to: &str) {
        let mut links = lock(&self.links);
        let moved: Vec<String> = links
            .keys()
            .filter(|path| path.as_str() == from || path.starts_with(&format!("{from}/")))
            .cloned()
            .collect();
        for path in moved {
            if let Some(target) = links.remove(&path) {
                links.insert(format!("{to}{}", &path[from.len()..]), target);
            }
        }
    }

    fn tree(&self) -> MutexGuard<'_, Tree> {
        lock(&self.tree)
    }

    fn own_path(&self, location: &Location) -> Result<String, FsError> {
        if location.provider().as_str() != ID {
            return Err(error(FsErrorKind::NotFound, location));
        }
        Ok(normalize(&location.path().to_text()).to_owned())
    }

    fn record_call(&self, path: &str, op: FakeOp) -> Option<Fault> {
        let key = (path.to_owned(), op);
        let count = {
            let mut calls = lock(&self.calls);
            let count = calls.entry(key.clone()).or_insert(0);
            *count = count.saturating_add(1);
            *count
        };
        let mut faults = lock(&self.faults);
        let pending = faults.get_mut(&key)?;
        let index = pending.iter().position(|(on_call, _)| *on_call == count)?;
        Some(pending.remove(index).1)
    }
}

fn batches(entries: &[FsEntry], size: usize, failure: Option<FsErrorKind>) -> Vec<EntryBatch> {
    let mut chunks: Vec<&[FsEntry]> = entries.chunks(size).collect();
    if chunks.is_empty() && failure.is_none() {
        chunks.push(&[]);
    }
    let total = chunks.len();
    chunks
        .into_iter()
        .enumerate()
        .map(|(index, chunk)| EntryBatch {
            entries: chunk.to_vec(),
            last: failure.is_none() && index + 1 == total,
        })
        .collect()
}

fn stream(
    batches: Vec<EntryBatch>,
    failure: Option<FsErrorKind>,
    sink: &mut dyn ListSink,
    cancel: &CancelToken,
) -> Option<FsErrorKind> {
    for batch in batches {
        if cancel.is_cancelled() {
            return Some(FsErrorKind::Cancelled);
        }
        if sink.batch(batch).is_break() {
            return None;
        }
    }
    failure
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Default for FakeFs {
    fn default() -> Self {
        Self::new()
    }
}

impl Provider for FakeFs {
    fn id(&self) -> ProviderId {
        provider_id()
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            write: true,
            watch: self.watchable,
            recycle: true,
            rename: true,
        }
    }

    fn list(
        &self,
        folder: &Location,
        sink: &mut dyn ListSink,
        cancel: &CancelToken,
    ) -> Result<(), FsError> {
        let path = self.own_path(folder)?;
        let fault = self.record_call(&path, FakeOp::List);
        if cancel.is_cancelled() {
            return Err(error(FsErrorKind::Cancelled, folder));
        }
        let (limit, failure) = match fault {
            Some(
                Fault::Fail(kind) | Fault::FailOs { kind, .. } | Fault::FailAfterBytes { kind, .. },
            ) => {
                return Err(error(kind, folder));
            }
            Some(Fault::FailAfterEntries { kind, entries }) => (entries, Some(kind)),
            Some(Fault::Collide | Fault::LinkThenFail(_) | Fault::RenameThenFail(_)) | None => {
                (usize::MAX, None)
            }
        };
        let mut entries = self
            .tree()
            .children(&path)
            .map_err(|kind| error(kind, folder))?;
        entries.truncate(limit);
        match stream(
            batches(&entries, self.batch_size, failure),
            failure,
            sink,
            cancel,
        ) {
            Some(kind) => Err(error(kind, folder)),
            None => Ok(()),
        }
    }

    fn list_sizes(
        &self,
        folder: &Location,
        sink: &mut dyn FnMut(SizeEntry) -> ControlFlow<()>,
        cancel: &CancelToken,
    ) -> Result<(), FsError> {
        let path = self.own_path(folder)?;
        self.list(
            folder,
            &mut |batch: EntryBatch| {
                batch.entries.into_iter().try_for_each(|entry| {
                    let child = format!("{path}/{}", entry.name.to_text());
                    let id = self.tree().identity(&child);
                    let SizeMetadata { on_disk, link, .. } = id
                        .and_then(|id| lock(&self.sizes).get(&id).copied())
                        .unwrap_or_default();
                    sink(SizeEntry {
                        name: entry.name,
                        kind: entry.kind,
                        size: entry.size,
                        modified_ms: entry.modified_ms,
                        on_disk,
                        link,
                    })
                })
            },
            cancel,
        )
    }

    fn metadata(&self, location: &Location) -> Result<FsEntry, FsError> {
        let path = self.own_path(location)?;
        match self.record_call(&path, FakeOp::Metadata) {
            Some(
                Fault::Fail(kind)
                | Fault::FailOs { kind, .. }
                | Fault::FailAfterEntries { kind, .. }
                | Fault::FailAfterBytes { kind, .. },
            ) => Err(error(kind, location)),
            Some(Fault::Collide | Fault::LinkThenFail(_) | Fault::RenameThenFail(_)) | None => self
                .tree()
                .metadata(&path)
                .ok_or_else(|| error(FsErrorKind::NotFound, location)),
        }
    }

    fn watch(&self, folder: &Location, sink: WatchSink) -> Result<Watch, FsError> {
        self.start_watch(folder, sink, Depth::Folder)
    }

    fn watch_tree(&self, folder: &Location, sink: WatchSink) -> Result<Watch, FsError> {
        self.start_watch(folder, sink, Depth::Subtree)
    }
}

#[cfg(test)]
mod dst_tests;
#[cfg(test)]
mod tests;
