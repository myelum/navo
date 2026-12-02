use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};
use rusqlite::Connection;
use tempfile::TempDir;
use zip::CompressionMethod;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use super::structured::fake_with;
use super::{Log, Setup, hooks, label, press_only, redraw, text_of, visible, window_with};
use crate::window_view::NavoWindow;
use crate::window_view::tests::{press, settle, type_in, viewer_open};
use crate::window_view::viewer::{FileHooks, Kinds};

fn create_sqlite_fixture(dir: &Path) -> PathBuf {
    let path = dir.join("sample.sqlite");
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(
        "CREATE TABLE orders (id INTEGER PRIMARY KEY, item TEXT, amount REAL);
         INSERT INTO orders (id, item, amount) VALUES (1, 'Bolt', 12.5), (2, 'Nut', 4.0);
         CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT, score REAL);
         INSERT INTO users (id, name, score) VALUES (1, 'Alice', 98.5), (2, 'Bob', 75.0), (3, 'Cara', NULL);",
    )
    .unwrap();
    drop(conn);
    path
}

fn create_xlsx_fixture(dir: &Path) -> PathBuf {
    let path = dir.join("book.xlsx");
    let content_types = br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
  <Override PartName="/xl/worksheets/sheet2.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
</Types>"#;
    let rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#;
    let wb = br#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"
          xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets>
    <sheet name="Sales" sheetId="1" r:id="rId1"/>
    <sheet name="Notes" sheetId="2" r:id="rId2"/>
  </sheets>
</workbook>"#;
    let wb_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/>
</Relationships>"#;
    let sheet1 = br#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <sheetData>
    <row r="1"><c r="A1" t="inlineStr"><is><t>Item</t></is></c><c r="B1" t="inlineStr"><is><t>Qty</t></is></c></row>
    <row r="2"><c r="A2" t="inlineStr"><is><t>Pear</t></is></c><c r="B2"><v>10</v></c></row>
    <row r="3"><c r="A3" t="inlineStr"><is><t>Fig</t></is></c><c r="B3"><v>100</v></c></row>
  </sheetData>
</worksheet>"#;
    let sheet2 = br#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <sheetData>
    <row r="1"><c r="A1" t="inlineStr"><is><t>Key</t></is></c><c r="B1" t="inlineStr"><is><t>Value</t></is></c></row>
    <row r="2"><c r="A2" t="inlineStr"><is><t>owner</t></is></c><c r="B2" t="inlineStr"><is><t>admin</t></is></c></row>
  </sheetData>
</worksheet>"#;

    let file = File::create(&path).unwrap();
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, content) in [
        ("[Content_Types].xml", content_types.as_slice()),
        ("_rels/.rels", rels.as_slice()),
        ("xl/workbook.xml", wb.as_slice()),
        ("xl/_rels/workbook.xml.rels", wb_rels.as_slice()),
        ("xl/worksheets/sheet1.xml", sheet1.as_slice()),
        ("xl/worksheets/sheet2.xml", sheet2.as_slice()),
    ] {
        zip.start_file(name, opts).unwrap();
        zip.write_all(content).unwrap();
    }
    zip.finish().unwrap();
    path
}

fn open_local_file(
    cx: &mut TestAppContext,
    name: &str,
    path: PathBuf,
) -> (AnyWindowHandle, Entity<NavoWindow>) {
    let bytes = fs::read(&path).unwrap();
    let len = bytes.len() as u64;
    let base = hooks(Setup::new(bytes), &Log::default());
    let local_path = Arc::new(move |_: &navo_core::Location| Some(path.clone()));
    let files = FileHooks { local_path, ..base };
    let (window, view) = window_with(cx, fake_with(name, len), files, Kinds::builtin());
    press(cx, window, &view, "down");
    press_only(cx, window, "f3");
    settle(cx, &view);
    redraw(cx, window);
    (window, view)
}

fn click_id(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    view: &Entity<NavoWindow>,
    id: impl Into<gpui_kit::ElementId>,
) {
    let id = id.into();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    })
    .expect("window");
    settle(cx, view);
    redraw(cx, window);
}

#[gpui_kit::test]
fn f3_on_sqlite_opens_table_switches_sheets_runs_sql_and_rejects_drop_table(
    cx: &mut TestAppContext,
) {
    let dir = TempDir::new().unwrap();
    let db_path = create_sqlite_fixture(dir.path());
    let before = fs::read(&db_path).unwrap();

    let (window, view) = open_local_file(cx, "sample.sqlite", db_path.clone());
    assert_eq!(text_of(cx, window, "viewer-mode"), "SQLite");
    assert_eq!(label(cx, window, ("table-sheet", 0)), "orders");
    assert_eq!(label(cx, window, ("table-sheet", 1)), "users");
    assert_eq!(label(cx, window, ("table-row", 0)), "1: 1, Bolt, 12.5");

    click_id(cx, window, &view, ("table-sheet", 1_usize));
    assert_eq!(label(cx, window, ("table-row", 0)), "1: 1, Alice, 98.5");
    assert_eq!(text_of(cx, window, "table-stat-count"), "Count: 3");

    click_id(cx, window, &view, "table-sql-input");
    type_in(
        cx,
        window,
        &view,
        "SELECT name, score FROM users WHERE score > 80",
    );
    press(cx, window, &view, "enter");
    settle(cx, &view);
    redraw(cx, window);

    assert_eq!(text_of(cx, window, "table-sql-status"), "1 row");
    assert_eq!(label(cx, window, ("table-row", 0)), "1: Alice, 98.5");
    assert_eq!(text_of(cx, window, "table-stat-count"), "Count: 1");

    click_id(cx, window, &view, "table-sql-input");
    press(cx, window, &view, "ctrl-a");
    press(cx, window, &view, "backspace");
    type_in(cx, window, &view, "DROP TABLE users");
    click_id(cx, window, &view, "table-sql-run");

    assert!(visible(cx, window, "table-sql-error"));
    let err_text = text_of(cx, window, "table-sql-error");
    assert!(
        err_text.to_ascii_lowercase().contains("read-only"),
        "expected read-only rejection error, got {err_text:?}"
    );
    assert_eq!(before, fs::read(&db_path).unwrap());
    assert!(!dir.path().join("sample.sqlite-wal").exists());
    assert!(!dir.path().join("sample.sqlite-shm").exists());

    click_id(cx, window, &view, "table-sql-reset");
    assert!(!visible(cx, window, "table-sql-error"));
    assert_eq!(label(cx, window, ("table-row", 0)), "1: 1, Alice, 98.5");

    click_id(cx, window, &view, "table-sql-input");
    press(cx, window, &view, "escape");
    assert!(viewer_open(cx, &view));
    press(cx, window, &view, "escape");
    assert!(!viewer_open(cx, &view));
}

#[gpui_kit::test]
fn f3_on_xlsx_opens_table_viewer_over_archive_and_switches_worksheets(cx: &mut TestAppContext) {
    let dir = TempDir::new().unwrap();
    let xlsx_path = create_xlsx_fixture(dir.path());

    let (window, view) = open_local_file(cx, "book.xlsx", xlsx_path);
    assert_eq!(text_of(cx, window, "viewer-mode"), "XLSX");
    assert_eq!(label(cx, window, ("table-sheet", 0)), "Sales");
    assert_eq!(label(cx, window, ("table-sheet", 1)), "Notes");
    assert_eq!(label(cx, window, ("table-row", 0)), "1: Pear, 10");
    assert_eq!(text_of(cx, window, "table-stat-count"), "Count: 2");
    assert!(!visible(cx, window, "table-sql-input"));

    click_id(cx, window, &view, ("table-sheet", 1_usize));
    assert_eq!(label(cx, window, ("table-row", 0)), "1: owner, admin");
    assert_eq!(text_of(cx, window, "table-stat-count"), "Count: 1");
}

#[gpui_kit::test]
fn sqlite_column_stats_treats_sql_null_as_null_and_keeps_literal_null_text(
    cx: &mut TestAppContext,
) {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("orders_null.sqlite");
    let conn = Connection::open(&db_path).unwrap();
    conn.execute_batch(
        "CREATE TABLE orders (id INTEGER PRIMARY KEY, amount REAL, note TEXT);
         INSERT INTO orders (id, amount, note) VALUES
             (1, 1250.5, 'NULL'),
             (2, 420.25, NULL),
             (3, 9900.0, 'ok'),
             (4, 3100.0, 'ok'),
             (5, 750.0, NULL),
             (6, 5400.75, 'alpha'),
             (7, 825.5, 'beta'),
             (8, NULL, 'gamma');",
    )
    .unwrap();
    drop(conn);

    let (window, view) = open_local_file(cx, "orders_null.sqlite", db_path);
    // Move cursor to the `amount` column (7 finite floats + 1 SQL NULL).
    press(cx, window, &view, "right");
    assert_eq!(text_of(cx, window, "table-stat-count"), "Count: 7");
    assert_eq!(text_of(cx, window, "table-stat-nulls"), "Nulls: 1");
    assert_eq!(text_of(cx, window, "table-stat-distinct"), "Distinct: 7");
    assert_eq!(text_of(cx, window, "table-stat-min"), "Min: 420.25");
    assert_eq!(text_of(cx, window, "table-stat-max"), "Max: 9900");

    // Move cursor to the `note` column (2 SQL NULLs + 1 literal text 'NULL' + 5 other strings).
    press(cx, window, &view, "right");
    assert_eq!(text_of(cx, window, "table-stat-count"), "Count: 6");
    assert_eq!(text_of(cx, window, "table-stat-nulls"), "Nulls: 2");
    assert_eq!(text_of(cx, window, "table-stat-distinct"), "Distinct: 5");
    assert_eq!(text_of(cx, window, "table-stat-min"), "Min: alpha");
    assert_eq!(text_of(cx, window, "table-stat-max"), "Max: ok");
}
