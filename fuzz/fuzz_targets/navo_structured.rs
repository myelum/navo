#![no_main]

use std::io::Write;

use libfuzzer_sys::fuzz_target;
use navo_structured::json::{parse_json, parse_jsonc};
use navo_structured::markdown;
use navo_structured::table::{SpreadsheetTableSource, parse_table, sniff};
use navo_structured::xml::parse_xml;
use navo_structured::yaml::parse_yaml;

fn fuzz_spreadsheet(data: &[u8]) {
    if !data.starts_with(b"PK\x03\x04") && !data.starts_with(b"PK\x05\x06") {
        return;
    }
    let Ok(mut tmp) = tempfile::NamedTempFile::new() else {
        return;
    };
    if tmp.write_all(data).is_err() || tmp.flush().is_err() {
        return;
    }
    if let Ok(mut source) = SpreadsheetTableSource::open(tmp.path())
        && let Some(sheet) = source.sheets().first().map(|info| info.name.clone())
    {
        let _ = source.read_page(&sheet, 0, 16);
    }
}

fuzz_target!(|data: &[u8]| {
    let _ = parse_json(data);
    let _ = parse_jsonc(data);
    let _ = parse_yaml(data);
    let _ = parse_xml(data);
    let dialect = sniff(data);
    let _ = parse_table(data, dialect);
    if let Ok(text) = std::str::from_utf8(data) {
        let _ = markdown::parse(text);
    }
    fuzz_spreadsheet(data);
});
