use std::fmt::Write as _;

use gpui_kit::TestAppContext;

use super::structured::open_named;
use super::{Setup, redraw, text_of, visible};
use crate::window_view::tests::{press, settle};

const SAMPLE_CSV: &[u8] = b"name,qty,empty\nPear,10,\nApple,9,\nFig,100,\nPear,,\n";

#[gpui_kit::test]
fn column_stats_footer_updates_across_text_numeric_and_null_columns(cx: &mut TestAppContext) {
    let (window, view, _) = open_named(cx, "sample.csv", Setup::new(SAMPLE_CSV.to_vec()));

    assert_eq!(text_of(cx, window, "table-stat-count"), "Count: 4");
    assert_eq!(text_of(cx, window, "table-stat-nulls"), "Nulls: 0");
    assert_eq!(text_of(cx, window, "table-stat-distinct"), "Distinct: 3");
    assert_eq!(text_of(cx, window, "table-stat-min"), "Min: Apple");
    assert_eq!(text_of(cx, window, "table-stat-max"), "Max: Pear");
    assert!(!visible(cx, window, "table-stat-sampled"));

    press(cx, window, &view, "right");
    assert_eq!(text_of(cx, window, "table-stat-count"), "Count: 3");
    assert_eq!(text_of(cx, window, "table-stat-nulls"), "Nulls: 1");
    assert_eq!(text_of(cx, window, "table-stat-distinct"), "Distinct: 3");
    assert_eq!(text_of(cx, window, "table-stat-min"), "Min: 9");
    assert_eq!(text_of(cx, window, "table-stat-max"), "Max: 100");

    press(cx, window, &view, "right");
    assert_eq!(text_of(cx, window, "table-stat-count"), "Count: 0");
    assert_eq!(text_of(cx, window, "table-stat-nulls"), "Nulls: 4");
    assert_eq!(text_of(cx, window, "table-stat-distinct"), "Distinct: 0");
    assert_eq!(text_of(cx, window, "table-stat-min"), "Min: —");
    assert_eq!(text_of(cx, window, "table-stat-max"), "Max: —");
}

#[gpui_kit::test]
fn column_stats_footer_computes_large_memory_table_in_background(cx: &mut TestAppContext) {
    let mut csv = String::from("id,bucket\n");
    for row in 1..=5_000_usize {
        let _ = writeln!(csv, "{row},b{}", row % 5);
    }
    let (window, view, _) = open_named(cx, "many.csv", Setup::new(csv.into_bytes()));
    settle(cx, &view);
    redraw(cx, window);

    assert_eq!(text_of(cx, window, "table-stat-count"), "Count: 5,000");
    assert_eq!(text_of(cx, window, "table-stat-nulls"), "Nulls: 0");
    assert_eq!(
        text_of(cx, window, "table-stat-distinct"),
        "Distinct: 5,000"
    );
    assert_eq!(text_of(cx, window, "table-stat-min"), "Min: 1");
    assert_eq!(text_of(cx, window, "table-stat-max"), "Max: 5000");

    press(cx, window, &view, "right");
    settle(cx, &view);
    redraw(cx, window);

    assert_eq!(text_of(cx, window, "table-stat-count"), "Count: 5,000");
    assert_eq!(text_of(cx, window, "table-stat-distinct"), "Distinct: 5");
    assert_eq!(text_of(cx, window, "table-stat-min"), "Min: b0");
    assert_eq!(text_of(cx, window, "table-stat-max"), "Max: b4");
}

#[gpui_kit::test]
fn column_stats_footer_on_indexed_csv_reports_loaded_rows(cx: &mut TestAppContext) {
    let setup = Setup {
        len: Some(navo_structured::SMALL_LIMIT + 1),
        ..Setup::new(SAMPLE_CSV.to_vec())
    };
    let (window, view, _) = open_named(cx, "big.csv", setup);
    settle(cx, &view);
    redraw(cx, window);

    assert!(visible(cx, window, "table-stat-sampled"));
    assert_eq!(text_of(cx, window, "table-stat-count"), "Count: 4");
    assert_eq!(text_of(cx, window, "table-stat-distinct"), "Distinct: 3");

    press(cx, window, &view, "right");
    assert_eq!(text_of(cx, window, "table-stat-count"), "Count: 3");
    assert_eq!(text_of(cx, window, "table-stat-nulls"), "Nulls: 1");
    assert_eq!(text_of(cx, window, "table-stat-min"), "Min: 9");
    assert_eq!(text_of(cx, window, "table-stat-max"), "Max: 100");
}
