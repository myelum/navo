use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use navo_core::encoding::{EncodeError, Encoding, TextEncoding};
use navo_core::line_ends::LineEnds;
use navo_core::marks::{Bookmarks, MarkSet, SearchHistory};
use navo_core::paging::{ByteSource, LineIndex, Needle};
use navo_core::{Location, ProviderPath};
use navo_fs::archive::ArchiveListing;
pub use navo_fs::{HexFileStamp, HexSaveError};
pub use navo_store::{DraftRecord, DraftSaveOutcome};

use super::lsp::{OpenLsp, no_lsp};
use super::pdf::{OpenPdf, no_pdf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileStamp {
    pub len: u64,
    pub modified_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileText {
    pub text: String,
    pub read_only: bool,
    pub crlf: bool,
    pub stamp: Option<FileStamp>,
    pub encoding: TextEncoding,
    pub ends: Option<Arc<LineEnds>>,
}

impl FileText {
    #[must_use]
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            read_only: false,
            crlf: false,
            stamp: None,
            encoding: TextEncoding::default(),
            ends: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Save<'a> {
    pub text: &'a str,
    pub crlf: bool,
    pub expected: Option<FileStamp>,
    pub encoding: TextEncoding,
    pub ends: Option<&'a LineEnds>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    pub stamp: Option<FileStamp>,
    pub ends: Option<LineEnds>,
}

impl From<Option<FileStamp>> for Saved {
    fn from(stamp: Option<FileStamp>) -> Self {
        Self { stamp, ends: None }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveError {
    Changed,
    Failed(String),
    /// The text holds a character the target encoding cannot write or would read back changed.
    Encode(EncodeError),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Head {
    pub bytes: Vec<u8>,
    pub len: u64,
}

pub type SharedSource = Arc<dyn ByteSource + Send + Sync>;
pub type Reopen = Arc<dyn Fn() -> Result<Box<dyn ByteSource + Send>, String> + Send + Sync>;
pub type IndexRun = Arc<
    dyn Fn(&AtomicBool, &mut dyn FnMut(&LineIndex)) -> Result<Option<LineIndex>, String>
        + Send
        + Sync,
>;

pub struct Paged {
    pub source: SharedSource,
    pub reopen: Reopen,
    pub index: IndexRun,
    pub summary: Option<String>,
    pub problem: Option<String>,
    pub editable: bool,
    pub stamp: Option<FileStamp>,
}

#[derive(Debug, Clone, Copy)]
pub struct HexSave<'a> {
    pub patches: &'a BTreeMap<u64, u8>,
    pub expected: Option<&'a HexFileStamp>,
    pub fallback_stamp: Option<FileStamp>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HexSaved {
    pub stamp: Option<HexFileStamp>,
    pub file_stamp: Option<FileStamp>,
}

type Read = Arc<dyn Fn(&Location) -> Result<FileText, String> + Send + Sync>;
type ReadAs = Arc<dyn Fn(&Location, &'static Encoding) -> Result<FileText, String> + Send + Sync>;
type Write = Arc<dyn Fn(&Location, &Save<'_>) -> Result<Saved, SaveError> + Send + Sync>;
type ReadHexStamp = Arc<dyn Fn(&Location) -> Result<Option<HexFileStamp>, String> + Send + Sync>;
type WriteHex =
    Arc<dyn Fn(&Location, &HexSave<'_>) -> Result<HexSaved, HexSaveError> + Send + Sync>;
type ReadHead = Arc<dyn Fn(&Location) -> Result<Head, String> + Send + Sync>;
type OpenPaged = Arc<dyn Fn(&Location) -> Result<Paged, String> + Send + Sync>;
type OpenPagedAs = Arc<dyn Fn(&Location, &'static Encoding) -> Result<Paged, String> + Send + Sync>;
type ListArchive =
    Arc<dyn Fn(&Location, &AtomicBool) -> Result<ArchiveListing, String> + Send + Sync>;
type ReadArchiveEntry =
    Arc<dyn Fn(&Location, usize, &AtomicBool) -> Result<Vec<u8>, String> + Send + Sync>;
type LoadMemory = Arc<dyn Fn(&Location, FileStamp) -> Option<(MarkSet, Bookmarks)> + Send + Sync>;
type SaveMemory = Arc<dyn Fn(&Location, FileStamp, &MarkSet, &Bookmarks) + Send + Sync>;
type LoadDraft = Arc<dyn Fn(&Location) -> Result<Option<DraftRecord>, String> + Send + Sync>;
type SaveDraft = Arc<
    dyn Fn(&Location, &[u8], Option<FileStamp>) -> Result<DraftSaveOutcome, String> + Send + Sync,
>;
type DeleteDraft = Arc<dyn Fn(&Location) + Send + Sync>;
type LoadHistory = Arc<dyn Fn() -> SearchHistory + Send + Sync>;
type Remember = Arc<dyn Fn(&Needle) + Send + Sync>;
pub type ReadBytes = Arc<dyn Fn(&Location, u64) -> Result<Vec<u8>, String> + Send + Sync>;
pub type ReadRange = Arc<dyn Fn(&Location, u64, usize) -> Result<Vec<u8>, String> + Send + Sync>;
type CompanionNames =
    Arc<dyn Fn(&Location, &AtomicBool) -> Result<Vec<ProviderPath>, String> + Send + Sync>;
pub type ResolveLocalPath = Arc<dyn Fn(&Location) -> Option<PathBuf> + Send + Sync>;

#[derive(Clone)]
pub struct FileHooks {
    pub companions: CompanionNames,
    pub local_path: ResolveLocalPath,
    pub read: Read,
    pub read_as: ReadAs,
    pub write: Write,
    pub hex_stamp: ReadHexStamp,
    pub write_hex: WriteHex,
    pub head: ReadHead,
    pub paged: OpenPaged,
    pub paged_as: OpenPagedAs,
    pub archive: ListArchive,
    pub archive_entry: ReadArchiveEntry,
    pub memory: LoadMemory,
    pub save_memory: SaveMemory,
    pub load_draft: LoadDraft,
    pub save_draft: SaveDraft,
    pub delete_draft: DeleteDraft,
    pub history: LoadHistory,
    pub remember: Remember,
    pub bytes: ReadBytes,
    pub range: ReadRange,
    pub pdf: OpenPdf,
    pub lsp: OpenLsp,
}

impl FileHooks {
    pub fn read_with(
        &self,
        location: &Location,
        encoding: Option<&'static Encoding>,
    ) -> Result<FileText, String> {
        match encoding {
            Some(encoding) => (self.read_as)(location, encoding),
            None => (self.read)(location),
        }
    }

    pub fn paged_with(
        &self,
        location: &Location,
        encoding: Option<&'static Encoding>,
    ) -> Result<Paged, String> {
        match encoding {
            Some(encoding) => (self.paged_as)(location, encoding),
            None => (self.paged)(location),
        }
    }

    #[must_use]
    pub fn none() -> Self {
        Self {
            companions: Arc::new(|_, _| Ok(Vec::new())),
            local_path: Arc::new(|location| {
                location
                    .is_local()
                    .then(|| navo_fs::os_path(location).ok())
                    .flatten()
            }),
            read: Arc::new(|_| Err("Files cannot be opened here.".to_owned())),
            read_as: Arc::new(|_, _| Err("Files cannot be opened here.".to_owned())),
            write: Arc::new(|_, _| {
                Err(SaveError::Failed("Files cannot be saved here.".to_owned()))
            }),
            hex_stamp: Arc::new(|_| Ok(None)),
            write_hex: Arc::new(|_, _| {
                Err(HexSaveError::Failed(navo_l10n::tr("hex-edit-cannot-save")))
            }),
            head: Arc::new(|_| Err("Files cannot be opened here.".to_owned())),
            paged: Arc::new(|_| Err("Files cannot be opened here.".to_owned())),
            paged_as: Arc::new(|_, _| Err("Files cannot be opened here.".to_owned())),
            archive: Arc::new(|_, _| Err("Archives cannot be opened here.".to_owned())),
            archive_entry: Arc::new(|_, _, _| Err("Archives cannot be opened here.".to_owned())),
            memory: Arc::new(|_, _| None),
            save_memory: Arc::new(|_, _, _, _| {}),
            load_draft: Arc::new(|_| Ok(None)),
            save_draft: Arc::new(|_, _, _| {
                Ok(DraftSaveOutcome::Saved {
                    key: String::new(),
                    bytes_written: 0,
                })
            }),
            delete_draft: Arc::new(|_| {}),
            history: Arc::new(SearchHistory::default),
            remember: Arc::new(|_| {}),
            bytes: Arc::new(|_, _| Err("Files cannot be opened here.".to_owned())),
            range: Arc::new(|_, _, _| Err("Files cannot be opened here.".to_owned())),
            pdf: no_pdf(),
            lsp: no_lsp(),
        }
    }
}
