//! Headless UI tests for F3 paged log tools: level filter chips and include/exclude regexes.

use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use super::{Setup, label, paged_window, redraw, text_of, visible};
use crate::window_view::NavoWindow;
use crate::window_view::tests::{press, settle, type_in};

const SAMPLE_LOG: &str = "\
2026-12-01T10:00:00.000Z INFO server started port=8080\n\
2026-12-01T10:00:01.250Z DEBUG cache warm keys=42\n\
2026-12-01T10:00:02.500Z WARN slow query duration=420ms\n\
2026-12-01T10:00:03.000Z ERROR disk full path=/data\n\
2026-12-01T10:00:03.100Z TRACE heartbeat ok\n\
2026-12-01T10:00:04.000Z ERROR retry failed path=/data\n";

fn click(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    view: &Entity<NavoWindow>,
    id: &'static str,
) {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    })
    .expect("window");
    settle(cx, view);
    redraw(cx, window);
}

fn visible_rows(cx: &mut TestAppContext, window: AnyWindowHandle) -> Vec<String> {
    redraw(cx, window);
    cx.update_window(window, |_, window, _| {
        (0usize..32)
            .map_while(|row| {
                window
                    .try_find(("paged-row", row))
                    .and_then(|found| found.label().map(str::to_owned))
            })
            .collect()
    })
    .expect("window")
}

#[gpui_kit::test]
fn level_chips_filter_paged_log_rows_and_preserve_original_line_numbers(cx: &mut TestAppContext) {
    let (window, view) = paged_window(cx, Setup::huge(SAMPLE_LOG.as_bytes().to_vec()));
    assert!(!visible(cx, window, "paged-log-bar"));
    click(cx, window, &view, "paged-log-tools");
    assert!(visible(cx, window, "paged-log-bar"));
    assert_eq!(visible_rows(cx, window).len(), 6);

    for chip in [
        "log-level-warn",
        "log-level-info",
        "log-level-debug",
        "log-level-trace",
    ] {
        click(cx, window, &view, chip);
    }
    let rows = visible_rows(cx, window);
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert!(rows[0].contains("ERROR disk full"));
    assert!(rows[1].contains("ERROR retry failed"));
    assert_eq!(label(cx, window, ("paged-line", 0)), "4");
    assert_eq!(label(cx, window, ("paged-line", 1)), "6");
    assert_eq!(text_of(cx, window, "log-filter-count"), "2 lines");

    click(cx, window, &view, "log-filter-clear");
    assert_eq!(visible_rows(cx, window).len(), 6);
    assert_eq!(label(cx, window, ("paged-line", 0)), "1");
}

#[gpui_kit::test]
fn include_and_exclude_regex_filters_combine_and_report_invalid_patterns(cx: &mut TestAppContext) {
    let (window, view) = paged_window(cx, Setup::huge(SAMPLE_LOG.as_bytes().to_vec()));
    click(cx, window, &view, "paged-log-tools");

    click(cx, window, &view, "log-include-input");
    type_in(cx, window, &view, "path=/data|query");
    redraw(cx, window);
    let rows = visible_rows(cx, window);
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert_eq!(text_of(cx, window, "log-filter-count"), "3 lines");

    click(cx, window, &view, "log-exclude-input");
    type_in(cx, window, &view, "retry");
    redraw(cx, window);
    let rows = visible_rows(cx, window);
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert!(rows[0].contains("slow query"));
    assert!(rows[1].contains("disk full"));

    // Escape blurs the input back to the viewer rather than closing the viewer.
    press(cx, window, &view, "escape");
    assert!(visible(cx, window, "paged-log-bar"));

    // Invalid regex reports an alert without panicking.
    click(cx, window, &view, "log-include-input");
    type_in(cx, window, &view, "[unclosed");
    redraw(cx, window);
    assert!(visible(cx, window, "log-filter-error"));

    // Clear resets inputs and removes the error.
    click(cx, window, &view, "log-filter-clear");
    assert!(!visible(cx, window, "log-filter-error"));
    assert_eq!(visible_rows(cx, window).len(), 6);
}

#[gpui_kit::test]
fn filtering_to_zero_matches_shows_the_empty_state_and_scrolling_works_on_large_logs(
    cx: &mut TestAppContext,
) {
    let mut big = String::new();
    for line in 1..=2000 {
        if line % 25 == 0 {
            big.push_str(&format!("2026-12-01T10:00:00Z ERROR burst #{line}\n"));
        } else {
            big.push_str(&format!("2026-12-01T10:00:00Z INFO noise #{line}\n"));
        }
    }
    let (window, view) = paged_window(cx, Setup::huge(big.into_bytes()));
    click(cx, window, &view, "paged-log-tools");
    click(cx, window, &view, "log-include-input");
    type_in(cx, window, &view, "definitely_missing_xyz");
    redraw(cx, window);
    assert!(visible(cx, window, "log-filter-empty"));

    click(cx, window, &view, "log-filter-clear");
    for chip in [
        "log-level-warn",
        "log-level-info",
        "log-level-debug",
        "log-level-trace",
    ] {
        click(cx, window, &view, chip);
    }
    let first_before = label(cx, window, ("paged-line", 0));
    assert_eq!(first_before, "25");
    press(cx, window, &view, "down");
    redraw(cx, window);
    assert_eq!(label(cx, window, ("paged-line", 0)), "50");
    assert_eq!(text_of(cx, window, "log-filter-count"), "80 lines");
}

fn has_delta(cx: &mut TestAppContext, window: AnyWindowHandle, row: usize) -> bool {
    redraw(cx, window);
    cx.update_window(window, |_, window, _| {
        window.try_find(("paged-delta", row)).is_some()
    })
    .expect("window")
}

#[gpui_kit::test]
fn time_delta_column_annotates_visible_rows_and_recomputes_when_filtered(cx: &mut TestAppContext) {
    let (window, view) = paged_window(cx, Setup::huge(SAMPLE_LOG.as_bytes().to_vec()));
    click(cx, window, &view, "paged-log-tools");
    assert!(!has_delta(cx, window, 0));

    click(cx, window, &view, "log-delta-toggle");
    assert_eq!(label(cx, window, ("paged-delta", 0)), "");
    assert_eq!(label(cx, window, ("paged-delta", 1)), "+1.25s");
    assert_eq!(label(cx, window, ("paged-delta", 2)), "+1.25s");
    assert_eq!(label(cx, window, ("paged-delta", 3)), "+500ms");
    assert_eq!(label(cx, window, ("paged-delta", 4)), "+100ms");
    assert_eq!(label(cx, window, ("paged-delta", 5)), "+900ms");

    // Filtering down to ERROR lines recomputes the delta between the two visible ERROR lines (10:00:03 -> 10:00:04).
    for chip in [
        "log-level-warn",
        "log-level-info",
        "log-level-debug",
        "log-level-trace",
    ] {
        click(cx, window, &view, chip);
    }
    assert_eq!(label(cx, window, ("paged-delta", 0)), "");
    assert_eq!(label(cx, window, ("paged-delta", 1)), "+1s");

    // Toggling off hides the delta column again.
    click(cx, window, &view, "log-delta-toggle");
    assert!(!has_delta(cx, window, 0));
}

const SAMPLE_JSONL: &str = "\
{\"msg\":\"started\",\"service\":\"auth\",\"ts\":\"2026-12-01T10:00:00.000Z\",\"level\":\"info\",\"code\":200}\n\
{\"ts\":\"2026-12-01T10:00:00.500Z\",\"level\":\"warn\",\"service\":\"db\",\"msg\":\"slow query\",\"code\":200}\n\
{\"ts\":\"2026-12-01T10:00:02.000Z\",\"level\":\"error\",\"service\":\"auth\",\"msg\":\"token expired\",\"code\":401}\n";

#[gpui_kit::test]
fn jsonl_columns_view_renders_headers_cells_and_combines_with_filters_and_deltas(
    cx: &mut TestAppContext,
) {
    let (window, view) = paged_window(cx, Setup::huge(SAMPLE_JSONL.as_bytes().to_vec()));
    click(cx, window, &view, "paged-log-tools");
    click(cx, window, &view, "log-jsonl-toggle");

    assert!(visible(cx, window, "jsonl-header"));
    assert_eq!(label(cx, window, ("jsonl-col", 0)), "ts");
    assert_eq!(label(cx, window, ("jsonl-col", 1)), "level");
    assert_eq!(label(cx, window, ("jsonl-col", 2)), "service");
    assert_eq!(label(cx, window, ("jsonl-col", 3)), "code");
    assert_eq!(label(cx, window, ("jsonl-col", 4)), "msg");

    // Row 0 cells: ts, level, service, code, msg.
    assert_eq!(
        label(cx, window, ("jsonl-cell", 0)),
        "2026-12-01T10:00:00.000Z"
    );
    assert_eq!(label(cx, window, ("jsonl-cell", 1)), "info");
    assert_eq!(label(cx, window, ("jsonl-cell", 2)), "auth");
    assert_eq!(label(cx, window, ("jsonl-cell", 3)), "200");
    assert_eq!(label(cx, window, ("jsonl-cell", 4)), "started");

    // Enable time delta alongside JSONL columns.
    click(cx, window, &view, "log-delta-toggle");
    assert_eq!(label(cx, window, ("paged-delta", 1)), "+500ms");
    assert_eq!(label(cx, window, ("paged-delta", 2)), "+1.50s");

    // Filter to ERROR only while in JSONL columns mode.
    for chip in [
        "log-level-warn",
        "log-level-info",
        "log-level-debug",
        "log-level-trace",
    ] {
        click(cx, window, &view, chip);
    }
    assert_eq!(label(cx, window, ("paged-line", 0)), "3");
    assert_eq!(label(cx, window, ("jsonl-cell", 1)), "error");
    assert_eq!(label(cx, window, ("jsonl-cell", 4)), "token expired");

    // Toggling off hides the JSONL header cleanly.
    click(cx, window, &view, "log-jsonl-toggle");
    assert!(!visible(cx, window, "jsonl-header"));
}

#[gpui_kit::test]
fn jsonl_columns_on_non_json_log_shows_calm_notice_and_keeps_raw_rows(cx: &mut TestAppContext) {
    let (window, view) = paged_window(cx, Setup::huge(SAMPLE_LOG.as_bytes().to_vec()));
    click(cx, window, &view, "paged-log-tools");
    click(cx, window, &view, "log-jsonl-toggle");
    assert!(visible(cx, window, "jsonl-empty"));
    assert!(!visible(cx, window, "jsonl-header"));
    assert_eq!(visible_rows(cx, window).len(), 6);
}
