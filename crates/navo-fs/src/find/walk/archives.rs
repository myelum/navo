use std::path::{MAIN_SEPARATOR, MAIN_SEPARATOR_STR};

use navo_core::find::{Compiled, FileHits, scan};
use navo_core::{Location, ProviderPath};

use super::Walk;
use crate::archive::{self, ArchiveEntry, ENTRY_LIMIT, EntryAt, Stamp};
use crate::find::{FindError, FoundFile, FoundOrigin};
use crate::{Attributes, EntryKind, FsEntry, os_path};

impl Walk<'_> {
    pub(super) fn archive(
        &mut self,
        location: &Location,
        found: &FoundFile,
        compiled: &Compiled,
    ) -> Result<(), FindError> {
        if !archive::has_archive_name(&found.entry.name.to_text()) {
            return Ok(());
        }
        let path = os_path(location).map_err(FindError::Filesystem)?;
        self.progress.current = Some(location.clone());
        let listing = archive::list_archive(&path, self.cancel.as_atomic_bool());
        self.check_cancelled()?;
        let Ok(listing) = listing else {
            self.progress.skipped += 1;
            return Ok(());
        };
        if listing.truncated {
            self.progress.skipped += 1;
        }
        for (index, entry) in listing.entries.into_iter().enumerate() {
            self.check_cancelled()?;
            if !entry.kind.is_folder() {
                let member = entry.name.replace('\\', "/");
                let relative = format!(
                    "{}{MAIN_SEPARATOR}{}",
                    found.relative.to_text(),
                    member.replace('/', MAIN_SEPARATOR_STR)
                );
                let found = FoundFile {
                    relative: ProviderPath::from_text(&relative),
                    entry: describe(&entry),
                    hits: FileHits::default(),
                    origin: FoundOrigin::Member(member),
                };
                self.archive_entry((&path, index), found, compiled)?;
            }
            self.flush_if_due()?;
        }
        Ok(())
    }

    fn archive_entry(
        &mut self,
        source: (&std::path::Path, usize),
        mut found: FoundFile,
        compiled: &Compiled,
    ) -> Result<(), FindError> {
        self.progress.scanned += 1;
        if found.entry.size > ENTRY_LIMIT {
            self.progress.skipped += 1;
            return Ok(());
        }
        if !self.filters.file(None, &found.entry) {
            return Ok(());
        }
        if compiled.needs_scan() {
            let at = EntryAt {
                index: source.1,
                limit: ENTRY_LIMIT,
            };
            let bytes = archive::read_archive_entry(source.0, at, self.cancel.as_atomic_bool());
            self.check_cancelled()?;
            let result = bytes
                .map_err(std::io::Error::other)
                .and_then(|bytes| scan(bytes.as_slice(), compiled, self.cancel.as_atomic_bool()));
            match result {
                Ok(hits) => found.hits = hits,
                Err(_) => {
                    self.progress.skipped += 1;
                    return Ok(());
                }
            }
        }
        self.record((found, None), compiled.needs_scan())
    }
}

fn describe(entry: &ArchiveEntry) -> FsEntry {
    let name = entry.name.rsplit(['/', '\\']).next().unwrap_or_default();
    let modified_ms = entry.modified.map(|stamp| match stamp {
        Stamp::UnixMs(value) => value,
        Stamp::Local(value) => {
            let date = navo_core::find::Date {
                year: value.year,
                month: value.month,
                day: value.day,
            };
            crate::find::date_days(date) * 86_400_000
                + i64::from(value.hour) * 3_600_000
                + i64::from(value.minute) * 60_000
        }
    });
    FsEntry {
        name: ProviderPath::from_text(name),
        kind: EntryKind::File,
        size: entry.size,
        modified_ms,
        attributes: Attributes {
            hidden: name.starts_with('.'),
            ..Attributes::default()
        },
    }
}
