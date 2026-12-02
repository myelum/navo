//! Multi-sheet table sources (read-only SQLite in E11a; XLSX/ODS spreadsheets in E11b).

pub mod spreadsheet;
pub mod sqlite;

#[cfg(test)]
mod spreadsheet_tests;
#[cfg(test)]
mod tests;

use std::path::PathBuf;

use thiserror::Error;

pub use spreadsheet::{
    MAX_ODS_EXPANDED_CELLS, MAX_SPREADSHEET_FILE_BYTES, MAX_SPREADSHEET_ROWS, MAX_ZIP_ENTRIES,
    MAX_ZIP_ENTRY_BYTES, MAX_ZIP_UNCOMPRESSED_BYTES, SpreadsheetFormat, SpreadsheetTableSource,
};
pub use sqlite::{BLOB_PREVIEW_BYTES, SqliteTableSource, quote_identifier};

/// Kind of sheet exposed by a structured table source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SheetKind {
    Table,
    View,
    Worksheet,
}

/// Metadata for a single selectable sheet (table, view, or worksheet).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetInfo {
    pub name: String,
    pub kind: SheetKind,
}

/// One paged window of rows from a table source.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TablePage {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    /// Per-cell explicit null mask (e.g. SQLite `NULL`); empty when the source has no typed nulls.
    pub nulls: Vec<Vec<bool>>,
    pub total_rows: u64,
    pub offset: u64,
    pub is_cut: bool,
}

impl TablePage {
    /// Returns whether `(row, column)` originated from an explicit null value (such as SQL `NULL`).
    #[must_use]
    pub fn is_null_cell(&self, row: usize, column: usize) -> bool {
        self.nulls
            .get(row)
            .and_then(|flags| flags.get(column))
            .copied()
            .unwrap_or(false)
    }

    /// Computes column statistics for `column` over this page, respecting explicit null flags.
    #[must_use]
    pub fn column_stats(&self, column: usize, partial: bool) -> crate::table::ColumnStats {
        crate::table::column_stats_with_nulls(&self.rows, &self.nulls, column, partial)
    }
}

/// Result of a read-only SQL query against a database table source.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QueryResult {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    /// Per-cell explicit null mask for SQL `NULL` values; empty when no cell is null.
    pub nulls: Vec<Vec<bool>>,
    pub truncated: bool,
}

impl QueryResult {
    /// Returns whether `(row, column)` originated from a SQL `NULL`.
    #[must_use]
    pub fn is_null_cell(&self, row: usize, column: usize) -> bool {
        self.nulls
            .get(row)
            .and_then(|flags| flags.get(column))
            .copied()
            .unwrap_or(false)
    }

    /// Computes column statistics for `column` over this query result, respecting SQL `NULL`s.
    #[must_use]
    pub fn column_stats(&self, column: usize) -> crate::table::ColumnStats {
        crate::table::column_stats_with_nulls(&self.rows, &self.nulls, column, self.truncated)
    }
}

/// Typed errors returned by table sources.
#[derive(Debug, Error)]
pub enum SourceError {
    #[error("failed to read {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("not a valid SQLite database: {path}")]
    NotSqlite { path: PathBuf },
    #[error("not a valid XLSX or ODS spreadsheet: {path}")]
    NotSpreadsheet { path: PathBuf },
    #[error("spreadsheet exceeds safety limit for {path}: {detail}")]
    TooLarge { path: PathBuf, detail: String },
    #[error("corrupt SQLite database: {message}")]
    Corrupt { message: String },
    #[error("sheet not found: {name}")]
    SheetNotFound { name: String },
    #[error("read-only connection rejected write statement: {message}")]
    ReadOnly { message: String },
    #[error("SQLite query exceeded execution limit: {message}")]
    QueryLimitExceeded { message: String },
    #[error("spreadsheet error: {message}")]
    Spreadsheet { message: String },
    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
}
