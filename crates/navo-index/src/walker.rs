use std::collections::VecDeque;
use std::ops::ControlFlow;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;

use navo_core::{FsErrorKind, Location, ProviderPath, WindowsFoldKey};
use navo_fs::{CancelToken, EntryBatch, EntryKind, FsEntry, Provider};

use crate::table::{Flags, NO_PARENT, NameTable, TableError};

const WORKERS: usize = 4;
const MAX_DEPTH: u16 = 256;
const PROGRESS_EVERY: usize = 10_000;

/// Compiled exclusion rules for walking and watching one index root.
#[derive(Debug, Clone)]
pub(crate) struct Exclusions {
    names: Vec<NameRule>,
    paths: Vec<PathRule>,
}

#[derive(Debug, Clone)]
enum NameRule {
    Exact(String),
    AsciiFold(String),
    WindowsFold(WindowsFoldKey),
}

impl NameRule {
    fn compile(text: &str, folds_case: bool) -> Self {
        if !folds_case {
            Self::Exact(text.to_owned())
        } else if text.is_ascii() {
            Self::AsciiFold(text.to_owned())
        } else {
            Self::WindowsFold(ProviderPath::from_text(text).windows_fold_key())
        }
    }

    fn matches(&self, candidate: &str) -> bool {
        match self {
            Self::Exact(rule) => candidate == rule,
            Self::AsciiFold(rule) => candidate.eq_ignore_ascii_case(rule),
            Self::WindowsFold(key) => ProviderPath::from_text(candidate).windows_fold_key() == *key,
        }
    }
}

#[derive(Debug, Clone)]
struct PathRule {
    raw: String,
    location: Option<Location>,
    leaf: Option<NameRule>,
}

impl PathRule {
    fn compile(entry: &str, folds_case: bool) -> Self {
        let trimmed = trim_trailing_sep(entry);
        let normalized = normalize_windows_sep(trimmed, folds_case);
        let location = Location::new(&normalized).ok();
        let leaf_text = location
            .as_ref()
            .and_then(|loc| loc.name().map(|name| name.to_text()))
            .or_else(|| {
                trimmed
                    .rsplit(['/', '\\'])
                    .next()
                    .filter(|part| !part.is_empty() && !part.ends_with(':'))
                    .map(str::to_owned)
            });
        let leaf = leaf_text
            .as_deref()
            .map(|text| NameRule::compile(text, folds_case));
        Self {
            raw: trimmed.to_owned(),
            location,
            leaf,
        }
    }

    fn matches(&self, location: &Location, name: &str) -> bool {
        match &self.leaf {
            Some(leaf) if !leaf.matches(name) => return false,
            None if location.name().is_some() => return false,
            _ => {}
        }
        if self
            .location
            .as_ref()
            .is_some_and(|rule| location.same_place(rule))
        {
            return true;
        }
        let path = location.path().to_text();
        path == self.raw || location.as_str() == self.raw
    }
}

impl Exclusions {
    /// Compiles `exclude` entries for a root whose case-folding rule is `folds_case`.
    pub(crate) fn compile(exclude: &[String], folds_case: bool) -> Self {
        let mut names = Vec::new();
        let mut paths = Vec::new();
        for entry in exclude {
            if entry.is_empty() {
                continue;
            }
            if entry.contains('/') || entry.contains('\\') || entry.contains(':') {
                paths.push(PathRule::compile(entry, folds_case));
            } else {
                names.push(NameRule::compile(entry, folds_case));
            }
        }
        Self { names, paths }
    }

    /// True when `location` (with leaf `name`) matches an exclusion rule directly.
    pub(crate) fn matches(&self, location: &Location, name: &str) -> bool {
        if self.names.iter().any(|rule| rule.matches(name)) {
            return true;
        }
        self.paths.iter().any(|rule| rule.matches(location, name))
    }

    /// True when `location` itself or any ancestor of `location` matches an exclusion rule.
    pub(crate) fn matches_or_inside(&self, location: &Location, name: &str) -> bool {
        if self.matches(location, name) {
            return true;
        }
        std::iter::successors(location.parent(), Location::parent).any(|ancestor| {
            let ancestor_name = ancestor.name().map(|n| n.to_text()).unwrap_or_default();
            self.matches(&ancestor, &ancestor_name)
        })
    }
}

fn trim_trailing_sep(entry: &str) -> &str {
    let trimmed = entry.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        entry
    } else if trimmed.len() == 2 && trimmed.as_bytes()[1] == b':' {
        &entry[..entry.len().min(3)]
    } else {
        trimmed
    }
}

fn normalize_windows_sep(entry: &str, folds_case: bool) -> String {
    if folds_case && !entry.contains("://") && entry.contains('/') {
        entry.replace('/', "\\")
    } else {
        entry.to_owned()
    }
}

#[derive(Debug, Clone)]
pub struct Limits {
    pub max_entries: usize,
    pub exclude: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Progress {
    pub entries: usize,
    pub skipped: usize,
    pub depth_limited: usize,
    /// True when listing the walk root itself failed (as distinct from a skipped subfolder).
    pub root_failed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Complete,
    Cancelled,
    EntryLimit,
}

#[derive(Debug)]
pub struct WalkResult {
    pub table: NameTable,
    pub progress: Progress,
    pub outcome: Outcome,
}

pub fn walk(
    provider: &dyn Provider,
    root: &Location,
    limits: Limits,
    cancel: &CancelToken,
    on_progress: impl FnMut(&NameTable, Progress) + Send,
) -> Result<WalkResult, TableError> {
    let exclusions = Exclusions::compile(&limits.exclude, root.folds_case());
    let mut state = State {
        table: NameTable::new(),
        limits,
        exclusions,
        on_progress,
        pending: VecDeque::new(),
        next: VecDeque::new(),
        active: 0,
        skipped: 0,
        depth_limited: 0,
        root_failed: false,
        outcome: None,
        error: None,
        last_report: None,
    };
    state.seed(root, cancel)?;
    let shared = Shared {
        state: Mutex::new(state),
        wake: Condvar::new(),
    };
    thread::scope(|scope| {
        for _ in 0..WORKERS {
            scope.spawn(|| shared.run(provider, cancel));
        }
    });
    let mut state = shared
        .state
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner);
    state.report();
    if let Some(error) = state.error {
        return Err(error);
    }
    Ok(WalkResult {
        progress: state.progress(),
        table: state.table,
        outcome: state.outcome.unwrap_or(Outcome::Complete),
    })
}

struct Folder {
    location: Location,
    id: u32,
    depth: u16,
}

struct State<F> {
    table: NameTable,
    limits: Limits,
    exclusions: Exclusions,
    on_progress: F,
    pending: VecDeque<Folder>,
    next: VecDeque<Folder>,
    active: usize,
    skipped: usize,
    depth_limited: usize,
    root_failed: bool,
    outcome: Option<Outcome>,
    error: Option<TableError>,
    last_report: Option<Progress>,
}

impl<F: FnMut(&NameTable, Progress)> State<F> {
    fn seed(&mut self, root: &Location, cancel: &CancelToken) -> Result<(), TableError> {
        if self.stopped(cancel) {
            return Ok(());
        }
        let name = root.name().map(|name| name.to_text()).unwrap_or_default();
        if self.exclusions.matches_or_inside(root, &name) {
            self.outcome = Some(Outcome::Complete);
            return Ok(());
        }
        let id = self
            .table
            .push(NO_PARENT, &root_name(root), Flags::FOLDER)?;
        self.pending.push_back(Folder {
            location: root.clone(),
            id,
            depth: 0,
        });
        Ok(())
    }

    fn stopped(&mut self, cancel: &CancelToken) -> bool {
        if self.outcome.is_some() || self.error.is_some() {
            return true;
        }
        self.outcome = if cancel.is_cancelled() {
            Some(Outcome::Cancelled)
        } else if self.table.len() >= self.limits.max_entries {
            Some(Outcome::EntryLimit)
        } else {
            None
        };
        self.outcome.is_some()
    }

    fn take(
        &mut self,
        folder: &Folder,
        batch: EntryBatch,
        cancel: &CancelToken,
    ) -> ControlFlow<()> {
        for entry in batch.entries {
            if self.stopped(cancel) {
                return ControlFlow::Break(());
            }
            if let Err(error) = self.record(folder, &entry) {
                self.error = Some(error);
                return ControlFlow::Break(());
            }
        }
        if self.stopped(cancel) {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    }

    fn record(&mut self, folder: &Folder, entry: &FsEntry) -> Result<(), TableError> {
        let Ok(location) = folder.location.join(&entry.name) else {
            self.skipped += usize::from(entry.kind == EntryKind::Folder);
            return Ok(());
        };
        let name = entry.name.to_text();
        if self.excluded(&location, &name) {
            return Ok(());
        }
        let id = self.table.push(folder.id, &name, flags(entry))?;
        if entry.kind == EntryKind::Folder && !entry.attributes.link_to_folder {
            let depth = folder.depth + 1;
            if depth == MAX_DEPTH {
                self.depth_limited += 1;
            } else {
                self.next.push_back(Folder {
                    location,
                    id,
                    depth,
                });
            }
        }
        if self.table.len().is_multiple_of(PROGRESS_EVERY) {
            self.report();
        }
        Ok(())
    }

    fn excluded(&self, location: &Location, name: &str) -> bool {
        self.exclusions.matches(location, name)
    }

    fn progress(&self) -> Progress {
        Progress {
            entries: self.table.len(),
            skipped: self.skipped,
            depth_limited: self.depth_limited,
            root_failed: self.root_failed,
        }
    }

    fn report(&mut self) {
        let progress = self.progress();
        if self.last_report != Some(progress) {
            (self.on_progress)(&self.table, progress);
            self.last_report = Some(progress);
        }
    }
}

struct Shared<F> {
    state: Mutex<State<F>>,
    wake: Condvar,
}

impl<F: FnMut(&NameTable, Progress) + Send> Shared<F> {
    fn run(&self, provider: &dyn Provider, cancel: &CancelToken) {
        while let Some(folder) = self.next_folder(cancel) {
            let mut sink = |batch| self.lock().take(&folder, batch, cancel);
            let result = provider.list(&folder.location, &mut sink, cancel);
            let mut state = self.lock();
            state.active -= 1;
            match result {
                Err(error) if error.kind == FsErrorKind::Cancelled => {
                    state.outcome = Some(Outcome::Cancelled);
                }
                Err(_) => {
                    state.skipped += 1;
                    state.root_failed |= folder.depth == 0;
                }
                Ok(()) => {}
            }
            self.wake.notify_all();
        }
    }

    fn next_folder(&self, cancel: &CancelToken) -> Option<Folder> {
        let mut state = self.lock();
        loop {
            if state.stopped(cancel) {
                self.wake.notify_all();
                return None;
            }
            if let Some(folder) = state.pending.pop_front() {
                state.active += 1;
                return Some(folder);
            }
            if state.active == 0 && state.next.is_empty() {
                state.outcome = Some(Outcome::Complete);
                self.wake.notify_all();
                return None;
            }
            if state.active == 0 {
                state.pending = std::mem::take(&mut state.next);
                continue;
            }
            state = self
                .wake
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn lock(&self) -> MutexGuard<'_, State<F>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn flags(entry: &FsEntry) -> Flags {
    let mut flags = Flags::NONE;
    if entry.kind == EntryKind::Folder || entry.attributes.link_to_folder {
        flags = flags | Flags::FOLDER;
    }
    if entry.kind == EntryKind::Link {
        flags = flags | Flags::REPARSE;
    }
    if entry.attributes.hidden {
        flags = flags | Flags::HIDDEN;
    }
    if entry.attributes.system {
        flags = flags | Flags::SYSTEM;
    }
    flags
}

fn root_name(root: &Location) -> String {
    let text = root.path().to_text();
    if root.is_local() && root.root().path().to_text().ends_with('\\') {
        text.trim_end_matches(['\\', '/']).to_owned()
    } else {
        text.trim_end_matches('/').to_owned()
    }
}

#[cfg(test)]
mod tests;
