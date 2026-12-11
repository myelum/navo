//! Read-only XLSX and ODS spreadsheet table source via `calamine` with strict ZIP/memory bounds.

mod guard;
#[cfg(test)]
mod guard_tests;
mod ods_guard;

use std::fs::File;
use std::io::{BufReader, Cursor};
use std::path::{Path, PathBuf};

use calamine::{Data, DataRef, ExcelDateTime, Ods, Reader, Xlsx, XlsxError};

pub use guard::{
    MAX_ODS_EXPANDED_CELLS, MAX_SPREADSHEET_FILE_BYTES, MAX_SPREADSHEET_ROWS,
    MAX_ZIP_COMPRESSION_RATIO, MAX_ZIP_ENTRIES, MAX_ZIP_ENTRY_BYTES, MAX_ZIP_UNCOMPRESSED_BYTES,
};

use super::{SheetInfo, SheetKind, SourceError, TablePage};
use crate::table::{MAX_COLUMNS, ROWS_BYTES, header_of};
use guard::{
    CappedArchiveReader, ReadBudget, ValidatedArchive, classify_xlsx_error, open_and_check_header,
    validate_and_prepare,
};

/// Maximum UTF-8 byte length kept verbatim for a single cell string.
const MAX_TEXT_CELL_BYTES: usize = 64 * 1024;

/// Supported spreadsheet container formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpreadsheetFormat {
    Xlsx,
    Ods,
}

enum Workbook {
    Xlsx(Box<Xlsx<CappedArchiveReader<BufReader<File>>>>),
    Ods(Ods<Cursor<Vec<u8>>>),
}

/// Read-only XLSX/ODS workbook exposing worksheets as selectable sheets with bounded paging.
pub struct SpreadsheetTableSource {
    path: PathBuf,
    format: SpreadsheetFormat,
    workbook: Workbook,
    sheets: Vec<SheetInfo>,
    read_budget: Option<(ReadBudget, u64)>,
}

impl SpreadsheetTableSource {
    /// Opens an existing XLSX or ODS file strictly read-only after enforcing size and ZIP bounds.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, SourceError> {
        let path = path.as_ref();
        let (file, file_len) = open_and_check_header(path)?;
        let validated = validate_and_prepare(file, file_len, path)?;

        let (format, workbook, names, read_budget) = match validated {
            ValidatedArchive::Xlsx {
                reader,
                budget,
                op_budget,
            } => {
                let wb = Xlsx::new(reader).map_err(|err| classify_xlsx_error(err, path))?;
                let names = wb.sheet_names();
                (
                    SpreadsheetFormat::Xlsx,
                    Workbook::Xlsx(Box::new(wb)),
                    names,
                    Some((budget, op_budget)),
                )
            }
            ValidatedArchive::Ods(cursor) => {
                let wb = Ods::new(cursor).map_err(|err| SourceError::Spreadsheet {
                    message: err.to_string(),
                })?;
                let names = wb.sheet_names();
                (SpreadsheetFormat::Ods, Workbook::Ods(wb), names, None)
            }
        };

        let sheets = names
            .into_iter()
            .map(|name| SheetInfo {
                name,
                kind: SheetKind::Worksheet,
            })
            .collect();

        Ok(Self {
            path: path.to_path_buf(),
            format,
            workbook,
            sheets,
            read_budget,
        })
    }

    /// Returns the detected spreadsheet format (`Xlsx` or `Ods`).
    #[must_use]
    pub fn format(&self) -> SpreadsheetFormat {
        self.format
    }

    /// Returns the list of worksheets in workbook order.
    #[must_use]
    pub fn sheets(&self) -> &[SheetInfo] {
        &self.sheets
    }

    /// Returns the column headers of `sheet` (first non-empty row, padded with `A`, `B`, …).
    pub fn sheet_columns(&mut self, sheet: &str) -> Result<Vec<String>, SourceError> {
        Ok(self.read_page(sheet, 0, 0)?.columns)
    }

    /// Returns the total bounded data row count of `sheet` (excluding the header row).
    pub fn sheet_row_count(&mut self, sheet: &str) -> Result<u64, SourceError> {
        Ok(self.read_page(sheet, 0, 0)?.total_rows)
    }

    /// Reads one bounded page of rows from `sheet` starting at `offset` with at most `limit` rows.
    pub fn read_page(
        &mut self,
        sheet: &str,
        offset: u64,
        limit: usize,
    ) -> Result<TablePage, SourceError> {
        self.ensure_sheet(sheet)?;
        if let Some((budget, op_budget)) = &self.read_budget {
            budget.reset(*op_budget);
        }
        match &mut self.workbook {
            Workbook::Xlsx(wb) => read_xlsx_page(wb, &self.path, sheet, offset, limit),
            Workbook::Ods(wb) => read_ods_page(wb, sheet, offset, limit),
        }
    }

    fn ensure_sheet(&self, sheet: &str) -> Result<(), SourceError> {
        if self.sheets.iter().any(|info| info.name == sheet) {
            Ok(())
        } else {
            Err(SourceError::SheetNotFound {
                name: sheet.to_owned(),
            })
        }
    }
}

struct XlsxPageBuilder {
    offset: u64,
    limit: usize,
    page_end: u64,
    header_row_idx: Option<u32>,
    header_cells: Vec<String>,
    widest_col: usize,
    highest_data_row: Option<usize>,
    page_rows: Vec<Vec<String>>,
    used_bytes: usize,
    is_cut: bool,
}

impl XlsxPageBuilder {
    fn new(offset: u64, limit: usize) -> Self {
        Self {
            offset,
            limit,
            page_end: offset.saturating_add(limit as u64),
            header_row_idx: None,
            header_cells: Vec::new(),
            widest_col: 0,
            highest_data_row: None,
            page_rows: Vec::new(),
            used_bytes: 0,
            is_cut: false,
        }
    }

    /// Consumes one non-empty cell; returns `false` when the row cap stops scanning.
    fn push_cell(&mut self, row_u32: u32, col_u32: u32, value: &DataRef<'_>) -> bool {
        let col = col_u32 as usize;
        if col >= MAX_COLUMNS {
            return true;
        }
        let header_idx = *self.header_row_idx.get_or_insert(row_u32);
        self.widest_col = self.widest_col.max(col + 1);

        if row_u32 == header_idx {
            set_cell(&mut self.header_cells, col, format_data_ref(value));
            return true;
        }
        let Some(data_row_u32) = row_u32.checked_sub(header_idx.saturating_add(1)) else {
            return true;
        };
        let data_row = data_row_u32 as usize;
        if data_row >= MAX_SPREADSHEET_ROWS {
            self.is_cut = true;
            return false;
        }
        self.highest_data_row = Some(self.highest_data_row.map_or(data_row, |p| p.max(data_row)));
        self.record_page_cell(data_row as u64, col, value);
        true
    }

    fn record_page_cell(&mut self, data_row: u64, col: usize, value: &DataRef<'_>) {
        if self.limit == 0
            || data_row < self.offset
            || data_row >= self.page_end
            || self.used_bytes >= ROWS_BYTES
        {
            return;
        }
        let page_idx = (data_row - self.offset) as usize;
        if page_idx >= self.page_rows.len() {
            self.page_rows.resize_with(page_idx + 1, Vec::new);
        }
        let text = format_data_ref(value);
        self.used_bytes = self.used_bytes.saturating_add(text.len());
        set_cell(&mut self.page_rows[page_idx], col, text);
        if self.used_bytes >= ROWS_BYTES {
            self.is_cut = true;
        }
    }

    fn finish(mut self) -> TablePage {
        let total_rows = self.highest_data_row.map_or(0, |last| last as u64 + 1);
        let columns = header_of(
            self.header_row_idx.map(|_| self.header_cells),
            self.widest_col,
        );
        if !self.is_cut && self.limit > 0 && total_rows > self.offset {
            let expected = usize::try_from(total_rows - self.offset)
                .unwrap_or(self.limit)
                .min(self.limit);
            if self.page_rows.len() < expected {
                self.page_rows.resize_with(expected, Vec::new);
            }
        }
        for row in &mut self.page_rows {
            row.resize(columns.len(), String::new());
        }
        TablePage {
            columns,
            rows: self.page_rows,
            nulls: Vec::new(),
            total_rows,
            offset: self.offset,
            is_cut: self.is_cut,
        }
    }
}

/// Streams an XLSX worksheet cell-by-cell without allocating a dense bounding-box `Range`.
fn read_xlsx_page(
    wb: &mut Xlsx<CappedArchiveReader<BufReader<File>>>,
    path: &Path,
    sheet: &str,
    offset: u64,
    limit: usize,
) -> Result<TablePage, SourceError> {
    let mut reader = match wb.worksheet_cells_reader(sheet) {
        Ok(reader) => reader,
        Err(XlsxError::NotAWorksheet(_)) => {
            return Ok(TablePage {
                offset,
                ..TablePage::default()
            });
        }
        Err(err) => return Err(classify_xlsx_error(err, path)),
    };

    let mut builder = XlsxPageBuilder::new(offset, limit);
    while let Some(cell) = reader
        .next_cell()
        .map_err(|err| classify_xlsx_error(err, path))?
    {
        if matches!(cell.get_value(), DataRef::Empty) {
            continue;
        }
        let (row, col) = cell.get_position();
        if !builder.push_cell(row, col, cell.get_value()) {
            break;
        }
    }
    Ok(builder.finish())
}

/// Reads one bounded page from an already-validated ODS worksheet.
fn read_ods_page(
    wb: &mut Ods<Cursor<Vec<u8>>>,
    sheet: &str,
    offset: u64,
    limit: usize,
) -> Result<TablePage, SourceError> {
    let range = wb
        .worksheet_range(sheet)
        .map_err(|err| SourceError::Spreadsheet {
            message: err.to_string(),
        })?;
    let mut rows_iter = range.rows();
    let Some(first_row) = rows_iter.next() else {
        return Ok(TablePage {
            offset,
            ..TablePage::default()
        });
    };
    let col_count = range.width().min(MAX_COLUMNS);
    let header_cells: Vec<String> = first_row.iter().take(col_count).map(format_data).collect();
    let columns = header_of(Some(header_cells), col_count);

    let raw_data_rows = range.height().saturating_sub(1);
    let total_rows = raw_data_rows.min(MAX_SPREADSHEET_ROWS);
    let mut is_cut = raw_data_rows > MAX_SPREADSHEET_ROWS;

    let start = usize::try_from(offset)
        .unwrap_or(usize::MAX)
        .min(total_rows);
    let take_count = limit.min(total_rows.saturating_sub(start));
    let mut collected = Vec::with_capacity(take_count.min(1024));
    let mut used_bytes = 0_usize;

    for row in rows_iter.skip(start).take(take_count) {
        let mut cells = Vec::with_capacity(col_count);
        for cell in row.iter().take(col_count) {
            let formatted = format_data(cell);
            used_bytes = used_bytes.saturating_add(formatted.len());
            cells.push(formatted);
        }
        cells.resize(col_count, String::new());
        collected.push(cells);
        if used_bytes >= ROWS_BYTES {
            is_cut = true;
            break;
        }
    }

    Ok(TablePage {
        columns,
        rows: collected,
        nulls: Vec::new(),
        total_rows: total_rows as u64,
        offset,
        is_cut,
    })
}

fn set_cell(row: &mut Vec<String>, col: usize, value: String) {
    if col >= row.len() {
        row.resize(col + 1, String::new());
    }
    if let Some(slot) = row.get_mut(col) {
        *slot = value;
    }
}

fn format_data_ref(value: &DataRef<'_>) -> String {
    match value {
        DataRef::Empty => String::new(),
        DataRef::Int(num) => num.to_string(),
        DataRef::Float(num) => num.to_string(),
        DataRef::String(text) => truncate_text(text),
        DataRef::SharedString(text) => truncate_text(text),
        DataRef::Bool(flag) => flag.to_string(),
        DataRef::DateTime(dt) => format_excel_datetime(*dt),
        DataRef::DateTimeIso(iso) | DataRef::DurationIso(iso) => truncate_text(iso),
        DataRef::Error(err) => err.to_string(),
    }
}

fn format_data(value: &Data) -> String {
    match value {
        Data::Empty => String::new(),
        Data::Int(num) => num.to_string(),
        Data::Float(num) => num.to_string(),
        Data::String(text) => truncate_text(text),
        Data::Bool(flag) => flag.to_string(),
        Data::DateTime(dt) => format_excel_datetime(*dt),
        Data::DateTimeIso(iso) | Data::DurationIso(iso) => truncate_text(iso),
        Data::Error(err) => err.to_string(),
    }
}

fn truncate_text(text: &str) -> String {
    if text.len() <= MAX_TEXT_CELL_BYTES {
        return text.to_owned();
    }
    let mut end = MAX_TEXT_CELL_BYTES;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}… ({} bytes)", &text[..end], text.len())
}

fn format_excel_datetime(dt: ExcelDateTime) -> String {
    if dt.is_duration() {
        let total_secs = (dt.as_f64() * 86_400.0).round() as i64;
        let sign = if total_secs < 0 { "-" } else { "" };
        let abs = total_secs.unsigned_abs();
        let hours = abs / 3_600;
        let minutes = (abs % 3_600) / 60;
        let seconds = abs % 60;
        return format!("{sign}{hours:02}:{minutes:02}:{seconds:02}");
    }
    let (year, month, day, hour, minute, second, milli) = dt.to_ymd_hms_milli();
    if hour == 0 && minute == 0 && second == 0 && milli == 0 {
        format!("{year:04}-{month:02}-{day:02}")
    } else if milli == 0 {
        format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}")
    } else {
        format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}.{milli:03}")
    }
}
