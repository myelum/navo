use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use tempfile::TempDir;
use zip::CompressionMethod;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use super::{
    MAX_ZIP_ENTRY_BYTES, SheetInfo, SheetKind, SourceError, SpreadsheetFormat,
    SpreadsheetTableSource,
};

fn write_zip(path: &Path, entries: &[(&str, &[u8], CompressionMethod)]) {
    let file = File::create(path).unwrap();
    let mut zip = ZipWriter::new(file);
    for (name, content, method) in entries {
        let options = SimpleFileOptions::default().compression_method(*method);
        zip.start_file(*name, options).unwrap();
        zip.write_all(content).unwrap();
    }
    zip.finish().unwrap();
}

const XLSX_CONTENT_TYPES: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
  <Override PartName="/xl/worksheets/sheet2.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
  <Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/>
  <Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>
</Types>"#;

const XLSX_RELS: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#;

const XLSX_WB: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"
          xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets>
    <sheet name="Sales" sheetId="1" r:id="rId1"/>
    <sheet name="Notes" sheetId="2" r:id="rId2"/>
  </sheets>
</workbook>"#;

const XLSX_WB_RELS: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/>
  <Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings.xml"/>
  <Relationship Id="rId4" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
</Relationships>"#;

const XLSX_SHARED_STRINGS: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="7" uniqueCount="7">
  <si><t>Item</t></si>
  <si><t>Qty</t></si>
  <si><t>Active</t></si>
  <si><t>Date</t></si>
  <si><t>Status</t></si>
  <si><t>Apple</t></si>
  <si><t>Pear</t></si>
</sst>"#;

const XLSX_STYLES: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <cellXfs count="2">
    <xf numFmtId="0" fontId="0" fillId="0" borderId="0"/>
    <xf numFmtId="14" fontId="0" fillId="0" borderId="0" applyNumberFormat="1"/>
  </cellXfs>
</styleSheet>"#;

// 45943 = 2025-10-13 in Excel 1900 epoch; 45943.5 = 2025-10-13 12:00:00.
const XLSX_SHEET1: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <sheetData>
    <row r="1">
      <c r="A1" t="s"><v>0</v></c>
      <c r="B1" t="s"><v>1</v></c>
      <c r="C1" t="s"><v>2</v></c>
      <c r="D1" t="s"><v>3</v></c>
      <c r="E1" t="s"><v>4</v></c>
    </row>
    <row r="2">
      <c r="A2" t="s"><v>5</v></c>
      <c r="B2"><v>10</v></c>
      <c r="C2" t="b"><v>1</v></c>
      <c r="D2" s="1"><v>45943</v></c>
      <c r="E2" t="e"><v>#DIV/0!</v></c>
    </row>
    <row r="3">
      <c r="A3" t="s"><v>6</v></c>
      <c r="B3"><v>2.5</v></c>
      <c r="C3" t="b"><v>0</v></c>
      <c r="D3" s="1"><v>45943.5</v></c>
    </row>
    <row r="4">
      <c r="A4" t="inlineStr"><is><t>Fig</t></is></c>
      <c r="B4"><v>100</v></c>
    </row>
  </sheetData>
</worksheet>"#;

const XLSX_SHEET2: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <sheetData>
    <row r="1"><c r="A1" t="inlineStr"><is><t>Key</t></is></c><c r="B1" t="inlineStr"><is><t>Value</t></is></c></row>
    <row r="2"><c r="A2" t="inlineStr"><is><t>owner</t></is></c><c r="B2" t="inlineStr"><is><t>admin</t></is></c></row>
  </sheetData>
</worksheet>"#;

fn create_xlsx_fixture(dir: &Path) -> PathBuf {
    let path = dir.join("fixture.xlsx");
    write_zip(
        &path,
        &[
            (
                "[Content_Types].xml",
                XLSX_CONTENT_TYPES,
                CompressionMethod::Deflated,
            ),
            ("_rels/.rels", XLSX_RELS, CompressionMethod::Deflated),
            ("xl/workbook.xml", XLSX_WB, CompressionMethod::Deflated),
            (
                "xl/_rels/workbook.xml.rels",
                XLSX_WB_RELS,
                CompressionMethod::Deflated,
            ),
            (
                "xl/sharedStrings.xml",
                XLSX_SHARED_STRINGS,
                CompressionMethod::Deflated,
            ),
            ("xl/styles.xml", XLSX_STYLES, CompressionMethod::Deflated),
            (
                "xl/worksheets/sheet1.xml",
                XLSX_SHEET1,
                CompressionMethod::Deflated,
            ),
            (
                "xl/worksheets/sheet2.xml",
                XLSX_SHEET2,
                CompressionMethod::Deflated,
            ),
        ],
    );
    path
}

fn create_ods_fixture(dir: &Path, content_xml: &[u8], file_name: &str) -> PathBuf {
    let path = dir.join(file_name);
    let mimetype = b"application/vnd.oasis.opendocument.spreadsheet";
    let manifest = br#"<?xml version="1.0" encoding="UTF-8"?>
<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0">
  <manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.spreadsheet"/>
  <manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/>
</manifest:manifest>"#;

    write_zip(
        &path,
        &[
            ("mimetype", mimetype, CompressionMethod::Stored),
            (
                "META-INF/manifest.xml",
                manifest,
                CompressionMethod::Deflated,
            ),
            ("content.xml", content_xml, CompressionMethod::Deflated),
        ],
    );
    path
}

#[test]
fn opens_multisheet_xlsx_with_mixed_types_dates_errors_and_paging() {
    let dir = TempDir::new().unwrap();
    let xlsx = create_xlsx_fixture(dir.path());
    let before = fs::read(&xlsx).unwrap();

    let mut source = SpreadsheetTableSource::open(&xlsx).unwrap();
    assert_eq!(source.format(), SpreadsheetFormat::Xlsx);
    assert_eq!(
        source.sheets(),
        &[
            SheetInfo {
                name: "Sales".to_owned(),
                kind: SheetKind::Worksheet,
            },
            SheetInfo {
                name: "Notes".to_owned(),
                kind: SheetKind::Worksheet,
            },
        ]
    );

    assert_eq!(
        source.sheet_columns("Sales").unwrap(),
        vec!["Item", "Qty", "Active", "Date", "Status"]
    );
    assert_eq!(source.sheet_row_count("Sales").unwrap(), 3);

    let page1 = source.read_page("Sales", 0, 2).unwrap();
    assert_eq!(page1.total_rows, 3);
    assert_eq!(page1.offset, 0);
    assert!(!page1.is_cut);
    assert_eq!(page1.rows.len(), 2);
    assert_eq!(
        page1.rows[0],
        vec!["Apple", "10", "true", "2025-10-13", "#DIV/0!"]
    );
    assert_eq!(
        page1.rows[1],
        vec!["Pear", "2.5", "false", "2025-10-13 12:00:00", ""]
    );

    let page2 = source.read_page("Sales", 2, 2).unwrap();
    assert_eq!(page2.rows, vec![vec!["Fig", "100", "", "", ""]]);

    let notes = source.read_page("Notes", 0, 10).unwrap();
    assert_eq!(notes.columns, vec!["Key", "Value"]);
    assert_eq!(notes.rows, vec![vec!["owner", "admin"]]);

    assert!(matches!(
        source.read_page("Missing", 0, 10),
        Err(SourceError::SheetNotFound { .. })
    ));

    drop(source);
    assert_eq!(before, fs::read(&xlsx).unwrap());
}

#[test]
fn opens_multisheet_ods_with_mixed_types_and_trailing_calc_empty_rows() {
    let dir = TempDir::new().unwrap();
    let content_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content
    xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
    xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0"
    xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0">
  <office:body>
    <office:spreadsheet>
      <table:table table:name="Inventory">
        <table:table-row>
          <table:table-cell office:value-type="string"><text:p>Name</text:p></table:table-cell>
          <table:table-cell office:value-type="string"><text:p>Count</text:p></table:table-cell>
          <table:table-cell office:value-type="string"><text:p>InStock</text:p></table:table-cell>
          <table:table-cell office:value-type="string"><text:p>Updated</text:p></table:table-cell>
        </table:table-row>
        <table:table-row>
          <table:table-cell office:value-type="string"><text:p>Bolt</text:p></table:table-cell>
          <table:table-cell office:value-type="float" office:value="42"><text:p>42</text:p></table:table-cell>
          <table:table-cell office:value-type="boolean" office:boolean-value="true"><text:p>TRUE</text:p></table:table-cell>
          <table:table-cell office:value-type="date" office:date-value="2026-11-30"><text:p>2026-11-30</text:p></table:table-cell>
        </table:table-row>
        <table:table-row>
          <table:table-cell office:value-type="string"><text:p>Nut</text:p></table:table-cell>
          <table:table-cell office:value-type="float" office:value="7.5"><text:p>7.5</text:p></table:table-cell>
          <table:table-cell/>
          <table:table-cell/>
        </table:table-row>
        <table:table-row table:number-rows-repeated="1048573">
          <table:table-cell table:number-columns-repeated="1024"/>
        </table:table-row>
      </table:table>
      <table:table table:name="EmptySheet"/>
    </office:spreadsheet>
  </office:body>
</office:document-content>"#;
    let ods = create_ods_fixture(dir.path(), content_xml, "fixture.ods");
    let before = fs::read(&ods).unwrap();

    let mut source = SpreadsheetTableSource::open(&ods).unwrap();
    assert_eq!(source.format(), SpreadsheetFormat::Ods);
    assert_eq!(
        source.sheets(),
        &[
            SheetInfo {
                name: "Inventory".to_owned(),
                kind: SheetKind::Worksheet,
            },
            SheetInfo {
                name: "EmptySheet".to_owned(),
                kind: SheetKind::Worksheet,
            },
        ]
    );

    let page = source.read_page("Inventory", 0, 10).unwrap();
    assert_eq!(page.columns, vec!["Name", "Count", "InStock", "Updated"]);
    assert_eq!(page.total_rows, 2);
    assert_eq!(page.rows[0], vec!["Bolt", "42", "true", "2026-11-30"]);
    assert_eq!(page.rows[1], vec!["Nut", "7.5", "", ""]);

    let paged = source.read_page("Inventory", 1, 1).unwrap();
    assert_eq!(paged.offset, 1);
    assert_eq!(paged.rows, vec![vec!["Nut", "7.5", "", ""]]);

    let empty = source.read_page("EmptySheet", 0, 10).unwrap();
    assert!(empty.columns.is_empty());
    assert_eq!(empty.total_rows, 0);

    drop(source);
    assert_eq!(before, fs::read(&ods).unwrap());
}

#[test]
fn rejects_missing_empty_plain_non_spreadsheet_zip_and_corrupt_xml() {
    let dir = TempDir::new().unwrap();

    assert!(matches!(
        SpreadsheetTableSource::open(dir.path().join("missing.xlsx")),
        Err(SourceError::Io { .. })
    ));

    let empty = dir.path().join("empty.xlsx");
    fs::write(&empty, b"").unwrap();
    assert!(matches!(
        SpreadsheetTableSource::open(&empty),
        Err(SourceError::NotSpreadsheet { .. })
    ));

    let plain = dir.path().join("plain.txt");
    fs::write(&plain, b"not a zip archive at all").unwrap();
    assert!(matches!(
        SpreadsheetTableSource::open(&plain),
        Err(SourceError::NotSpreadsheet { .. })
    ));

    let generic_zip = dir.path().join("other.zip");
    write_zip(
        &generic_zip,
        &[("readme.txt", b"hello", CompressionMethod::Deflated)],
    );
    assert!(matches!(
        SpreadsheetTableSource::open(&generic_zip),
        Err(SourceError::NotSpreadsheet { .. })
    ));

    let corrupt_xlsx = dir.path().join("corrupt.xlsx");
    write_zip(
        &corrupt_xlsx,
        &[(
            "xl/workbook.xml",
            b"<workbook><unclosed",
            CompressionMethod::Deflated,
        )],
    );
    assert!(matches!(
        SpreadsheetTableSource::open(&corrupt_xlsx),
        Err(SourceError::Spreadsheet { .. })
    ));
}

#[test]
fn rejects_zip_bomb_entry_exceeding_uncompressed_cap() {
    let dir = TempDir::new().unwrap();
    let bomb = dir.path().join("bomb.xlsx");

    let file = File::create(&bomb).unwrap();
    let mut zip = ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    zip.start_file("xl/workbook.xml", options).unwrap();
    zip.write_all(b"<workbook/>").unwrap();
    zip.start_file("xl/worksheets/sheet1.xml", options).unwrap();

    // 65 MiB of zeroes deflates to ~65 KiB on disk but exceeds MAX_ZIP_ENTRY_BYTES (64 MiB).
    let chunk = vec![0_u8; 1024 * 1024];
    let target_mb = (MAX_ZIP_ENTRY_BYTES / (1024 * 1024)) + 1;
    for _ in 0..target_mb {
        zip.write_all(&chunk).unwrap();
    }
    zip.finish().unwrap();

    assert!(
        fs::metadata(&bomb).unwrap().len() < 512 * 1024,
        "test fixture should stay tiny on disk"
    );
    let err = SpreadsheetTableSource::open(&bomb).err().unwrap();
    assert!(
        matches!(err, SourceError::TooLarge { .. }),
        "expected TooLarge for zip bomb, got {err:?}"
    );
}

#[test]
fn rejects_ods_row_repeat_bomb_and_sparse_gap_bomb() {
    let dir = TempDir::new().unwrap();

    let repeat_bomb = br#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content
    xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
    xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0"
    xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0">
  <office:body><office:spreadsheet>
    <table:table table:name="Bomb">
      <table:table-row table:number-rows-repeated="500000">
        <table:table-cell table:number-columns-repeated="50" office:value-type="string"><text:p>x</text:p></table:table-cell>
      </table:table-row>
    </table:table>
  </office:spreadsheet></office:body>
</office:document-content>"#;
    let repeat_path = create_ods_fixture(dir.path(), repeat_bomb, "repeat-bomb.ods");
    assert!(matches!(
        SpreadsheetTableSource::open(&repeat_path),
        Err(SourceError::TooLarge { .. })
    ));

    let gap_bomb = br#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content
    xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
    xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0"
    xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0">
  <office:body><office:spreadsheet>
    <table:table table:name="GapBomb">
      <table:table-row>
        <table:table-cell table:number-columns-repeated="20" office:value-type="string"><text:p>head</text:p></table:table-cell>
      </table:table-row>
      <table:table-row table:number-rows-repeated="200000"><table:table-cell/></table:table-row>
      <table:table-row>
        <table:table-cell office:value-type="string"><text:p>tail</text:p></table:table-cell>
      </table:table-row>
    </table:table>
  </office:spreadsheet></office:body>
</office:document-content>"#;
    let gap_path = create_ods_fixture(dir.path(), gap_bomb, "gap-bomb.ods");
    assert!(matches!(
        SpreadsheetTableSource::open(&gap_path),
        Err(SourceError::TooLarge { .. })
    ));
}

#[test]
fn xlsx_sparse_dimension_bomb_streams_safely_and_truncates_oversized_text() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("sparse.xlsx");
    let huge_text = "é".repeat(40_000); // 80,000 UTF-8 bytes (> 64 KiB cap)
    let wb = br#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"
          xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets><sheet name="Sparse" sheetId="1" r:id="rId1"/></sheets>
</workbook>"#;
    let wb_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
</Relationships>"#;
    let sheet1 = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <dimension ref="A1:XFD1048576"/>
  <sheetData>
    <row r="1"><c r="A1" t="inlineStr"><is><t>ColA</t></is></c></row>
    <row r="2"><c r="A2" t="inlineStr"><is><t>{huge_text}</t></is></c></row>
    <row r="500000"><c r="A500000" t="inlineStr"><is><t>past-cap</t></is></c></row>
  </sheetData>
</worksheet>"#
    );
    write_zip(
        &path,
        &[
            (
                "[Content_Types].xml",
                XLSX_CONTENT_TYPES,
                CompressionMethod::Deflated,
            ),
            ("_rels/.rels", XLSX_RELS, CompressionMethod::Deflated),
            ("xl/workbook.xml", wb, CompressionMethod::Deflated),
            (
                "xl/_rels/workbook.xml.rels",
                wb_rels,
                CompressionMethod::Deflated,
            ),
            (
                "xl/worksheets/sheet1.xml",
                sheet1.as_bytes(),
                CompressionMethod::Deflated,
            ),
        ],
    );

    let mut source = SpreadsheetTableSource::open(&path).unwrap();
    let page = source.read_page("Sparse", 0, 10).unwrap();
    assert_eq!(page.columns, vec!["ColA"]);
    assert!(
        page.is_cut,
        "row past MAX_SPREADSHEET_ROWS should set is_cut"
    );
    assert_eq!(page.rows.len(), 1);
    assert!(page.rows[0][0].contains("80000 bytes"));
    assert!(page.rows[0][0].len() < 66 * 1024);
}
