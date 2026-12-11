use std::fs::{self, File};
use std::io::{Cursor, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use tempfile::TempDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use super::guard::{CappedArchiveReader, ReadBudget};
use super::{SourceError, SpreadsheetFormat, SpreadsheetTableSource};

const XLSX_CONTENT_TYPES: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
  <Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/>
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
  </sheets>
</workbook>"#;

const XLSX_WB_RELS: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings.xml"/>
</Relationships>"#;

const XLSX_SHARED_STRINGS: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="2" uniqueCount="2">
  <si><t>ColA</t></si>
  <si><t>Val1</t></si>
</sst>"#;

const XLSX_SHEET1: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <sheetData>
    <row r="1"><c r="A1" t="s"><v>0</v></c></row>
    <row r="2"><c r="A2" t="s"><v>1</v></c></row>
  </sheetData>
</worksheet>"#;

const ODS_MANIFEST: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0">
  <manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.spreadsheet"/>
  <manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/>
</manifest:manifest>"#;

fn write_zip_bytes(entries: &[(&str, &[u8], CompressionMethod)]) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zip = ZipWriter::new(&mut cursor);
        for (name, content, method) in entries {
            let options = SimpleFileOptions::default().compression_method(*method);
            zip.start_file(*name, options).unwrap();
            zip.write_all(content).unwrap();
        }
        zip.finish().unwrap();
    }
    cursor.into_inner()
}

struct ZipHeaderLayout {
    sig: [u8; 4],
    fixed_len: usize,
    name_len_off: usize,
    size_off: usize,
}

const CD_HEADER: ZipHeaderLayout = ZipHeaderLayout {
    sig: *b"PK\x01\x02",
    fixed_len: 46,
    name_len_off: 28,
    size_off: 24,
};

const LOCAL_HEADER: ZipHeaderLayout = ZipHeaderLayout {
    sig: *b"PK\x03\x04",
    fixed_len: 30,
    name_len_off: 26,
    size_off: 22,
};

fn patch_zip_headers(
    archive: &mut [u8],
    layout: &ZipHeaderLayout,
    target: &[u8],
    forged: [u8; 4],
) -> usize {
    let mut patched = 0_usize;
    let mut pos = 0_usize;
    while pos + layout.fixed_len <= archive.len() {
        if archive[pos..pos + 4] == layout.sig {
            let name_len = u16::from_le_bytes([
                archive[pos + layout.name_len_off],
                archive[pos + layout.name_len_off + 1],
            ]) as usize;
            let name_end = pos + layout.fixed_len + name_len;
            if name_end <= archive.len() && &archive[pos + layout.fixed_len..name_end] == target {
                archive[pos + layout.size_off..pos + layout.size_off + 4].copy_from_slice(&forged);
                patched += 1;
            }
        }
        pos += 1;
    }
    patched
}

/// Patches the 32-bit `uncompressed_size` field in the central directory (and optionally the
/// matching local file header) for `target_name` to simulate a forged-header zip bomb.
fn patch_zip_uncompressed_size(
    archive: &mut [u8],
    target_name: &str,
    forged_size: u32,
    patch_local: bool,
) -> (usize, usize) {
    let target = target_name.as_bytes();
    let forged = forged_size.to_le_bytes();
    let cd_patched = patch_zip_headers(archive, &CD_HEADER, target, forged);
    let local_patched = if patch_local {
        patch_zip_headers(archive, &LOCAL_HEADER, target, forged)
    } else {
        0
    };
    (cd_patched, local_patched)
}

fn write_file(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, bytes).unwrap();
    path
}

#[test]
fn forged_central_directory_only_zip_bomb_is_rejected_on_open() {
    let dir = TempDir::new().unwrap();
    let bomb_xml = vec![b' '; 2 * 1024 * 1024];
    let mut bytes = write_zip_bytes(&[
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
        (
            "xl/worksheets/sheet1.xml",
            &bomb_xml,
            CompressionMethod::Deflated,
        ),
    ]);
    let (cd, local) =
        patch_zip_uncompressed_size(&mut bytes, "xl/worksheets/sheet1.xml", 64, false);
    assert_eq!((cd, local), (1, 0));

    let path = write_file(dir.path(), "forged_cd_only.xlsx", &bytes);
    let err = SpreadsheetTableSource::open(&path).err().unwrap();
    assert!(
        matches!(err, SourceError::TooLarge { .. }),
        "expected TooLarge for CD-vs-local uncompressed size forgery, got {err:?}"
    );
}

#[test]
fn forged_cd_and_local_header_xlsx_shared_strings_bomb_is_rejected_on_open() {
    let dir = TempDir::new().unwrap();
    let mut bomb_sst = Vec::with_capacity(2 * 1024 * 1024 + 128);
    bomb_sst.extend_from_slice(
        br#"<?xml version="1.0" encoding="UTF-8"?><sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">"#,
    );
    bomb_sst.resize(2 * 1024 * 1024, b' ');
    bomb_sst.extend_from_slice(b"</sst>");

    let mut bytes = write_zip_bytes(&[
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
            &bomb_sst,
            CompressionMethod::Deflated,
        ),
        (
            "xl/worksheets/sheet1.xml",
            XLSX_SHEET1,
            CompressionMethod::Deflated,
        ),
    ]);
    let (cd, local) = patch_zip_uncompressed_size(&mut bytes, "xl/sharedStrings.xml", 128, true);
    assert_eq!((cd, local), (1, 1));

    let path = write_file(dir.path(), "forged_sst.xlsx", &bytes);
    let err = SpreadsheetTableSource::open(&path).err().unwrap();
    assert!(
        matches!(err, SourceError::TooLarge { .. }),
        "expected TooLarge when sharedStrings inflates past forged header, got {err:?}"
    );
}

#[test]
fn forged_cd_and_local_header_xlsx_worksheet_bomb_is_rejected_on_read() {
    let dir = TempDir::new().unwrap();
    let mut bomb_sheet = Vec::with_capacity(2 * 1024 * 1024 + 256);
    bomb_sheet.extend_from_slice(
        br#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>"#,
    );
    bomb_sheet.resize(2 * 1024 * 1024, b' ');
    bomb_sheet.extend_from_slice(b"</sheetData></worksheet>");

    let mut bytes = write_zip_bytes(&[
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
        (
            "xl/worksheets/sheet1.xml",
            &bomb_sheet,
            CompressionMethod::Deflated,
        ),
    ]);
    let (cd, local) =
        patch_zip_uncompressed_size(&mut bytes, "xl/worksheets/sheet1.xml", 128, true);
    assert_eq!((cd, local), (1, 1));

    let path = write_file(dir.path(), "forged_sheet.xlsx", &bytes);
    let result =
        SpreadsheetTableSource::open(&path).and_then(|mut src| src.read_page("Sales", 0, 10));
    let err = result.err().unwrap();
    assert!(
        matches!(err, SourceError::TooLarge { .. }),
        "expected TooLarge when worksheet inflates past forged header, got {err:?}"
    );
}

#[test]
fn forged_cd_and_local_header_ods_content_bomb_is_rejected_on_open() {
    let dir = TempDir::new().unwrap();
    let mut bomb_content = Vec::with_capacity(2 * 1024 * 1024 + 256);
    bomb_content.extend_from_slice(
        br#"<?xml version="1.0" encoding="UTF-8"?><office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0"><office:body><office:spreadsheet>"#,
    );
    bomb_content.resize(2 * 1024 * 1024, b' ');
    bomb_content
        .extend_from_slice(b"</office:spreadsheet></office:body></office:document-content>");

    let mut bytes = write_zip_bytes(&[
        (
            "mimetype",
            b"application/vnd.oasis.opendocument.spreadsheet",
            CompressionMethod::Stored,
        ),
        (
            "META-INF/manifest.xml",
            ODS_MANIFEST,
            CompressionMethod::Deflated,
        ),
        ("content.xml", &bomb_content, CompressionMethod::Deflated),
    ]);
    let (cd, local) = patch_zip_uncompressed_size(&mut bytes, "content.xml", 128, true);
    assert_eq!((cd, local), (1, 1));

    let path = write_file(dir.path(), "forged_content.ods", &bytes);
    let err = SpreadsheetTableSource::open(&path).err().unwrap();
    assert!(
        matches!(err, SourceError::TooLarge { .. }),
        "expected TooLarge when ODS content.xml inflates past forged header, got {err:?}"
    );
}

#[test]
fn rejects_excessive_compression_ratio_on_large_entry_without_inflating() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("ratio_bomb.xlsx");
    let file = File::create(&path).unwrap();
    let mut zip = ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    zip.start_file("xl/workbook.xml", options).unwrap();
    zip.write_all(XLSX_WB).unwrap();
    zip.start_file("xl/worksheets/sheet1.xml", options).unwrap();
    // 8 MiB of zeroes deflates to ~8 KiB (~1000:1 > MAX_ZIP_COMPRESSION_RATIO=500) while staying
    // below MAX_ZIP_ENTRY_BYTES (64 MiB).
    let chunk = vec![0_u8; 1024 * 1024];
    for _ in 0..8 {
        zip.write_all(&chunk).unwrap();
    }
    zip.finish().unwrap();

    let err = SpreadsheetTableSource::open(&path).err().unwrap();
    assert!(
        matches!(err, SourceError::TooLarge { .. }),
        "expected TooLarge for >500:1 ratio bomb, got {err:?}"
    );
}

#[test]
fn capped_archive_reader_pins_max_len_and_enforces_read_budget() {
    let backing = b"0123456789APPENDED_AFTER_OPEN".to_vec();
    let budget = ReadBudget::new(8);
    let mut reader = CappedArchiveReader::new(Cursor::new(backing), 10, budget.clone());

    assert_eq!(reader.seek(SeekFrom::End(0)).unwrap(), 10);
    assert_eq!(reader.seek(SeekFrom::Start(0)).unwrap(), 0);
    assert!(reader.seek(SeekFrom::Start(11)).is_err());

    let mut buf = [0_u8; 6];
    assert_eq!(reader.read(&mut buf).unwrap(), 6);
    assert_eq!(&buf, b"012345");
    // Remaining budget is 2 bytes; reading 4 more bytes trips the budget.
    let mut tail = [0_u8; 4];
    let err = reader.read(&mut tail).unwrap_err();
    assert!(err.to_string().contains("byte budget"));

    // Resetting the budget allows reading up to max_len, never past it into appended bytes.
    budget.reset(64);
    assert_eq!(reader.seek(SeekFrom::Start(6)).unwrap(), 6);
    let mut rest = Vec::new();
    reader.read_to_end(&mut rest).unwrap();
    assert_eq!(rest, b"6789");
}

#[test]
fn single_pass_xlsx_and_ods_support_repeated_paging_and_budget_resets() {
    let dir = TempDir::new().unwrap();
    let xlsx_bytes = write_zip_bytes(&[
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
        (
            "xl/worksheets/sheet1.xml",
            XLSX_SHEET1,
            CompressionMethod::Deflated,
        ),
    ]);
    let xlsx = write_file(dir.path(), "paging.xlsx", &xlsx_bytes);
    let mut source = SpreadsheetTableSource::open(&xlsx).unwrap();
    assert_eq!(source.format(), SpreadsheetFormat::Xlsx);
    for _ in 0..8 {
        let page = source.read_page("Sales", 0, 10).unwrap();
        assert_eq!(page.columns, vec!["ColA"]);
        assert_eq!(page.rows, vec![vec!["Val1"]]);
    }
}

fn write_ods(dir: &Path, name: &str, content_xml: &str) -> PathBuf {
    let bytes = write_zip_bytes(&[
        (
            "mimetype",
            b"application/vnd.oasis.opendocument.spreadsheet",
            CompressionMethod::Stored,
        ),
        (
            "content.xml",
            content_xml.as_bytes(),
            CompressionMethod::Deflated,
        ),
    ]);
    write_file(dir, name, &bytes)
}

#[test]
fn ods_guard_rejects_value_and_formula_repeat_bombs_without_value_type() {
    let dir = TempDir::new().unwrap();
    let payload = "A".repeat(4_096);
    let string_attr_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0">
  <office:body><office:spreadsheet><table:table table:name="S">
    <table:table-row table:number-rows-repeated="6000">
      <table:table-cell table:number-columns-repeated="16384" office:string-value="{payload}"/>
    </table:table-row>
  </table:table></office:spreadsheet></office:body>
</office:document-content>"#
    );
    let err =
        SpreadsheetTableSource::open(write_ods(dir.path(), "attr_bomb.ods", &string_attr_xml))
            .err()
            .expect("expected TooLarge for string-value repeat bomb");
    assert!(matches!(err, SourceError::TooLarge { .. }), "{err:?}");

    let formula_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0">
  <office:body><office:spreadsheet><table:table table:name="S">
    <table:table-row table:number-rows-repeated="1000">
      <table:table-cell table:number-columns-repeated="4096" table:formula="=1+1"/>
    </table:table-row>
  </table:table></office:spreadsheet></office:body>
</office:document-content>"#;
    let err = SpreadsheetTableSource::open(write_ods(dir.path(), "formula_bomb.ods", formula_xml))
        .err()
        .expect("expected TooLarge for formula repeat bomb");
    assert!(matches!(err, SourceError::TooLarge { .. }), "{err:?}");
}

#[test]
fn ods_guard_rejects_wide_16384_col_string_cloning_bomb() {
    let dir = TempDir::new().unwrap();
    let payload = "X".repeat(16_384);
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0">
  <office:body><office:spreadsheet><table:table table:name="S">
    <table:table-row table:number-rows-repeated="488">
      <table:table-cell table:number-columns-repeated="16384" office:value-type="string"><text:p>{payload}</text:p></table:table-cell>
    </table:table-row>
  </table:table></office:spreadsheet></office:body>
</office:document-content>"#
    );
    let err = SpreadsheetTableSource::open(write_ods(dir.path(), "wide_string_bomb.ods", &xml))
        .err()
        .expect("expected TooLarge for wide string cloning bomb");
    assert!(matches!(err, SourceError::TooLarge { .. }), "{err:?}");
}

#[test]
fn ods_guard_rejects_payload_cap_under_cell_limit_entities_and_space_runs() {
    let dir = TempDir::new().unwrap();

    // Single row (16,384 cells << 2M cell limit) whose cloned string exceeds 64 MiB payload cap.
    let big_str = "S".repeat(8_192);
    let payload_only_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0">
  <office:body><office:spreadsheet><table:table table:name="S">
    <table:table-row>
      <table:table-cell table:number-columns-repeated="16384" office:value-type="string"><text:p>{big_str}</text:p></table:table-cell>
    </table:table-row>
  </table:table></office:spreadsheet></office:body>
</office:document-content>"#
    );
    let err =
        SpreadsheetTableSource::open(write_ods(dir.path(), "payload_only.ods", &payload_only_xml))
            .err()
            .expect("expected TooLarge for single-row payload bomb");
    assert!(
        matches!(err, SourceError::TooLarge { ref detail, .. } if detail.contains("payload exceeds")),
        "{err:?}"
    );

    // Space-run <text:s text:c="..."/> (both plain and entity-encoded attribute) in a single cell.
    for (name, count_attr) in [
        ("space_run.ods", "2147483647"),
        ("space_run_entity.ods", "&#52;000000000"),
    ] {
        let space_xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0">
  <office:body><office:spreadsheet><table:table table:name="S">
    <table:table-row>
      <table:table-cell office:value-type="string"><text:p><text:s text:c="{count_attr}"/></text:p></table:table-cell>
    </table:table-row>
  </table:table></office:spreadsheet></office:body>
</office:document-content>"#
        );
        let err = SpreadsheetTableSource::open(write_ods(dir.path(), name, &space_xml))
            .err()
            .expect("expected TooLarge for text:s space-run bomb");
        assert!(
            matches!(err, SourceError::TooLarge { ref detail, .. } if detail.contains("payload exceeds")),
            "{name}: {err:?}"
        );
    }

    // Event::GeneralRef entity expansion bomb under the 2M cell cap.
    let entities = "&lt;".repeat(2_048);
    let entity_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0">
  <office:body><office:spreadsheet><table:table table:name="S">
    <table:table-row>
      <table:table-cell table:number-columns-repeated="16384" office:value-type="string"><text:p>{entities}</text:p></table:table-cell>
    </table:table-row>
  </table:table></office:spreadsheet></office:body>
</office:document-content>"#
    );
    let err = SpreadsheetTableSource::open(write_ods(dir.path(), "entity_bomb.ods", &entity_xml))
        .err()
        .expect("expected TooLarge for GeneralRef entity bomb");
    assert!(
        matches!(err, SourceError::TooLarge { ref detail, .. } if detail.contains("payload exceeds")),
        "{err:?}"
    );
}

#[test]
fn ods_guard_rejects_duplicate_attrs_bounding_box_widening_and_zero_row_repeat_bombs() {
    let dir = TempDir::new().unwrap();

    // Duplicate table:formula attribute must fail closed instead of dropping the second attr.
    let dup_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0">
  <office:body><office:spreadsheet><table:table table:name="S">
    <table:table-row>
      <table:table-cell table:formula="=1" table:formula="=2"/>
    </table:table-row>
  </table:table></office:spreadsheet></office:body>
</office:document-content>"#;
    let err = SpreadsheetTableSource::open(write_ods(dir.path(), "dup_attr.ods", dup_xml))
        .err()
        .expect("expected Spreadsheet error for duplicate attribute");
    assert!(matches!(err, SourceError::Spreadsheet { .. }), "{err:?}");

    // Narrow rows followed by one wide row expand the table bounding box (6101 * 16384 > 2M).
    let widen_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0">
  <office:body><office:spreadsheet><table:table table:name="S">
    <table:table-row table:number-rows-repeated="6100">
      <table:table-cell office:value="1"/>
    </table:table-row>
    <table:table-row>
      <table:table-cell table:number-columns-repeated="16383"/>
      <table:table-cell office:value="1"/>
    </table:table-row>
  </table:table></office:spreadsheet></office:body>
</office:document-content>"#;
    let err = SpreadsheetTableSource::open(write_ods(dir.path(), "bbox_widen.ods", widen_xml))
        .err()
        .expect("expected TooLarge for narrow-then-wide bounding box");
    assert!(matches!(err, SourceError::TooLarge { .. }), "{err:?}");

    // Zero row repeat still materializes one row of cloned cells inside calamine::read_row.
    let big_str = "Z".repeat(8_192);
    let zero_repeat_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0">
  <office:body><office:spreadsheet><table:table table:name="S">
    <table:table-row table:number-rows-repeated="0">
      <table:table-cell table:number-columns-repeated="16384" office:value-type="string"><text:p>{big_str}</text:p></table:table-cell>
    </table:table-row>
  </table:table></office:spreadsheet></office:body>
</office:document-content>"#
    );
    let err =
        SpreadsheetTableSource::open(write_ods(dir.path(), "zero_repeat.ods", &zero_repeat_xml))
            .err()
            .expect("expected TooLarge for zero-repeat payload bomb");
    assert!(
        matches!(err, SourceError::TooLarge { ref detail, .. } if detail.contains("payload exceeds")),
        "{err:?}"
    );
}
