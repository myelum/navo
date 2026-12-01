use std::sync::Arc;

use navo_l10n::tr;
use navo_structured::SMALL_LIMIT;
use navo_structured::table::{
    SheetKind, SpreadsheetTableSource, SqliteTableSource, Table, TablePage, first_record,
    header_of, parse_table, sniff as dialect_of,
};

use super::{Load, Loaded, Slot, Sniff, ViewerKind, named};
use crate::prelude::*;
use crate::window_view::viewer::body::{Attach, ViewerBody};
use crate::window_view::viewer::table::{
    SOURCE_ROW_CAP, SourceTable, TableBody, TableFile, TableLoad, TableSourceKind,
};

const TABLE: u8 = 70;
const STRUCTURED_TABLE: u8 = 80;
const SNIFF_BYTES: usize = 64 * 1024;
const SQLITE_MAGIC: &[u8; 16] = b"SQLite format 3\0";
const ZIP_LOCAL_MAGIC: &[u8; 4] = b"PK\x03\x04";
const ZIP_EMPTY_MAGIC: &[u8; 4] = b"PK\x05\x06";

fn is_sqlite(sniff: &Sniff<'_>) -> bool {
    sniff.head.starts_with(SQLITE_MAGIC)
}

fn is_spreadsheet(sniff: &Sniff<'_>) -> bool {
    named(sniff.name, &["xlsx", "xlsm", "xlam", "ods"])
        && (sniff.head.starts_with(ZIP_LOCAL_MAGIC) || sniff.head.starts_with(ZIP_EMPTY_MAGIC))
}

fn load_sqlite(load: Load<'_>) -> Result<Loaded, String> {
    let path =
        (load.hooks.local_path)(load.location).ok_or_else(|| tr("table-source-local-only"))?;
    load.ensure_open()?;
    let source = SqliteTableSource::open(&path).map_err(|err| err.to_string())?;
    let sheets = source.sheets().to_vec();
    let active_sheet = sheets
        .iter()
        .find(|info| info.kind == SheetKind::Table)
        .or_else(|| sheets.first())
        .map(|info| info.name.clone());
    let page = match active_sheet.as_deref() {
        Some(sheet) => source
            .read_page(sheet, 0, SOURCE_ROW_CAP)
            .map_err(|err| err.to_string())?,
        None => TablePage::default(),
    };
    Ok(Box::new(TableFile {
        len: load.sniff.len,
        load: TableLoad::Source(SourceTable {
            kind: TableSourceKind::Sqlite,
            path: Arc::new(path),
            sheets,
            active_sheet,
            page,
        }),
    }))
}

fn load_spreadsheet(load: Load<'_>) -> Result<Loaded, String> {
    let path =
        (load.hooks.local_path)(load.location).ok_or_else(|| tr("table-source-local-only"))?;
    load.ensure_open()?;
    let mut source = SpreadsheetTableSource::open(&path).map_err(|err| err.to_string())?;
    let format = source.format();
    let sheets = source.sheets().to_vec();
    let active_sheet = sheets
        .iter()
        .find(|info| info.kind == SheetKind::Table)
        .or_else(|| sheets.first())
        .map(|info| info.name.clone());
    let page = match active_sheet.as_deref() {
        Some(sheet) => source
            .read_page(sheet, 0, SOURCE_ROW_CAP)
            .map_err(|err| err.to_string())?,
        None => TablePage::default(),
    };
    Ok(Box::new(TableFile {
        len: load.sniff.len,
        load: TableLoad::Source(SourceTable {
            kind: TableSourceKind::Spreadsheet(format),
            path: Arc::new(path),
            sheets,
            active_sheet,
            page,
        }),
    }))
}

fn big(head: &[u8]) -> TableLoad {
    let dialect = dialect_of(head);
    let first = first_record(head, dialect);
    let columns = first.len();
    let header = header_of(dialect.has_header.then_some(first), columns);
    TableLoad::Indexed {
        table: Table {
            header,
            rows: Vec::new(),
            columns,
            widest: columns,
        },
        dialect,
    }
}

pub(super) struct TableKind;

impl ViewerKind for TableKind {
    fn id(&self) -> &'static str {
        "table"
    }

    fn name(&self) -> &'static str {
        "Table"
    }

    fn slot(&self) -> Slot {
        Slot::Rich
    }

    fn score(&self, sniff: &Sniff<'_>) -> u8 {
        if is_sqlite(sniff) || is_spreadsheet(sniff) {
            STRUCTURED_TABLE
        } else if named(sniff.name, &["csv", "tsv"]) && !sniff.looks_binary() {
            TABLE
        } else {
            0
        }
    }

    fn load(&self, load: Load<'_>) -> Result<Loaded, String> {
        if is_sqlite(load.sniff) {
            return load_sqlite(load);
        }
        if is_spreadsheet(load.sniff) {
            return load_spreadsheet(load);
        }
        let Load {
            hooks,
            location,
            sniff,
            ..
        } = load;
        let table = if sniff.len > SMALL_LIMIT {
            big(sniff.head)
        } else {
            let bytes = (hooks.bytes)(location, SMALL_LIMIT)?;
            load.ensure_open()?;
            let dialect = dialect_of(bytes.get(..SNIFF_BYTES).unwrap_or(&bytes));
            let table = parse_table(&bytes, dialect).map_err(|error| error.to_string())?;
            TableLoad::Memory { table, dialect }
        };
        Ok(Box::new(TableFile {
            len: sniff.len,
            load: table,
        }))
    }

    fn attach(
        &self,
        attach: Attach,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<Box<dyn ViewerBody>, String> {
        let file = attach
            .loaded
            .downcast::<TableFile>()
            .map_err(|_| "The table view got data it cannot show.".to_owned())?;
        Ok(Box::new(TableBody::new(*file, attach.host, window, cx)))
    }
}
