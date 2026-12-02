use std::cmp::Ordering;
use std::fmt::Write as _;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use super::sort::parsed_cells;
use super::{
    Dialect, MAX_COLUMNS, ROWS_BYTES, RecordIndex, STRIDE, SortMemo, Table, column_name,
    column_widths, index_records, parse_table, read_rows, sniff,
};
use crate::Watch;

#[test]
fn sniffing_finds_comma_semicolon_tab_and_pipe_with_a_header() {
    for delimiter in [',', ';', '\t', '|'] {
        let text = format!(
            "city{d}people{d}area\nCluj{d}286598{d}179.5\nIasi{d}271692{d}93.9\nBrasov{d}237589{d}267.3\n",
            d = delimiter
        );
        let dialect = sniff(text.as_bytes());
        assert_eq!(dialect.delimiter, delimiter as u8, "{delimiter:?}");
        assert!(dialect.has_header, "{delimiter:?}");
    }
}

#[test]
fn quoted_fields_keep_delimiters_and_newlines() {
    let text = "name;note\n\"Smith; J\";\"line one\nline two\"\nDoe;plain\nPopa;\"a \"\"b\"\"\"\n";
    let dialect = sniff(text.as_bytes());
    assert_eq!(
        dialect,
        Dialect {
            delimiter: b';',
            has_header: true
        }
    );
    let table = parse_table(text.as_bytes(), dialect).unwrap();
    assert_eq!(table.header, ["name", "note"]);
    assert_eq!(table.rows.len(), 3);
    assert_eq!(table.rows[0], ["Smith; J", "line one\nline two"]);
    assert_eq!(table.rows[2][1], "a \"b\"");
}

#[test]
fn a_numeric_first_row_is_data_and_columns_get_letters() {
    let dialect = sniff(b"1,2,3\n4,5,6\n7,8,9\n");
    assert!(!dialect.has_header);
    let table = parse_table(b"1,2,3\n4,5\n", dialect).unwrap();
    assert_eq!(table.header, ["A", "B", "C"]);
    assert_eq!(table.rows.len(), 2);
    assert_eq!(column_name(26), "AA");
}

fn table_from(rows: Vec<Vec<String>>) -> Arc<Table> {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    Arc::new(Table {
        header: (0..columns).map(column_name).collect(),
        rows,
        nulls: Vec::new(),
        columns,
        widest: columns,
    })
}

fn table_of<const C: usize>(rows: &[[&str; C]]) -> Arc<Table> {
    table_from(
        rows.iter()
            .map(|row| row.iter().map(|cell| (*cell).to_owned()).collect())
            .collect(),
    )
}

fn legacy_cell(rows: &[Vec<String>], row: usize, column: usize) -> &str {
    rows.get(row)
        .and_then(|cells| cells.get(column))
        .map_or("", |cell| cell.trim())
}

fn legacy_is_numeric_column(rows: &[Vec<String>], column: usize) -> bool {
    let mut cells = (0..rows.len())
        .map(|row| legacy_cell(rows, row, column))
        .filter(|cell| !cell.is_empty())
        .peekable();
    cells.peek().is_some() && cells.all(super::sniff::is_number)
}

fn legacy_order<T>(mut keyed: Vec<(T, u32)>, compare: impl Fn(&T, &T) -> Ordering) -> Vec<u32> {
    keyed.sort_by(|(left, _), (right, _)| compare(left, right));
    keyed.into_iter().map(|(_, row)| row).collect()
}

fn legacy_sort_order(rows: &[Vec<String>], column: usize, descending: bool) -> Vec<u32> {
    let direction = |ordering: Ordering| {
        if descending {
            ordering.reverse()
        } else {
            ordering
        }
    };
    let ids = || (0..rows.len()).filter_map(|row| u32::try_from(row).ok().map(|id| (row, id)));
    if legacy_is_numeric_column(rows, column) {
        let keyed = ids()
            .map(|(row, id)| (legacy_cell(rows, row, column).parse::<f64>().ok(), id))
            .collect();
        return legacy_order(keyed, |left, right| match (left, right) {
            (Some(left), Some(right)) => direction(left.total_cmp(right)),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        });
    }
    let keyed = ids()
        .map(|(row, id)| (legacy_cell(rows, row, column).to_lowercase(), id))
        .collect();
    legacy_order(keyed, |left: &String, right: &String| {
        match (left.is_empty(), right.is_empty()) {
            (false, true) => Ordering::Less,
            (true, false) => Ordering::Greater,
            _ => direction(left.cmp(right)),
        }
    })
}

fn assert_matches_legacy(table: &Arc<Table>, columns: usize) {
    let mut memo = SortMemo::default();
    for column in 0..columns {
        for descending in [false, true] {
            assert_eq!(
                memo.sort_order(table, column, descending),
                legacy_sort_order(&table.rows, column, descending),
                "column {column} descending {descending}"
            );
        }
    }
}

const NUMERIC: [[&str; 2]; 8] = [
    ["10", "beta"],
    ["9", "Alpha"],
    ["", "gamma"],
    ["100", "alpha2"],
    ["-3.5", ""],
    ["1e2", "Zed"],
    ["007", "émile"],
    ["10", "alpha"],
];

const MIXED: [[&str; 2]; 5] = [
    ["10", "b"],
    ["n/a", "A"],
    ["", "a"],
    ["100", ""],
    ["2", "B"],
];

const TEXT: [[&str; 2]; 7] = [
    ["B", "x"],
    ["a", "X"],
    ["", ""],
    ["A", "y"],
    ["İ", "Y"],
    ["ß", ""],
    ["i", "z"],
];

const ODD: [[&str; 2]; 5] = [
    ["NaN", "inf"],
    ["-inf", "1e309"],
    ["", "nan"],
    ["2", "-0"],
    ["1,5", "0"],
];

const SPACED: [[&str; 1]; 5] = [[" 2 "], ["-0"], ["+0"], [".5"], ["5."]];

#[test]
fn sorting_matches_the_old_order_for_numeric_mixed_text_and_empty_cells() {
    assert_matches_legacy(&table_of(&NUMERIC), 2);
    assert_matches_legacy(&table_of(&MIXED), 2);
    assert_matches_legacy(&table_of(&TEXT), 2);
    assert_matches_legacy(&table_of(&ODD), 2);
    assert_matches_legacy(&table_of(&SPACED), 1);
    assert_matches_legacy(&table_from(Vec::new()), 1);
    let ragged = table_from(vec![
        vec!["2".to_owned()],
        vec!["1".to_owned(), "x".to_owned()],
        vec!["".to_owned()],
        vec!["3".to_owned(), "y".to_owned(), "z".to_owned()],
    ]);
    assert_matches_legacy(&ragged, 3);
}

#[test]
fn a_column_is_parsed_once_and_a_second_sort_parses_nothing() {
    let numeric = table_of(&NUMERIC);
    let mut memo = SortMemo::default();
    let parsed = parsed_cells();
    let order = memo.sort_order(&numeric, 0, false);
    assert_eq!(order, [4, 6, 1, 0, 7, 3, 5, 2]);
    assert_eq!(
        parsed_cells() - parsed,
        7,
        "each non-empty cell is parsed once"
    );
    let parsed = parsed_cells();
    let handle = Arc::clone(&numeric);
    let reversed = memo.sort_order(&handle, 0, true);
    assert_eq!(parsed_cells(), parsed, "the second sort reuses the keys");
    assert_eq!(reversed, [3, 5, 0, 7, 1, 6, 4, 2]);

    let text = table_of(&TEXT);
    let mut memo = SortMemo::default();
    let _ = memo.sort_order(&text, 1, false);
    let parsed = parsed_cells();
    let _ = memo.sort_order(&text, 1, true);
    assert_eq!(
        parsed_cells(),
        parsed,
        "the second text sort reuses the keys"
    );
}

#[test]
fn a_reloaded_table_drops_the_cached_keys() {
    let first = table_of(&[["2"], ["1"]]);
    let mut memo = SortMemo::default();
    assert_eq!(memo.sort_order(&first, 0, false), [1, 0]);
    let reloaded = table_of(&[["2"], ["3"]]);
    let parsed = parsed_cells();
    assert_eq!(memo.sort_order(&reloaded, 0, false), [0, 1]);
    assert!(
        parsed_cells() > parsed,
        "the reloaded table is parsed again"
    );
}

#[test]
fn the_memo_keeps_only_the_eight_most_recently_sorted_columns() {
    let rows: Vec<Vec<String>> = (0..2)
        .map(|row| {
            (0..9)
                .map(|column| ((row * 9 + column) % 10).to_string())
                .collect()
        })
        .collect();
    let table = table_from(rows);
    let mut memo = SortMemo::default();
    for column in 0..9 {
        let _ = memo.sort_order(&table, column, false);
    }
    let parsed = parsed_cells();
    let _ = memo.sort_order(&table, 1, false);
    assert_eq!(parsed_cells(), parsed, "column 1 is still cached");
    let _ = memo.sort_order(&table, 0, false);
    assert!(
        parsed_cells() > parsed,
        "column 0 was the least recent and is gone"
    );
}

fn large_table(rows: usize, columns: usize) -> Arc<Table> {
    let cell = "x".repeat(2 * 1024 * 1024);
    table_from(
        (0..rows)
            .map(|_| (0..columns).map(|_| cell.clone()).collect())
            .collect(),
    )
}

#[test]
fn the_memo_drops_the_least_recently_sorted_column_when_its_keys_exceed_the_budget() {
    let table = large_table(9, 2);
    let mut memo = SortMemo::default();
    let _ = memo.sort_order(&table, 0, false);
    let parsed = parsed_cells();
    let _ = memo.sort_order(&table, 0, true);
    assert_eq!(
        parsed_cells(),
        parsed,
        "a column under the budget stays cached"
    );
    let _ = memo.sort_order(&table, 1, false);
    let parsed = parsed_cells();
    let _ = memo.sort_order(&table, 0, false);
    assert!(
        parsed_cells() > parsed,
        "the least recently sorted column was evicted by bytes"
    );
}

#[test]
fn a_column_larger_than_the_key_budget_is_sorted_without_caching() {
    let table = large_table(17, 1);
    let mut memo = SortMemo::default();
    let parsed = parsed_cells();
    let _ = memo.sort_order(&table, 0, false);
    assert!(parsed_cells() > parsed);
    let parsed = parsed_cells();
    let _ = memo.sort_order(&table, 0, true);
    assert!(
        parsed_cells() > parsed,
        "keys over the budget are parsed again"
    );
}

#[test]
fn widths_come_from_the_sample_and_are_clamped() {
    let header = vec!["id".to_owned(), "x".to_owned()];
    let rows = vec![vec!["1".to_owned(), "y".repeat(90)]];
    assert_eq!(column_widths(&header, &rows, 2), [4, 40]);
}

#[test]
fn the_record_index_reads_any_rows_on_demand() {
    let mut text = String::from("id,note\n");
    for row in 0..100 {
        if row % 7 == 0 {
            write!(text, "{row},\"multi\nline {row}\"\r\n").unwrap();
        } else {
            writeln!(text, "{row},plain {row}").unwrap();
        }
        if row % 30 == 0 {
            text.push('\n');
        }
    }
    let bytes = text.into_bytes();
    let dialect = sniff(&bytes);
    let table = parse_table(&bytes, dialect).unwrap();
    let mut read = |offset: u64, len: usize| {
        let start = offset as usize;
        Ok(bytes[start..(start + len).min(bytes.len())].to_vec())
    };
    let cancel = AtomicBool::new(false);
    let mut last = 0;
    let mut progress = |done: u64| last = done;
    let mut watch = Watch {
        cancel: &cancel,
        progress: &mut progress,
    };
    let index = index_records(&mut read, bytes.len() as u64, dialect, &mut watch)
        .unwrap()
        .unwrap();
    assert_eq!(last, bytes.len() as u64);
    assert_eq!(index.records, 101);
    assert_eq!(index.starts.len() as u64, 101_u64.div_ceil(STRIDE));
    for (start, end) in [(1, 3), (14, 20), (0, 101), (95, 140), (32, 33)] {
        let rows = read_rows(&mut read, &index, dialect, start..end)
            .unwrap()
            .rows;
        let expected: Vec<Vec<String>> = (start..end.min(101))
            .map(|record| {
                if record == 0 {
                    table.header.clone()
                } else {
                    table.rows[record as usize - 1].clone()
                }
            })
            .collect();
        assert_eq!(rows, expected, "{start}..{end}");
    }
}

fn memory(bytes: &[u8]) -> impl FnMut(u64, usize) -> Result<Vec<u8>, String> + '_ {
    move |offset, len| {
        let start = usize::try_from(offset).unwrap().min(bytes.len());
        Ok(bytes[start..(start + len).min(bytes.len())].to_vec())
    }
}

fn index_of(bytes: &[u8], dialect: Dialect) -> RecordIndex {
    let cancel = AtomicBool::new(false);
    let mut progress = |_: u64| {};
    let mut watch = Watch {
        cancel: &cancel,
        progress: &mut progress,
    };
    index_records(&mut memory(bytes), bytes.len() as u64, dialect, &mut watch)
        .unwrap()
        .unwrap()
}

fn matches_the_parse(text: &str, picks: &[std::ops::Range<u64>]) {
    let bytes = text.as_bytes();
    let dialect = Dialect {
        delimiter: b',',
        has_header: false,
    };
    let table = parse_table(bytes, dialect).unwrap();
    let index = index_of(bytes, dialect);
    assert_eq!(index.records, table.rows.len() as u64);
    for pick in picks {
        let rows = read_rows(&mut memory(bytes), &index, dialect, pick.clone())
            .unwrap()
            .rows;
        let expected = &table.rows[pick.start as usize..pick.end as usize];
        assert_eq!(rows, expected, "{pick:?}");
    }
}

#[test]
fn a_cr_only_file_indexes_every_line_as_a_record() {
    let text: String = (0..50).map(|row| format!("{row},name {row}\r")).collect();
    matches_the_parse(&text, &[0..2, 20..23, 47..50]);
}

#[test]
fn a_stray_quote_inside_a_field_does_not_swallow_the_rest() {
    let text: String = (0..50)
        .map(|row| format!("{row},a 5\" screen,{row}\n"))
        .collect();
    matches_the_parse(&text, &[0..1, 30..33, 49..50]);
}

#[test]
fn a_bom_is_skipped_by_the_index_and_the_rows() {
    matches_the_parse("\u{FEFF}id,name\n1,a\n", &[0..1, 1..2]);
}

#[test]
fn a_single_20_mb_row_is_indexed_and_reading_rows_stays_under_the_byte_cap() {
    let mut bytes = b"a,b\n".to_vec();
    bytes.resize(bytes.len() + 20 * 1024 * 1024, b'x');
    bytes.extend_from_slice(b",y\n1,2\n");
    let dialect = Dialect {
        delimiter: b',',
        has_header: true,
    };
    let index = index_of(&bytes, dialect);
    assert_eq!(index.records, 3);
    let mut largest = 0;
    let mut read = |offset: u64, len: usize| {
        largest = largest.max(len);
        memory(&bytes)(offset, len)
    };
    let slice = read_rows(&mut read, &index, dialect, 0..3).unwrap();
    assert!(largest <= ROWS_BYTES, "{largest}");
    assert!(slice.is_cut);
    assert_eq!(slice.rows[0], ["a", "b"]);
    assert!(slice.rows[1][0].len() <= ROWS_BYTES);
}

#[test]
fn rows_wider_than_4096_columns_are_cut_and_the_true_width_is_kept() {
    let line = vec!["1"; 5000].join(",");
    let text = format!("{line}\n{line}\n");
    let dialect = Dialect {
        delimiter: b',',
        has_header: false,
    };
    let table = parse_table(text.as_bytes(), dialect).unwrap();
    assert_eq!((table.columns, table.widest), (MAX_COLUMNS, 5000));
    assert_eq!(table.header.len(), MAX_COLUMNS);
    assert_eq!(table.rows[0].len(), MAX_COLUMNS);
    let index = index_of(text.as_bytes(), dialect);
    let slice = read_rows(&mut memory(text.as_bytes()), &index, dialect, 0..2).unwrap();
    assert_eq!((slice.rows[0].len(), slice.widest), (MAX_COLUMNS, 5000));
}

#[test]
fn rows_after_an_8_mb_row_in_the_same_stride_are_reachable() {
    let mut bytes = b"a,b\n".to_vec();
    bytes.resize(bytes.len() + 9 * 1024 * 1024, b'x');
    bytes.extend_from_slice(b",y\n1,2\n3,4\n");
    let dialect = Dialect {
        delimiter: b',',
        has_header: true,
    };
    let index = index_of(&bytes, dialect);
    assert_eq!(index.records, 4);
    let after = read_rows(&mut memory(&bytes), &index, dialect, 2..4).unwrap();
    assert_eq!(after.rows, [["1", "2"], ["3", "4"]]);
    assert!(!after.is_cut);
    let all = read_rows(&mut memory(&bytes), &index, dialect, 0..4).unwrap();
    assert!(all.is_cut);
    assert_eq!(
        all.rows.len(),
        2,
        "the first kept rows come back, the huge one clipped"
    );
    assert_eq!(all.rows[0], ["a", "b"]);
}
