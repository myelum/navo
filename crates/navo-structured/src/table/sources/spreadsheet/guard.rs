//! Archive safety guards for XLSX and ODS spreadsheets (size caps, zip-bomb scan, ODS repeat cap).

use std::fs::File;
use std::io::{self, BufReader, ErrorKind, Read, Seek, SeekFrom};
use std::path::Path;

use quick_xml::Reader as XmlReader;
use quick_xml::events::{BytesStart, Event};
use zip::ZipArchive;

use super::SpreadsheetFormat;
use crate::table::MAX_COLUMNS;
use crate::table::sources::SourceError;

/// Maximum compressed spreadsheet file size opened on disk (64 MiB).
pub const MAX_SPREADSHEET_FILE_BYTES: u64 = 64 * 1024 * 1024;

/// Maximum number of ZIP entries allowed inside an XLSX or ODS archive.
pub const MAX_ZIP_ENTRIES: usize = 4_096;

/// Maximum actual uncompressed size allowed for any single ZIP entry (64 MiB).
pub const MAX_ZIP_ENTRY_BYTES: u64 = 64 * 1024 * 1024;

/// Maximum total actual uncompressed bytes across all ZIP entries (128 MiB).
pub const MAX_ZIP_UNCOMPRESSED_BYTES: u64 = 128 * 1024 * 1024;

/// Maximum number of data rows read from a single worksheet.
pub const MAX_SPREADSHEET_ROWS: usize = 250_000;

/// Maximum expanded non-empty cells permitted when pre-scanning ODS `content.xml`.
pub const MAX_ODS_EXPANDED_CELLS: usize = 2_000_000;

const ZIP_LOCAL_MAGIC: &[u8; 4] = b"PK\x03\x04";
const ZIP_EMPTY_MAGIC: &[u8; 4] = b"PK\x05\x06";
const ODS_MIMETYPE: &[u8] = b"application/vnd.oasis.opendocument.spreadsheet";

pub(super) fn io_err(path: &Path, source: io::Error) -> SourceError {
    SourceError::Io {
        path: path.to_path_buf(),
        source,
    }
}

/// Opens `path`, verifies compressed file size <= [`MAX_SPREADSHEET_FILE_BYTES`], and checks ZIP magic.
pub(super) fn open_and_check_header(path: &Path) -> Result<File, SourceError> {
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
    Ok(file)
}

/// Streams every ZIP entry to enforce real uncompressed caps, detects XLSX vs ODS, and checks ODS repeats.
pub(super) fn validate_zip_archive(
    file: &mut File,
    path: &Path,
) -> Result<SpreadsheetFormat, SourceError> {
    let mut archive =
        ZipArchive::new(BufReader::new(file)).map_err(|_| SourceError::NotSpreadsheet {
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

    let (has_xlsx, is_ods) = scan_zip_entries(&mut archive, path)?;
    if is_ods {
        check_ods_repeat_budget(&mut archive, path)?;
        Ok(SpreadsheetFormat::Ods)
    } else if has_xlsx {
        Ok(SpreadsheetFormat::Xlsx)
    } else {
        Err(SourceError::NotSpreadsheet {
            path: path.to_path_buf(),
        })
    }
}

/// Decompresses every entry into a counting sink to prevent zip bombs regardless of header metadata.
fn scan_zip_entries<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    path: &Path,
) -> Result<(bool, bool), SourceError> {
    let mut total_uncompressed = 0_u64;
    let mut has_xlsx = false;
    let mut is_ods = false;

    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|err| SourceError::Spreadsheet {
                message: format!("invalid ZIP entry: {err}"),
            })?;
        let name = entry
            .name()
            .map_err(|err| SourceError::Spreadsheet {
                message: format!("invalid ZIP entry name: {err}"),
            })?
            .into_owned();
        if name.eq_ignore_ascii_case("xl/workbook.xml") {
            has_xlsx = true;
        }
        let remaining = MAX_ZIP_UNCOMPRESSED_BYTES.saturating_sub(total_uncompressed);
        let entry_cap = MAX_ZIP_ENTRY_BYTES.min(remaining);
        let (entry_bytes, mime_is_ods) = measure_entry(&mut entry, &name, entry_cap)?;
        if mime_is_ods {
            is_ods = true;
        }
        if entry_bytes > MAX_ZIP_ENTRY_BYTES {
            return Err(SourceError::TooLarge {
                path: path.to_path_buf(),
                detail: format!("entry '{name}' exceeds {MAX_ZIP_ENTRY_BYTES} uncompressed bytes"),
            });
        }
        total_uncompressed = total_uncompressed.saturating_add(entry_bytes);
        if total_uncompressed > MAX_ZIP_UNCOMPRESSED_BYTES {
            return Err(SourceError::TooLarge {
                path: path.to_path_buf(),
                detail: format!("uncompressed archive exceeds {MAX_ZIP_UNCOMPRESSED_BYTES} bytes"),
            });
        }
    }
    Ok((has_xlsx, is_ods))
}

fn measure_entry<R: Read>(
    entry: &mut R,
    name: &str,
    entry_cap: u64,
) -> Result<(u64, bool), SourceError> {
    let limit = entry_cap.saturating_add(1);
    if name == "mimetype" {
        let mut buf = Vec::new();
        let read =
            entry
                .take(limit)
                .read_to_end(&mut buf)
                .map_err(|err| SourceError::Spreadsheet {
                    message: format!("failed to decompress mimetype: {err}"),
                })? as u64;
        return Ok((read, buf.starts_with(ODS_MIMETYPE)));
    }
    let read = io::copy(&mut entry.take(limit), &mut io::sink()).map_err(|err| {
        SourceError::Spreadsheet {
            message: format!("failed to decompress {name}: {err}"),
        }
    })?;
    Ok((read, false))
}

#[derive(Default)]
struct OdsScanState {
    in_row: bool,
    in_cell: bool,
    row_repeats: usize,
    cell_repeats: usize,
    cell_has_value: bool,
    row_non_empty: bool,
    row_cols: usize,
    row_non_empty_end: usize,
    seen_non_empty_in_table: bool,
    table_max_cols: usize,
    pending_empty_rows: usize,
    total_expanded_cells: usize,
}

impl OdsScanState {
    fn reset_table(&mut self) {
        self.seen_non_empty_in_table = false;
        self.table_max_cols = 0;
        self.pending_empty_rows = 0;
    }

    fn start_row(&mut self, event: &BytesStart<'_>) {
        self.in_row = true;
        self.row_repeats = xml_usize_attr(event, "table:number-rows-repeated").unwrap_or(1);
        self.row_non_empty = false;
        self.row_cols = 0;
        self.row_non_empty_end = 0;
    }

    fn start_cell(&mut self, event: &BytesStart<'_>) {
        self.in_cell = true;
        self.cell_repeats = xml_usize_attr(event, "table:number-columns-repeated").unwrap_or(1);
        self.cell_has_value = has_xml_attr(event, "office:value-type");
    }

    fn end_cell(&mut self) {
        if !self.in_cell {
            return;
        }
        self.in_cell = false;
        let step = self.cell_repeats.min(MAX_COLUMNS);
        self.row_cols = self.row_cols.saturating_add(step).min(MAX_COLUMNS);
        if self.cell_has_value {
            self.row_non_empty = true;
            self.row_non_empty_end = self.row_cols;
        }
    }

    fn end_row(&mut self, path: &Path) -> Result<(), SourceError> {
        if !self.in_row {
            return Ok(());
        }
        self.in_row = false;
        if !self.row_non_empty {
            if self.seen_non_empty_in_table {
                self.pending_empty_rows = self.pending_empty_rows.saturating_add(self.row_repeats);
            }
            return Ok(());
        }
        if self.row_repeats > MAX_SPREADSHEET_ROWS {
            return Err(SourceError::TooLarge {
                path: path.to_path_buf(),
                detail: format!(
                    "ODS row repeat {} exceeds {MAX_SPREADSHEET_ROWS} rows",
                    self.row_repeats
                ),
            });
        }
        self.seen_non_empty_in_table = true;
        self.table_max_cols = self.table_max_cols.max(self.row_non_empty_end);
        let gap_cells = self.pending_empty_rows.saturating_mul(self.table_max_cols);
        let row_cells = self.row_repeats.saturating_mul(self.table_max_cols);
        self.pending_empty_rows = 0;
        self.total_expanded_cells = self
            .total_expanded_cells
            .saturating_add(gap_cells)
            .saturating_add(row_cells);
        if self.total_expanded_cells > MAX_ODS_EXPANDED_CELLS {
            return Err(SourceError::TooLarge {
                path: path.to_path_buf(),
                detail: format!("ODS expanded cells exceed {MAX_ODS_EXPANDED_CELLS}"),
            });
        }
        Ok(())
    }
}

/// Pre-scans ODS `content.xml` to reject malicious row/column repeat bombs before `calamine::Ods::new`.
fn check_ods_repeat_budget<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    path: &Path,
) -> Result<(), SourceError> {
    let entry = archive
        .by_name("content.xml")
        .map_err(|err| SourceError::Spreadsheet {
            message: format!("ODS missing content.xml: {err}"),
        })?;
    let mut reader = XmlReader::from_reader(BufReader::new(entry));
    let mut buf = Vec::with_capacity(1024);
    let mut state = OdsScanState::default();

    loop {
        buf.clear();
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(event)) => handle_ods_start(&mut state, &event),
            Ok(Event::Empty(event)) => handle_ods_empty(&mut state, &event, path)?,
            Ok(Event::End(event)) => handle_ods_end(&mut state, event.name().as_ref(), path)?,
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(err) => {
                return Err(SourceError::Spreadsheet {
                    message: format!("malformed ODS content.xml: {err}"),
                });
            }
        }
    }
    Ok(())
}

fn handle_ods_start(state: &mut OdsScanState, event: &BytesStart<'_>) {
    match event.name().as_ref() {
        "table:table" => state.reset_table(),
        "table:table-row" => state.start_row(event),
        "table:table-cell" | "table:covered-table-cell" => state.start_cell(event),
        "text:p" if state.in_cell => state.cell_has_value = true,
        _ => {}
    }
}

fn handle_ods_empty(
    state: &mut OdsScanState,
    event: &BytesStart<'_>,
    path: &Path,
) -> Result<(), SourceError> {
    match event.name().as_ref() {
        "table:table-row" => {
            state.start_row(event);
            state.end_row(path)?;
        }
        "table:table-cell" | "table:covered-table-cell" => {
            state.start_cell(event);
            state.end_cell();
        }
        _ => {}
    }
    Ok(())
}

fn handle_ods_end(state: &mut OdsScanState, name: &str, path: &Path) -> Result<(), SourceError> {
    match name {
        "table:table" => state.reset_table(),
        "table:table-row" => state.end_row(path)?,
        "table:table-cell" | "table:covered-table-cell" => state.end_cell(),
        _ => {}
    }
    Ok(())
}

fn xml_usize_attr(event: &BytesStart<'_>, target: &str) -> Option<usize> {
    for attr in event.attributes().flatten() {
        if attr.key.as_ref() == target {
            return attr.value.as_ref().trim().parse::<usize>().ok();
        }
    }
    None
}

fn has_xml_attr(event: &BytesStart<'_>, target: &str) -> bool {
    event
        .attributes()
        .flatten()
        .any(|attr| attr.key.as_ref() == target)
}
