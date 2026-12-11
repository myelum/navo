//! Archives in the pane: routes archive locations to `ArchiveFs`, opens an archive from its
//! local file, leaves an archive root back to the folder that holds it and notes unsafe entries.
//! Archives are read-only: only a copy out of one is planned, as a streamed copy.

use std::sync::Arc;

use gpui_kit::SharedString;
use navo_core::{Command, Location, OpKind, PaneId};
use navo_fs::archive::{
    self, ArchiveFs, ArchiveKind, ArchiveProblem, CompressError, ExtractError, ExtractSkipReason,
    ExtractSkipped, UNSUPPORTED_METHOD, UnsafeReason,
};
use navo_fs::{FileStamp, ProviderOps, Sources};
use navo_l10n::{t, tr};

use super::Browser;
use super::operate::{Explain, PasteRefusal, Refused, StreamPaste};

/// Parameters for a native context-menu archive extraction request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractRequest {
    pub archive_root: Location,
    pub target: Location,
    pub expected: Option<FileStamp>,
}

/// Parameters for a native context-menu ZIP compression request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompressRequest {
    pub sources: Vec<Location>,
    pub target: Location,
}

/// True when `location` lies inside an archive.
pub(super) fn is_inside(location: &Location) -> bool {
    location.provider() == &archive::provider_id()
}

/// Whether a `kind` operation from `sources` into `target` writes into or out of an archive.
/// Only a copy out of an archive reads it, so every other such operation is refused.
pub(super) fn writes_archive(
    kind: OpKind,
    sources: &[Location],
    target: Option<&Location>,
) -> bool {
    target.is_some_and(is_inside) || (kind != OpKind::Copy && sources.iter().any(is_inside))
}

/// Why an archive entry named `name` is unsafe to unpack, as row text; None for a safe name.
fn unsafe_note(name: &str) -> Option<SharedString> {
    let text = match archive::unsafe_name(name)? {
        UnsafeReason::Parent => t!("archive-unsafe-parent"),
        UnsafeReason::Absolute => t!("archive-unsafe-absolute"),
        UnsafeReason::Drive => t!("archive-unsafe-drive"),
        UnsafeReason::Nul => t!("archive-unsafe-nul"),
        UnsafeReason::WindowsName => t!("archive-unsafe-windows"),
    };
    Some(text.into())
}

/// Localized reason string for a skipped archive entry during extraction.
pub(super) fn extract_refused(skipped: Vec<ExtractSkipped>) -> Vec<Refused> {
    skipped
        .into_iter()
        .map(|item| Refused {
            name: item.name,
            reason: match item.reason {
                ExtractSkipReason::Unsafe(UnsafeReason::Parent) => tr("archive-unsafe-parent"),
                ExtractSkipReason::Unsafe(UnsafeReason::Absolute) => tr("archive-unsafe-absolute"),
                ExtractSkipReason::Unsafe(UnsafeReason::Drive) => tr("archive-unsafe-drive"),
                ExtractSkipReason::Unsafe(UnsafeReason::Nul) => tr("archive-unsafe-nul"),
                ExtractSkipReason::Unsafe(UnsafeReason::WindowsName) => {
                    tr("archive-unsafe-windows")
                }
                ExtractSkipReason::Special(ArchiveKind::Symlink) => tr("archive-skip-symlink"),
                ExtractSkipReason::Special(ArchiveKind::Hardlink) => tr("archive-skip-hardlink"),
                ExtractSkipReason::Special(_) => tr("archive-skip-special"),
            },
        })
        .collect()
}

/// Localized error message for a fatal archive extraction scan error.
pub(super) fn extract_error_text(error: ExtractError) -> String {
    match error {
        ExtractError::Changed => tr("archive-extract-changed"),
        ExtractError::Truncated { limit } => {
            t!("archive-extract-truncated", limit = limit.to_string())
        }
        ExtractError::OverBudget { limit } => {
            t!(
                "archive-extract-over-budget",
                limit = crate::format::size(limit)
            )
        }
        ExtractError::Encrypted { name } => t!("archive-extract-encrypted", name = name),
        ExtractError::NotAnArchive => tr("archive-extract-not-archive"),
        ExtractError::UnsupportedMethod => tr("archive-extract-unsupported-method"),
        ExtractError::Damaged(detail) => detail,
        ExtractError::Cancelled => {
            navo_core::FsError::new(navo_core::FsErrorKind::Cancelled).message()
        }
        ExtractError::Fs(fs_error) => fs_error.message(),
    }
}

/// Localized error message for a ZIP compression failure.
pub(super) fn compress_error_text(error: CompressError) -> String {
    match error {
        CompressError::EmptySelection => tr("archive-compress-empty"),
        CompressError::NotLocal(_) => tr("archive-compress-not-local"),
        CompressError::AlreadyExists(_) => tr("archive-compress-exists"),
        CompressError::OutputInsideInput { .. } => tr("archive-compress-inside-input"),
        CompressError::UnsafeName { name, .. } => {
            t!("archive-compress-unsafe-name", name = name)
        }
        CompressError::InvalidDestination(detail) => {
            t!("archive-compress-invalid-destination", detail = detail)
        }
        CompressError::DuplicateEntry(name) => {
            t!("archive-compress-duplicate-name", name = name)
        }
        CompressError::SymlinkRefused(place) => {
            t!("archive-compress-symlink", path = place.as_str())
        }
        CompressError::SpecialFileRefused(place) => {
            t!("archive-compress-special", path = place.as_str())
        }
        CompressError::TooManyEntries { limit } => {
            t!(
                "archive-compress-too-many-entries",
                limit = limit.to_string()
            )
        }
        CompressError::OverBudget { limit } => {
            t!(
                "archive-compress-over-budget",
                limit = crate::format::size(limit)
            )
        }
        CompressError::Cancelled => {
            navo_core::FsError::new(navo_core::FsErrorKind::Cancelled).message()
        }
        CompressError::Fs(fs_error) => fs_error.message(),
    }
}

/// Localized failure message when an archive yields zero safe entries to extract.
pub(super) fn extract_empty_text(refused: &[Refused]) -> String {
    let Some(first) = refused.first() else {
        return tr("archive-extract-empty");
    };
    let count = u64::try_from(refused.len()).unwrap_or(u64::MAX);
    let label = format!("{} ({})", first.name, first.reason);
    t!("archive-extract-none-safe", count = count, first = label)
}

/// Explains a runtime archive stream read error from `ArchiveFs::last_problem`.
pub(super) fn archive_explain(archives: Arc<ArchiveFs>, archive_root: Location) -> Explain {
    Arc::new(move || match archives.last_problem(&archive_root)? {
        ArchiveProblem::Encrypted { name } => Some(t!("archive-extract-encrypted", name = name)),
        ArchiveProblem::Changed => Some(tr("archive-extract-changed")),
        ArchiveProblem::NotAnArchive => Some(tr("archive-extract-not-archive")),
        ArchiveProblem::Damaged { detail } if detail == UNSUPPORTED_METHOD => {
            Some(tr("archive-extract-unsupported-method"))
        }
        ArchiveProblem::Damaged { detail } => Some(detail),
        _ => None,
    })
}

/// A shared archive reader for the browser; it caches archive indexes between listings.
pub(super) fn reader() -> Arc<ArchiveFs> {
    Arc::new(ArchiveFs::new())
}

impl Browser {
    /// The provider that lists and reads `location`: `ArchiveFs` for archive locations, the
    /// browser's own provider for every other one.
    pub(super) fn provider_for(&self, location: &Location) -> Arc<dyn ProviderOps> {
        if is_inside(location) {
            let reader: Arc<dyn ProviderOps> = Arc::clone(&self.archives) as _;
            return reader;
        }
        Arc::clone(&self.provider)
    }

    /// Opens the local archive `file` as a folder in the active tab. False when the name is not a
    /// supported archive or the tab refused the move, so the caller launches the file instead.
    pub(super) fn open_archive(&mut self, file: &Location) -> bool {
        let Some(location) = archive::archive_root(file) else {
            return false;
        };
        self.command(&Command::PaneNavigate { location }).is_ok()
    }

    /// Leaves an archive root for the folder holding the archive, with the cursor on the archive.
    /// None when the active tab is not at an archive root; otherwise whether the move worked.
    pub(super) fn leave_archive(&mut self) -> Option<bool> {
        let (folder, name) = archive::leave_archive(self.state.active_tab().location())?;
        Some(self.open_at(folder, name))
    }

    /// Refuses a write in the active tab (new folder, rename, paste) while it shows an archive.
    #[must_use]
    pub fn archive_refusal(&self) -> Option<PasteRefusal> {
        let here = self.state.active_tab().location();
        is_inside(here).then_some(PasteRefusal::ReadOnlyArchive)
    }

    /// The streamed copy for `sources` inside an archive: the shared reader serves the bytes and
    /// the planner lists the entries first. None for sources outside archives.
    pub(super) fn archive_stream(&self, sources: &[Location]) -> Option<StreamPaste> {
        sources.first().filter(|source| is_inside(source))?;
        let reader: Arc<dyn navo_fs::SourceOps> = Arc::clone(&self.archives) as _;
        Some(StreamPaste {
            sources: Sources::new().with(reader),
            items: Vec::new(),
            refused: Vec::new(),
            items_only: false,
            explain: None,
        })
    }

    /// The row notes for `pane`'s list: unsafe-entry reasons inside an archive, none elsewhere.
    pub(crate) fn row_notes(&self, pane: PaneId) -> Option<crate::file_list::NoteFn> {
        let location = self.state.pane(pane)?.active().location();
        let note: crate::file_list::NoteFn = unsafe_note;
        is_inside(location).then_some(note)
    }
}
