mod archives;
mod docs;
mod gitignore;

#[cfg(test)]
pub(super) use docs::doc_text;

use std::fs::File;
use std::io::{self, Cursor, Read};
use std::ops::ControlFlow;
use std::time::{Duration, Instant};

use navo_core::find::{Compiled, FileHits, FindQuery, GitRules, Skip, scan};
use navo_core::{Location, ProviderPath};

use super::{Filters, FindError, FindProgress, FoundBatch, FoundFile, FoundOrigin};
use crate::{CancelToken, EntryBatch, EntryKind, FsEntry, LocalFs, Provider, ProviderOps, os_path};
use gitignore::{IgnoreRules, is_gitignore_file};

const FILE_LIMIT: u64 = 64 * 1024 * 1024;
const BATCH_FILES: u64 = 200;
const BATCH_TIME: Duration = Duration::from_millis(100);

pub(super) struct Walk<'a> {
    filters: Filters<'a>,
    cancel: &'a CancelToken,
    sink: &'a mut dyn FnMut(FoundBatch) -> ControlFlow<()>,
    progress: FindProgress,
    files: Vec<FoundFile>,
    last: Instant,
    scanned: u64,
}

struct PendingFolder {
    location: Location,
    relative: String,
    rules: IgnoreRules,
    depth: u32,
}

impl PendingFolder {
    fn child(&self, location: Location, relative: String) -> Self {
        Self {
            location,
            relative,
            rules: self.rules.clone(),
            depth: self.depth.saturating_add(1),
        }
    }
}

impl<'a> Walk<'a> {
    pub(super) fn new(
        query: &'a FindQuery,
        compiled: &'a Compiled,
        cancel: &'a CancelToken,
        sink: &'a mut dyn FnMut(FoundBatch) -> ControlFlow<()>,
    ) -> Self {
        Self {
            filters: Filters::new(query, compiled),
            cancel,
            sink,
            progress: FindProgress::default(),
            files: Vec::new(),
            last: Instant::now(),
            scanned: 0,
        }
    }

    pub(super) fn run(
        mut self,
        root: &Location,
        compiled: &Compiled,
    ) -> Result<FindProgress, FindError> {
        let result = self.folders(root, compiled);
        self.flush()?;
        result?;
        Ok(self.progress)
    }

    fn folders(&mut self, root: &Location, compiled: &Compiled) -> Result<(), FindError> {
        let rules = if self.honours_gitignore() {
            IgnoreRules::above(root)
        } else {
            IgnoreRules::default()
        };
        let mut pending = vec![PendingFolder {
            location: root.clone(),
            relative: String::new(),
            rules,
            depth: 0,
        }];
        while let Some(mut folder) = pending.pop() {
            self.check_cancelled()?;
            self.progress.current = Some(folder.location.clone());
            match self.list(&mut folder, compiled) {
                Ok(children) => pending.extend(children.into_iter().rev()),
                Err(error @ FindError::Cancelled) => return Err(error),
                Err(error) if folder.location == *root => return Err(error),
                Err(_) => self.progress.skipped += 1,
            }
            self.flush_if_due()?;
        }
        Ok(())
    }

    fn list(
        &mut self,
        folder: &mut PendingFolder,
        compiled: &Compiled,
    ) -> Result<Vec<PendingFolder>, FindError> {
        let mut children = Vec::new();
        let mut failure = None;
        let mut is_first_batch = true;
        let location = folder.location.clone();
        let cancel = self.cancel;
        let listed = LocalFs::new().list(
            &location,
            &mut |batch: EntryBatch| {
                if std::mem::take(&mut is_first_batch) {
                    self.add_folder_rules(folder, &batch);
                }
                let result: Result<(), FindError> =
                    batch.entries.into_iter().try_for_each(|entry| {
                        children.extend(self.take(folder, entry, compiled)?);
                        Ok(())
                    });
                match result {
                    Ok(()) => ControlFlow::Continue(()),
                    Err(error) => {
                        failure = Some(error);
                        ControlFlow::Break(())
                    }
                }
            },
            cancel,
        );
        if let Some(error) = failure {
            return Err(error);
        }
        self.check_cancelled()?;
        listed.map_err(FindError::Filesystem)?;
        Ok(children)
    }

    /// Adds the folder's own `.gitignore` before its first entry is taken.
    fn add_folder_rules(&self, folder: &mut PendingFolder, first: &EntryBatch) {
        // A one-batch folder shows whether it has a `.gitignore`; a longer one is probed.
        if !self.honours_gitignore() || (first.last && !first.entries.iter().any(is_gitignore_file))
        {
            return;
        }
        if let Ok(path) = os_path(&folder.location) {
            folder.rules = folder.rules.with_folder(&path);
        }
    }

    fn honours_gitignore(&self) -> bool {
        self.filters.query.git_rules == GitRules::On
    }

    fn take(
        &mut self,
        folder: &PendingFolder,
        entry: FsEntry,
        compiled: &Compiled,
    ) -> Result<Option<PendingFolder>, FindError> {
        self.check_cancelled()?;
        let location = folder
            .location
            .join(&entry.name)
            .map_err(|error| FindError::Invalid(error.to_string()))?;
        let is_folder = entry.kind == EntryKind::Folder;
        if entry.kind != EntryKind::Link && folder.rules.ignores(&location, is_folder) {
            return Ok(None);
        }
        let name = if folder.relative.is_empty() {
            entry.name.to_text()
        } else {
            format!(
                "{}{}{}",
                folder.relative,
                std::path::MAIN_SEPARATOR,
                entry.name.to_text()
            )
        };
        let depth = self.filters.query.depth;
        if is_folder
            && depth.is_none_or(|limit| folder.depth < limit)
            && self.filters.folder(&entry)
        {
            self.flush_if_due()?;
            return Ok(Some(folder.child(location, name)));
        }
        if entry.kind == EntryKind::File {
            let found = FoundFile {
                relative: ProviderPath::from_text(&name),
                entry,
                hits: FileHits::default(),
                origin: Default::default(),
            };
            if self.filters.query.archives {
                self.archive(&location, &found, compiled)?;
            }
            self.file(&location, found, compiled)?;
        }
        self.flush_if_due()?;
        Ok(None)
    }

    fn file(
        &mut self,
        location: &Location,
        mut found: FoundFile,
        compiled: &Compiled,
    ) -> Result<(), FindError> {
        self.progress.scanned += 1;
        self.progress.current = Some(location.clone());
        if !self.filters.file(Some(location), &found.entry) {
            return Ok(());
        }
        if found.entry.size > FILE_LIMIT && self.filters.query.size.is_none() {
            self.progress.skipped += 1;
            return Ok(());
        }
        if compiled.needs_scan() {
            let Some(hits) = self.scan_entry(location, &found.entry, compiled)? else {
                return Ok(());
            };
            found.hits = hits;
        }
        self.record((found, Some(location)), compiled.needs_scan())
    }

    fn scan_entry(
        &mut self,
        location: &Location,
        entry: &FsEntry,
        compiled: &Compiled,
    ) -> Result<Option<FileHits>, FindError> {
        if let Some(ext) = self.doc_extension(entry) {
            return self.scan_doc(location, &ext, compiled).map(Some);
        }
        self.scan_file(location, compiled)
    }

    fn doc_extension(&self, entry: &FsEntry) -> Option<String> {
        if !self.filters.query.docs {
            return None;
        }
        let name = entry.name.to_text();
        let (_, ext) = name.rsplit_once('.')?;
        docs::is_doc_ext(ext).then(|| ext.to_owned())
    }

    fn scan_doc(
        &mut self,
        location: &Location,
        ext: &str,
        compiled: &Compiled,
    ) -> Result<FileHits, FindError> {
        let path = os_path(location).map_err(FindError::Filesystem)?;
        match docs::doc_text(&path, ext, self.cancel) {
            Ok(text) => {
                let hits = scan(Cursor::new(text), compiled, self.cancel.as_atomic_bool())
                    .unwrap_or_else(|_| FileHits {
                        skipped: Some(Skip::Document),
                        ..FileHits::default()
                    });
                self.check_cancelled()?;
                Ok(hits)
            }
            Err(skip) => Ok(FileHits {
                skipped: Some(skip),
                ..FileHits::default()
            }),
        }
    }

    /// Keeps a matching file. A disk file (`on_disk`) also gets what identifies it, read only for
    /// hits, so a later copy or move can tell a replacement apart.
    fn record(
        &mut self,
        (mut found, on_disk): (FoundFile, Option<&Location>),
        needs_scan: bool,
    ) -> Result<(), FindError> {
        if found.hits.skipped == Some(Skip::Cancelled) {
            return Err(FindError::Cancelled);
        }
        if found.hits.skipped.is_some() {
            self.progress.skipped += 1;
            return self.check_cancelled();
        }
        let keep = if self.filters.query.invert {
            found.hits.total == 0
        } else {
            found.hits.total > 0 || !needs_scan
        };
        if keep {
            self.progress.hits += u64::from(found.hits.total);
            self.progress.matched += 1;
            if let Some(location) = on_disk {
                found.origin = disk_origin(location);
            }
            self.files.push(found);
        }
        self.check_cancelled()
    }

    fn scan_file(
        &mut self,
        location: &Location,
        compiled: &Compiled,
    ) -> Result<Option<FileHits>, FindError> {
        let path = os_path(location).map_err(FindError::Filesystem)?;
        let result = File::open(path).and_then(|file| {
            let cancel = self.cancel;
            scan(
                ReportingReader { file, walk: self },
                compiled,
                cancel.as_atomic_bool(),
            )
        });
        self.check_cancelled()?;
        match result {
            Ok(hits) => Ok(Some(hits)),
            Err(_) => {
                self.progress.skipped += 1;
                Ok(None)
            }
        }
    }

    fn check_cancelled(&self) -> Result<(), FindError> {
        if self.cancel.is_cancelled() {
            Err(FindError::Cancelled)
        } else {
            Ok(())
        }
    }

    fn flush_if_due(&mut self) -> Result<(), FindError> {
        if self.progress.scanned - self.scanned >= BATCH_FILES || self.last.elapsed() >= BATCH_TIME
        {
            self.flush()?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), FindError> {
        self.files.sort_by_cached_key(|file| {
            let name = file.relative.to_text();
            let folder = name
                .rsplit_once(std::path::MAIN_SEPARATOR)
                .map_or(String::new(), |(folder, _)| folder.to_owned());
            (folder, name)
        });
        let batch = FoundBatch {
            files: std::mem::take(&mut self.files),
            progress: self.progress.clone(),
        };
        if (self.sink)(batch).is_break() {
            self.cancel.cancel();
            return Err(FindError::Cancelled);
        }
        self.scanned = self.progress.scanned;
        self.last = Instant::now();
        Ok(())
    }
}

/// The file ID of the disk file at `location`, or else its creation time.
fn disk_origin(location: &Location) -> FoundOrigin {
    let disk = LocalFs::new();
    if let Ok(Some(identity)) = disk.file_identity(location) {
        return FoundOrigin::Identity(identity);
    }
    let created = disk.details(location).ok().and_then(|it| it.created_ms);
    created.map_or(FoundOrigin::Disk, FoundOrigin::Created)
}

struct ReportingReader<'a, 'b> {
    file: File,
    walk: &'a mut Walk<'b>,
}

impl Read for ReportingReader<'_, '_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.walk
            .check_cancelled()
            .and_then(|()| self.walk.flush_if_due())
            .map_err(|_| io::Error::other("search cancelled"))?;
        self.file.read(buffer)
    }
}
