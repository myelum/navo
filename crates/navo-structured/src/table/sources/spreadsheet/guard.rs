//! Archive safety guards for XLSX and ODS spreadsheets (size caps, consistency, single-pass bounds).

use std::fs::File;
use std::io::{self, BufReader, Cursor, ErrorKind, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use calamine::XlsxError;
use zip::ZipArchive;
use zip::read::ZipReadOptions;

use super::ods_guard::build_validated_ods_archive;
use crate::table::sources::SourceError;

/// Maximum compressed spreadsheet file size opened on disk (64 MiB).
pub const MAX_SPREADSHEET_FILE_BYTES: u64 = 64 * 1024 * 1024;

/// Maximum number of ZIP entries allowed inside an XLSX or ODS archive.
pub const MAX_ZIP_ENTRIES: usize = 4_096;

/// Maximum actual uncompressed size allowed for any single ZIP entry (64 MiB).
pub const MAX_ZIP_ENTRY_BYTES: u64 = 64 * 1024 * 1024;

/// Maximum total actual uncompressed bytes across all ZIP entries (128 MiB).
pub const MAX_ZIP_UNCOMPRESSED_BYTES: u64 = 128 * 1024 * 1024;

/// Maximum declared expansion ratio allowed for large ZIP entries (>= 4 MiB uncompressed).
pub const MAX_ZIP_COMPRESSION_RATIO: u64 = 500;

/// Minimum entry uncompressed size before [`MAX_ZIP_COMPRESSION_RATIO`] applies (4 MiB).
const RATIO_CHECK_MIN_BYTES: u64 = 4 * 1024 * 1024;

/// Maximum number of data rows read from a single worksheet.
pub const MAX_SPREADSHEET_ROWS: usize = 250_000;

/// Maximum expanded non-empty cells permitted when pre-scanning ODS `content.xml`.
pub const MAX_ODS_EXPANDED_CELLS: usize = 2_000_000;

const ZIP_LOCAL_MAGIC: &[u8; 4] = b"PK\x03\x04";
const ZIP_EMPTY_MAGIC: &[u8; 4] = b"PK\x05\x06";
const ODS_MIMETYPE: &[u8] = b"application/vnd.oasis.opendocument.spreadsheet";
const BUDGET_OVERHEAD_BYTES: u64 = 64 * 1024;

/// Shared per-operation raw-byte read budget for [`CappedArchiveReader`].
#[derive(Clone, Debug)]
pub(super) struct ReadBudget {
    remaining: Arc<AtomicU64>,
}

impl ReadBudget {
    pub(super) fn new(limit: u64) -> Self {
        Self {
            remaining: Arc::new(AtomicU64::new(limit)),
        }
    }

    pub(super) fn reset(&self, limit: u64) {
        self.remaining.store(limit, Ordering::Relaxed);
    }

    fn consume(&self, bytes: u64) -> io::Result<()> {
        let mut current = self.remaining.load(Ordering::Relaxed);
        loop {
            if bytes > current {
                self.remaining.store(0, Ordering::Relaxed);
                return Err(io::Error::new(
                    ErrorKind::InvalidData,
                    "archive read exceeded per-operation byte budget",
                ));
            }
            match self.remaining.compare_exchange_weak(
                current,
                current - bytes,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => return Ok(()),
                Err(next) => current = next,
            }
        }
    }
}

/// Bounded `Read + Seek` wrapper pinning reads/seeks to the validated file size and read budget.
pub(super) struct CappedArchiveReader<R> {
    inner: R,
    max_len: u64,
    pos: u64,
    budget: ReadBudget,
}

impl<R> CappedArchiveReader<R> {
    pub(super) fn new(inner: R, max_len: u64, budget: ReadBudget) -> Self {
        Self {
            inner,
            max_len,
            pos: 0,
            budget,
        }
    }
}

impl<R: Read> Read for CappedArchiveReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.pos >= self.max_len {
            return Ok(0);
        }
        let max_avail = usize::try_from(self.max_len - self.pos).unwrap_or(usize::MAX);
        let limit = buf.len().min(max_avail);
        let count = self.inner.read(&mut buf[..limit])?;
        self.pos = self.pos.saturating_add(count as u64);
        self.budget.consume(count as u64)?;
        Ok(count)
    }
}

impl<R: Seek> Seek for CappedArchiveReader<R> {
    fn seek(&mut self, style: SeekFrom) -> io::Result<u64> {
        let target: i128 = match style {
            SeekFrom::Start(offset) => i128::from(offset),
            SeekFrom::Current(delta) => i128::from(self.pos) + i128::from(delta),
            SeekFrom::End(delta) => i128::from(self.max_len) + i128::from(delta),
        };
        if target < 0 {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                "seek before start of archive",
            ));
        }
        let next = u64::try_from(target).map_err(|_| {
            io::Error::new(ErrorKind::InvalidData, "archive seek offset overflows u64")
        })?;
        if next > self.max_len {
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                "archive seek past validated file length",
            ));
        }
        if next != self.pos {
            self.inner.seek(SeekFrom::Start(next))?;
            self.pos = next;
        }
        Ok(self.pos)
    }
}

/// Validated, ready-to-parse spreadsheet container handoff for `calamine`.
pub(super) enum ValidatedArchive {
    Xlsx {
        reader: CappedArchiveReader<BufReader<File>>,
        budget: ReadBudget,
        op_budget: u64,
    },
    Ods(Cursor<Vec<u8>>),
}

struct ZipMetadataSummary {
    has_xlsx: bool,
    mimetype_index: Option<usize>,
    content_xml_bytes: u64,
}

pub(super) fn io_err(path: &Path, source: io::Error) -> SourceError {
    SourceError::Io {
        path: path.to_path_buf(),
        source,
    }
}

/// Returns `true` when an error message came from `zip`'s declared-size enforcement or our cap.
pub(super) fn is_size_limit_message(message: &str) -> bool {
    message.contains("larger than its declared uncompressed size")
        || message.contains("uncompressed size mismatch")
        || message.contains("overlapping entries")
        || message.contains("exceeded per-operation byte budget")
        || message.contains("exceeds uncompressed byte cap")
}

/// Maps `XlsxError` to `SourceError::TooLarge` when a zip-bomb / size-cap guard tripped.
pub(super) fn classify_xlsx_error(err: XlsxError, path: &Path) -> SourceError {
    let detail = err.to_string();
    if is_size_limit_message(&detail) {
        return SourceError::TooLarge {
            path: path.to_path_buf(),
            detail,
        };
    }
    SourceError::Spreadsheet { message: detail }
}

/// Opens `path`, verifies compressed file size <= [`MAX_SPREADSHEET_FILE_BYTES`], and checks magic.
pub(super) fn open_and_check_header(path: &Path) -> Result<(File, u64), SourceError> {
    let mut file = File::open(path).map_err(|source| io_err(path, source))?;
    let len = file
        .metadata()
        .map_err(|source| io_err(path, source))?
        .len();
    if len == 0 {
        return Err(SourceError::NotSpreadsheet {
            path: path.to_path_buf(),
        });
    }
    if len > MAX_SPREADSHEET_FILE_BYTES {
        return Err(SourceError::TooLarge {
            path: path.to_path_buf(),
            detail: format!("file is {len} bytes (limit {MAX_SPREADSHEET_FILE_BYTES})"),
        });
    }
    let mut magic = [0_u8; 4];
    match file.read_exact(&mut magic) {
        Ok(()) => {}
        Err(err) if err.kind() == ErrorKind::UnexpectedEof => {
            return Err(SourceError::NotSpreadsheet {
                path: path.to_path_buf(),
            });
        }
        Err(source) => return Err(io_err(path, source)),
    }
    if &magic != ZIP_LOCAL_MAGIC && &magic != ZIP_EMPTY_MAGIC {
        return Err(SourceError::NotSpreadsheet {
            path: path.to_path_buf(),
        });
    }
    file.seek(SeekFrom::Start(0))
        .map_err(|source| io_err(path, source))?;
    Ok((file, len))
}

/// Validates ZIP metadata and consistency without redundant decompression, preparing single-pass
/// XLSX streaming or single-pass ODS staging.
pub(super) fn validate_and_prepare(
    file: File,
    file_len: u64,
    path: &Path,
) -> Result<ValidatedArchive, SourceError> {
    let op_budget = file_len
        .saturating_mul(2)
        .saturating_add(BUDGET_OVERHEAD_BYTES);
    let budget = ReadBudget::new(op_budget);
    let capped = CappedArchiveReader::new(BufReader::new(file), file_len, budget.clone());

    let mut archive = ZipArchive::new(capped).map_err(|_| SourceError::NotSpreadsheet {
        path: path.to_path_buf(),
    })?;
    if archive.len() > MAX_ZIP_ENTRIES {
        return Err(SourceError::TooLarge {
            path: path.to_path_buf(),
            detail: format!(
                "archive has {} entries (limit {MAX_ZIP_ENTRIES})",
                archive.len()
            ),
        });
    }

    validate_consistency(&mut archive, path)?;
    let summary = inspect_zip_metadata(&archive, path)?;

    if let Some(mime_index) = summary.mimetype_index
        && let Some(mime_bytes) = read_ods_mimetype(&mut archive, mime_index, path)?
    {
        budget.reset(op_budget);
        let cursor = build_validated_ods_archive(
            &mut archive,
            &mime_bytes,
            summary.content_xml_bytes,
            path,
        )?;
        return Ok(ValidatedArchive::Ods(cursor));
    }

    if summary.has_xlsx {
        let mut reader = archive.into_inner();
        reader
            .seek(SeekFrom::Start(0))
            .map_err(|source| io_err(path, source))?;
        budget.reset(op_budget);
        return Ok(ValidatedArchive::Xlsx {
            reader,
            budget,
            op_budget,
        });
    }

    Err(SourceError::NotSpreadsheet {
        path: path.to_path_buf(),
    })
}

fn validate_consistency<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    path: &Path,
) -> Result<(), SourceError> {
    archive.validate_header_consistency().map_err(|err| {
        let detail = err.to_string();
        if is_size_limit_message(&detail) {
            SourceError::TooLarge {
                path: path.to_path_buf(),
                detail,
            }
        } else {
            SourceError::Spreadsheet {
                message: format!("invalid ZIP archive: {detail}"),
            }
        }
    })
}

/// Validates every central-directory entry with zero decompression; actual runtime output is
/// independently capped per entry by `zip`'s `Crc32Reader` size limit (`== declared size`).
fn inspect_zip_metadata<R: Read + Seek>(
    archive: &ZipArchive<R>,
    path: &Path,
) -> Result<ZipMetadataSummary, SourceError> {
    let mut total_uncompressed = 0_u64;
    let mut has_xlsx = false;
    let mut mimetype_index = None;
    let mut content_xml_bytes = 0_u64;

    for index in 0..archive.len() {
        let entry = archive
            .by_index_data(index)
            .map_err(|err| SourceError::Spreadsheet {
                message: format!("invalid ZIP entry: {err}"),
            })?;
        let name = entry
            .name()
            .map_err(|err| SourceError::Spreadsheet {
                message: format!("invalid ZIP entry name: {err}"),
            })?
            .into_owned();
        let uncompressed = entry.size();
        let compressed = entry.compressed_size();

        check_entry_bounds(&name, compressed, uncompressed, path)?;
        total_uncompressed = total_uncompressed.saturating_add(uncompressed);
        if total_uncompressed > MAX_ZIP_UNCOMPRESSED_BYTES {
            return Err(SourceError::TooLarge {
                path: path.to_path_buf(),
                detail: format!("uncompressed archive exceeds {MAX_ZIP_UNCOMPRESSED_BYTES} bytes"),
            });
        }
        if name.eq_ignore_ascii_case("xl/workbook.xml") {
            has_xlsx = true;
        } else if name == "mimetype" {
            mimetype_index = Some(index);
        } else if name == "content.xml" {
            content_xml_bytes = uncompressed;
        }
    }

    Ok(ZipMetadataSummary {
        has_xlsx,
        mimetype_index,
        content_xml_bytes,
    })
}

fn check_entry_bounds(
    name: &str,
    compressed: u64,
    uncompressed: u64,
    path: &Path,
) -> Result<(), SourceError> {
    if uncompressed > MAX_ZIP_ENTRY_BYTES {
        return Err(SourceError::TooLarge {
            path: path.to_path_buf(),
            detail: format!("entry '{name}' exceeds {MAX_ZIP_ENTRY_BYTES} uncompressed bytes"),
        });
    }
    if uncompressed > 0 && compressed == 0 {
        return Err(SourceError::TooLarge {
            path: path.to_path_buf(),
            detail: format!("entry '{name}' has zero compressed size for {uncompressed} bytes"),
        });
    }
    if uncompressed >= RATIO_CHECK_MIN_BYTES
        && uncompressed > compressed.saturating_mul(MAX_ZIP_COMPRESSION_RATIO)
    {
        return Err(SourceError::TooLarge {
            path: path.to_path_buf(),
            detail: format!(
                "entry '{name}' compression ratio exceeds {MAX_ZIP_COMPRESSION_RATIO}:1"
            ),
        });
    }
    Ok(())
}

fn read_ods_mimetype<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    index: usize,
    path: &Path,
) -> Result<Option<Vec<u8>>, SourceError> {
    let read_opts = ZipReadOptions::new().enforce_header_consistency(true);
    let entry = archive
        .by_index_with_options(index, read_opts)
        .map_err(|err| {
            let detail = err.to_string();
            if is_size_limit_message(&detail) {
                SourceError::TooLarge {
                    path: path.to_path_buf(),
                    detail,
                }
            } else {
                SourceError::Spreadsheet {
                    message: format!("failed to open mimetype: {detail}"),
                }
            }
        })?;
    let mut buf = Vec::new();
    let read = entry
        .take(MAX_ZIP_ENTRY_BYTES.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|err| {
            let detail = err.to_string();
            if is_size_limit_message(&detail) {
                SourceError::TooLarge {
                    path: path.to_path_buf(),
                    detail,
                }
            } else {
                SourceError::Spreadsheet {
                    message: format!("failed to decompress mimetype: {detail}"),
                }
            }
        })? as u64;
    if read > MAX_ZIP_ENTRY_BYTES {
        return Err(SourceError::TooLarge {
            path: path.to_path_buf(),
            detail: format!("entry 'mimetype' exceeds {MAX_ZIP_ENTRY_BYTES} uncompressed bytes"),
        });
    }
    Ok(buf.starts_with(ODS_MIMETYPE).then_some(buf))
}
