//! Single-pass ODS repeat-bomb guard and stored in-memory archive builder.

use std::io::{self, BufReader, Cursor, ErrorKind, Read, Seek, Write};
use std::path::Path;

use quick_xml::Reader as XmlReader;
use quick_xml::events::{BytesStart, Event};
use zip::read::ZipReadOptions;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use super::guard::{
    MAX_ODS_EXPANDED_CELLS, MAX_SPREADSHEET_ROWS, MAX_ZIP_ENTRY_BYTES, is_size_limit_message,
};
use crate::table::sources::SourceError;

/// Maximum `meta.xml` size forwarded to `calamine` (matches `calamine`'s 1 MiB cap).
const MAX_ODS_META_XML_BYTES: u64 = 1024 * 1024;
/// Matches `calamine::Ods`'s internal column limit so wide repeated cells cannot undercount.
const MAX_ODS_COLUMNS: usize = 16_384;
/// Caps total expanded cell text/formula bytes `calamine::Ods` may clone across repeated rows/cols.
const MAX_ODS_EXPANDED_PAYLOAD_BYTES: usize = 64 * 1024 * 1024;

/// Copies bytes from `reader` into `writer` while enforcing a hard decompressed byte cap.
struct CappedTeeReader<'a, R, W> {
    reader: R,
    writer: &'a mut W,
    remaining: u64,
    exceeded: bool,
}

impl<'a, R: Read, W: Write> CappedTeeReader<'a, R, W> {
    fn new(reader: R, writer: &'a mut W, cap: u64) -> Self {
        Self {
            reader,
            writer,
            remaining: cap,
            exceeded: false,
        }
    }
}

impl<R: Read, W: Write> Read for CappedTeeReader<'_, R, W> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let count = self.reader.read(buf)?;
        if count == 0 {
            return Ok(0);
        }
        let count_u64 = count as u64;
        if count_u64 > self.remaining {
            self.exceeded = true;
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                "ODS entry exceeds uncompressed byte cap",
            ));
        }
        self.remaining -= count_u64;
        self.writer.write_all(&buf[..count])?;
        Ok(count)
    }
}

/// Validates ODS `content.xml` repeat budgets in a single decompression pass while packing an
/// uncompressed (`Stored`) in-memory ZIP so `calamine::Ods::new` performs zero second inflate.
pub(super) fn build_validated_ods_archive<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    mimetype: &[u8],
    content_declared_bytes: u64,
    path: &Path,
) -> Result<Cursor<Vec<u8>>, SourceError> {
    let prealloc = usize::try_from(content_declared_bytes.min(MAX_ZIP_ENTRY_BYTES))
        .unwrap_or(0)
        .saturating_add(8_192);
    let mut writer = ZipWriter::new(Cursor::new(Vec::with_capacity(prealloc)));
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);

    write_stored_bytes(&mut writer, "mimetype", mimetype, stored)?;
    copy_optional_entry(
        archive,
        &mut writer,
        "META-INF/manifest.xml",
        MAX_ZIP_ENTRY_BYTES,
        stored,
        path,
    )?;
    copy_optional_entry(
        archive,
        &mut writer,
        "meta.xml",
        MAX_ODS_META_XML_BYTES,
        stored,
        path,
    )?;
    stream_and_validate_content(archive, &mut writer, stored, path)?;

    let mut cursor = writer.finish().map_err(|err| SourceError::Spreadsheet {
        message: format!("failed to finalize ODS buffer: {err}"),
    })?;
    cursor.set_position(0);
    Ok(cursor)
}

fn write_stored_bytes(
    writer: &mut ZipWriter<Cursor<Vec<u8>>>,
    name: &str,
    bytes: &[u8],
    options: SimpleFileOptions,
) -> Result<(), SourceError> {
    writer
        .start_file(name, options)
        .map_err(|err| SourceError::Spreadsheet {
            message: format!("failed to stage ODS {name}: {err}"),
        })?;
    writer
        .write_all(bytes)
        .map_err(|err| SourceError::Spreadsheet {
            message: format!("failed to write ODS {name}: {err}"),
        })
}

fn copy_optional_entry<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    writer: &mut ZipWriter<Cursor<Vec<u8>>>,
    name: &str,
    cap: u64,
    options: SimpleFileOptions,
    path: &Path,
) -> Result<(), SourceError> {
    let read_opts = ZipReadOptions::new().enforce_header_consistency(true);
    let entry = match archive.by_name_with_options(name, read_opts) {
        Ok(entry) => entry,
        Err(zip::result::ZipError::FileNotFound) => return Ok(()),
        Err(err) => return Err(classify_ods_zip_err(err, name, path)),
    };
    writer
        .start_file(name, options)
        .map_err(|err| SourceError::Spreadsheet {
            message: format!("failed to stage ODS {name}: {err}"),
        })?;
    let mut limited = entry.take(cap.saturating_add(1));
    let copied =
        io::copy(&mut limited, writer).map_err(|err| classify_ods_io_err(&err, name, path))?;
    if copied > cap {
        return Err(SourceError::TooLarge {
            path: path.to_path_buf(),
            detail: format!("ODS entry '{name}' exceeds {cap} uncompressed bytes"),
        });
    }
    Ok(())
}

fn stream_and_validate_content<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    writer: &mut ZipWriter<Cursor<Vec<u8>>>,
    options: SimpleFileOptions,
    path: &Path,
) -> Result<(), SourceError> {
    let read_opts = ZipReadOptions::new().enforce_header_consistency(true);
    let entry = archive
        .by_name_with_options("content.xml", read_opts)
        .map_err(|err| classify_ods_zip_err(err, "content.xml", path))?;
    writer
        .start_file("content.xml", options)
        .map_err(|err| SourceError::Spreadsheet {
            message: format!("failed to stage ODS content.xml: {err}"),
        })?;

    let mut tee = CappedTeeReader::new(entry, writer, MAX_ZIP_ENTRY_BYTES);
    let scan_result = scan_ods_xml(BufReader::with_capacity(64 * 1024, &mut tee), path);
    if let Err(err) = scan_result {
        return Err(map_tee_failure(err, tee.exceeded, path));
    }
    if let Err(err) = io::copy(&mut tee, &mut io::sink()) {
        return Err(classify_ods_io_err(&err, "content.xml", path));
    }
    Ok(())
}

fn map_tee_failure(err: SourceError, exceeded: bool, path: &Path) -> SourceError {
    if exceeded {
        return SourceError::TooLarge {
            path: path.to_path_buf(),
            detail: format!("ODS content.xml exceeds {MAX_ZIP_ENTRY_BYTES} uncompressed bytes"),
        };
    }
    err
}

fn classify_ods_zip_err(err: zip::result::ZipError, name: &str, path: &Path) -> SourceError {
    let detail = err.to_string();
    if is_size_limit_message(&detail) {
        return SourceError::TooLarge {
            path: path.to_path_buf(),
            detail,
        };
    }
    SourceError::Spreadsheet {
        message: format!("ODS missing or unreadable {name}: {detail}"),
    }
}

fn classify_ods_io_err(err: &io::Error, name: &str, path: &Path) -> SourceError {
    let detail = err.to_string();
    if is_size_limit_message(&detail) {
        return SourceError::TooLarge {
            path: path.to_path_buf(),
            detail,
        };
    }
    SourceError::Spreadsheet {
        message: format!("failed to read ODS {name}: {detail}"),
    }
}

fn scan_ods_xml<R: io::BufRead>(reader: R, path: &Path) -> Result<(), SourceError> {
    let mut xml = XmlReader::from_reader(reader);
    let mut buf = Vec::with_capacity(1024);
    let mut state = OdsScanState::default();

    loop {
        buf.clear();
        match xml.read_event_into(&mut buf) {
            Ok(Event::Start(event)) => handle_ods_start(&mut state, &event, path)?,
            Ok(Event::Empty(event)) => handle_ods_empty(&mut state, &event, path)?,
            Ok(Event::End(event)) => handle_ods_end(&mut state, event.name().as_ref(), path)?,
            Ok(Event::Text(content)) => state.push_cell_text(&content, path)?,
            Ok(Event::CData(content)) => state.push_cell_text(&content, path)?,
            Ok(Event::GeneralRef(_)) => state.push_cell_entity(path)?,
            Ok(Event::Eof) => return Ok(()),
            Ok(_) => {}
            Err(err) => {
                let detail = err.to_string();
                if is_size_limit_message(&detail) {
                    return Err(SourceError::TooLarge {
                        path: path.to_path_buf(),
                        detail,
                    });
                }
                return Err(SourceError::Spreadsheet {
                    message: format!("malformed ODS content.xml: {detail}"),
                });
            }
        }
    }
}

#[derive(Default)]
struct OdsScanState {
    in_row: bool,
    in_cell: bool,
    row_repeats: usize,
    cell_repeats: usize,
    cell_has_value: bool,
    cell_payload_bytes: usize,
    row_non_empty: bool,
    row_cols: usize,
    row_non_empty_end: usize,
    row_payload_bytes: usize,
    seen_non_empty_in_table: bool,
    table_max_cols: usize,
    table_span_rows: usize,
    table_raw_cells: usize,
    table_charged_cells: usize,
    pending_empty_rows: usize,
    total_expanded_cells: usize,
    total_expanded_payload_bytes: usize,
}

impl OdsScanState {
    fn reset_table(&mut self) {
        self.seen_non_empty_in_table = false;
        self.table_max_cols = 0;
        self.table_span_rows = 0;
        self.table_raw_cells = 0;
        self.table_charged_cells = 0;
        self.pending_empty_rows = 0;
    }

    fn start_row(&mut self, event: &BytesStart<'_>) -> Result<(), SourceError> {
        self.in_row = true;
        self.row_repeats = xml_usize_attr(event, "table:number-rows-repeated")?.unwrap_or(1);
        self.row_non_empty = false;
        self.row_cols = 0;
        self.row_non_empty_end = 0;
        self.row_payload_bytes = 0;
        Ok(())
    }

    fn start_cell(&mut self, event: &BytesStart<'_>, path: &Path) -> Result<(), SourceError> {
        self.in_cell = true;
        self.cell_repeats = xml_usize_attr(event, "table:number-columns-repeated")?.unwrap_or(1);
        let (has_value, payload_bytes) = ods_cell_attr_info(event)?;
        self.cell_has_value = has_value;
        self.cell_payload_bytes = 0;
        self.add_cell_payload(payload_bytes, path)
    }

    fn add_cell_payload(&mut self, bytes: usize, path: &Path) -> Result<(), SourceError> {
        self.cell_payload_bytes = self.cell_payload_bytes.saturating_add(bytes);
        if self.cell_payload_bytes > MAX_ODS_EXPANDED_PAYLOAD_BYTES {
            return Err(payload_too_large(path));
        }
        Ok(())
    }

    fn push_cell_text(&mut self, content: &str, path: &Path) -> Result<(), SourceError> {
        if !self.in_cell {
            return Ok(());
        }
        if !content.trim().is_empty() {
            self.cell_has_value = true;
        }
        self.add_cell_payload(content.len(), path)
    }

    fn push_cell_entity(&mut self, path: &Path) -> Result<(), SourceError> {
        if !self.in_cell {
            return Ok(());
        }
        self.cell_has_value = true;
        self.add_cell_payload(4, path)
    }

    fn push_cell_inline(&mut self, event: &BytesStart<'_>, path: &Path) -> Result<(), SourceError> {
        if !self.in_cell {
            return Ok(());
        }
        match event.name().as_ref() {
            "text:p" | "text:tab" | "text:line-break" => {
                self.cell_has_value = true;
                self.add_cell_payload(1, path)?;
            }
            "text:s" => {
                self.cell_has_value = true;
                let count = xml_usize_attr(event, "text:c")?.unwrap_or(1);
                self.add_cell_payload(count, path)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn end_cell(&mut self) {
        if !self.in_cell {
            return;
        }
        self.in_cell = false;
        let step = self.cell_repeats.min(MAX_ODS_COLUMNS);
        self.row_cols = self.row_cols.saturating_add(step).min(MAX_ODS_COLUMNS);
        if self.cell_has_value {
            self.row_non_empty = true;
            self.row_non_empty_end = self.row_cols;
            let weight = self.cell_payload_bytes.max(16);
            self.row_payload_bytes = self
                .row_payload_bytes
                .saturating_add(step.saturating_mul(weight));
        }
        self.cell_payload_bytes = 0;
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
        self.table_span_rows = self
            .table_span_rows
            .saturating_add(self.pending_empty_rows)
            .saturating_add(self.row_repeats);
        self.pending_empty_rows = 0;
        self.table_raw_cells = self.table_raw_cells.saturating_add(self.row_non_empty_end);
        let table_cells = self
            .table_span_rows
            .saturating_mul(self.table_max_cols)
            .max(self.table_raw_cells);
        let delta_cells = table_cells.saturating_sub(self.table_charged_cells);
        self.table_charged_cells = table_cells;
        self.total_expanded_cells = self.total_expanded_cells.saturating_add(delta_cells);
        let row_payload = self
            .row_repeats
            .max(1)
            .saturating_mul(self.row_payload_bytes);
        self.total_expanded_payload_bytes = self
            .total_expanded_payload_bytes
            .saturating_add(row_payload);
        if self.total_expanded_cells > MAX_ODS_EXPANDED_CELLS {
            return Err(SourceError::TooLarge {
                path: path.to_path_buf(),
                detail: format!("ODS expanded cells exceed {MAX_ODS_EXPANDED_CELLS}"),
            });
        }
        if self.total_expanded_payload_bytes > MAX_ODS_EXPANDED_PAYLOAD_BYTES {
            return Err(payload_too_large(path));
        }
        Ok(())
    }
}

fn payload_too_large(path: &Path) -> SourceError {
    SourceError::TooLarge {
        path: path.to_path_buf(),
        detail: format!("ODS expanded cell payload exceeds {MAX_ODS_EXPANDED_PAYLOAD_BYTES} bytes"),
    }
}

fn handle_ods_start(
    state: &mut OdsScanState,
    event: &BytesStart<'_>,
    path: &Path,
) -> Result<(), SourceError> {
    match event.name().as_ref() {
        "table:table" => state.reset_table(),
        "table:table-row" => state.start_row(event)?,
        "table:table-cell" | "table:covered-table-cell" => state.start_cell(event, path)?,
        _ => state.push_cell_inline(event, path)?,
    }
    Ok(())
}

fn handle_ods_empty(
    state: &mut OdsScanState,
    event: &BytesStart<'_>,
    path: &Path,
) -> Result<(), SourceError> {
    match event.name().as_ref() {
        "table:table-row" => {
            state.start_row(event)?;
            state.end_row(path)?;
        }
        "table:table-cell" | "table:covered-table-cell" => {
            state.start_cell(event, path)?;
            state.end_cell();
        }
        _ => state.push_cell_inline(event, path)?,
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

fn xml_usize_attr(event: &BytesStart<'_>, target: &str) -> Result<Option<usize>, SourceError> {
    let mut found = None;
    for attr in event.attributes() {
        let attr = attr.map_err(|err| SourceError::Spreadsheet {
            message: format!("malformed ODS attribute: {err}"),
        })?;
        if attr.key.as_ref() == target {
            let decoded = quick_xml::escape::unescape(attr.value.as_ref()).map_err(|err| {
                SourceError::Spreadsheet {
                    message: format!("malformed ODS attribute entity: {err}"),
                }
            })?;
            let parsed = match decoded.trim().parse::<usize>() {
                Ok(value) => value,
                Err(err) if *err.kind() == std::num::IntErrorKind::PosOverflow => usize::MAX,
                Err(err) => {
                    return Err(SourceError::Spreadsheet {
                        message: format!("invalid ODS numeric attribute {target}: {err}"),
                    });
                }
            };
            found = Some(parsed);
        }
    }
    Ok(found)
}

fn ods_cell_attr_info(event: &BytesStart<'_>) -> Result<(bool, usize), SourceError> {
    let mut has_value = false;
    let mut payload_bytes = 0usize;
    for attr in event.attributes() {
        let attr = attr.map_err(|err| SourceError::Spreadsheet {
            message: format!("malformed ODS attribute: {err}"),
        })?;
        match attr.key.as_ref() {
            "office:value-type"
            | "calcext:value-type"
            | "office:value"
            | "office:boolean-value" => {
                has_value = true;
            }
            "office:string-value" | "office:date-value" | "office:time-value" | "table:formula" => {
                has_value = true;
                payload_bytes = payload_bytes.saturating_add(attr.value.len());
            }
            _ => {}
        }
    }
    Ok((has_value, payload_bytes))
}
