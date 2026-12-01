//! Tests for log timestamp parsing and inter-line delta formatting.

use super::log_time::{LogTimestamp, delta_ns, format_log_delta, line_deltas, parse_log_timestamp};

#[test]
fn parses_iso8601_with_fraction_and_timezone_offsets() {
    let utc = parse_log_timestamp("2026-12-01T10:00:00.000Z INFO start").unwrap();
    let offset = parse_log_timestamp("2026-12-01T12:00:01.250+02:00 WARN slow").unwrap();
    assert_eq!(delta_ns(utc, offset), Some(1_250_000_000));
}

#[test]
fn parses_space_and_slash_datetimes_and_time_only_lines() {
    let a = parse_log_timestamp("2026/12/01 10:00:00.100 INFO a").unwrap();
    let b = parse_log_timestamp("2026/12/01 10:00:00.350 INFO b").unwrap();
    assert_eq!(delta_ns(a, b), Some(250_000_000));

    let t1 = parse_log_timestamp("10:00:00.000 debug first").unwrap();
    let t2 = parse_log_timestamp("10:00:02.500 debug second").unwrap();
    assert!(matches!(t1, LogTimestamp::TimeOfDayNs(_)));
    assert_eq!(delta_ns(t1, t2), Some(2_500_000_000));
    assert_eq!(delta_ns(a, t1), None);
}

#[test]
fn parses_jsonl_string_and_numeric_epoch_timestamps() {
    let s1 = parse_log_timestamp(r#"{"ts":1733047200000,"level":"info"}"#).unwrap();
    let s2 = parse_log_timestamp(r#"{"ts":1733047200450,"level":"error"}"#).unwrap();
    assert_eq!(delta_ns(s1, s2), Some(450_000_000));

    let sec = parse_log_timestamp(r#"{"timestamp":1733047200.5,"msg":"hi"}"#).unwrap();
    assert_eq!(delta_ns(s1, sec), Some(500_000_000));
}

#[test]
fn line_deltas_skips_first_and_unmarked_lines_and_keeps_negative_jumps() {
    let lines = [
        "2026-12-01T10:00:00.000Z INFO a",
        "stack trace continuation line",
        "2026-12-01T10:00:01.250Z WARN b",
        "2026-12-01T10:00:01.000Z INFO backwards",
    ];
    let deltas = line_deltas(lines);
    assert_eq!(
        deltas,
        vec![None, None, Some(1_250_000_000), Some(-250_000_000)]
    );
}

#[test]
fn formats_deltas_across_all_scales() {
    assert_eq!(format_log_delta(0), "+0ms");
    assert_eq!(format_log_delta(750), "+750ns");
    assert_eq!(format_log_delta(42_000), "+42µs");
    assert_eq!(format_log_delta(250_000_000), "+250ms");
    assert_eq!(format_log_delta(1_250_000_000), "+1.25s");
    assert_eq!(format_log_delta(2_000_000_000), "+2s");
    assert_eq!(format_log_delta(1_125_000_000), "+1.125s");
    assert_eq!(format_log_delta(-250_000_000), "-250ms");
    assert_eq!(format_log_delta(125_000_000_000), "+2m05s");
    assert_eq!(format_log_delta(3_720_000_000_000), "+1h02m");
}
