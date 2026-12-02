//! Pure column summary statistics (count, nulls, distinct, min, max) for tables.

use std::cmp::Ordering;
use std::collections::HashSet;

use super::sniff::number;

/// Maximum unique values tracked per column before marking `distinct_capped`.
pub const DISTINCT_CAP: usize = 50_000;

/// Summary statistics computed for a single table column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnStats {
    /// Total rows inspected.
    pub total_rows: usize,
    /// Non-empty values in the column (`total_rows - nulls`).
    pub count: usize,
    /// Empty, whitespace-only, or missing cells in the column.
    pub nulls: usize,
    /// Number of distinct non-empty values (exact unless `distinct_capped` is true).
    pub distinct: usize,
    /// True when unique values exceeded [`DISTINCT_CAP`].
    pub distinct_capped: bool,
    /// Minimum non-empty value (numeric order if all non-empty cells are finite numbers, else text).
    pub min: Option<String>,
    /// Maximum non-empty value (same ordering as `min`).
    pub max: Option<String>,
    /// True when stats reflect only a loaded slice rather than the entire table.
    pub partial: bool,
}

/// Computes count, nulls, distinct, min, and max for `column` across `rows`.
#[must_use]
pub fn column_stats(rows: &[Vec<String>], column: usize, partial: bool) -> ColumnStats {
    column_stats_with_nulls(rows, &[], column, partial)
}

/// Computes column summary statistics while treating cells marked `true` in `nulls` as null.
///
/// Explicit null flags let typed sources such as SQLite distinguish SQL `NULL` (rendered as
/// `"NULL"`) from a non-null literal `"NULL"` text cell.
#[must_use]
pub fn column_stats_with_nulls(
    rows: &[Vec<String>],
    nulls: &[Vec<bool>],
    column: usize,
    partial: bool,
) -> ColumnStats {
    column_stats_with_cap((rows, nulls), column, partial, DISTINCT_CAP)
}

fn is_explicit_null(nulls: &[Vec<bool>], row: usize, column: usize) -> bool {
    nulls
        .get(row)
        .and_then(|flags| flags.get(column))
        .copied()
        .unwrap_or(false)
}

fn column_stats_with_cap(
    (rows, null_flags): (&[Vec<String>], &[Vec<bool>]),
    column: usize,
    partial: bool,
    distinct_cap: usize,
) -> ColumnStats {
    let mut count = 0_usize;
    let mut nulls = 0_usize;
    let mut seen: HashSet<&str> = HashSet::new();
    let mut distinct_capped = false;
    let mut all_numeric = true;
    let mut num_min: Option<(f64, &str)> = None;
    let mut num_max: Option<(f64, &str)> = None;
    let mut text_min: Option<&str> = None;
    let mut text_max: Option<&str> = None;

    for (row_index, row) in rows.iter().enumerate() {
        if is_explicit_null(null_flags, row_index, column) {
            nulls += 1;
            continue;
        }
        let cell = row.get(column).map_or("", |value| value.trim());
        if cell.is_empty() {
            nulls += 1;
            continue;
        }
        count += 1;
        track_distinct(&mut seen, &mut distinct_capped, cell, distinct_cap);
        if all_numeric {
            if let Some(val) = number(cell).filter(|n| n.is_finite()) {
                update_num_bounds(&mut num_min, &mut num_max, val, cell);
            } else {
                all_numeric = false;
            }
        }
        update_text_bounds(&mut text_min, &mut text_max, cell);
    }

    let (min, max) = if count == 0 {
        (None, None)
    } else if all_numeric {
        (
            num_min.map(|(_, text)| text.to_owned()),
            num_max.map(|(_, text)| text.to_owned()),
        )
    } else {
        (text_min.map(str::to_owned), text_max.map(str::to_owned))
    };

    ColumnStats {
        total_rows: rows.len(),
        count,
        nulls,
        distinct: seen.len(),
        distinct_capped,
        min,
        max,
        partial,
    }
}

fn track_distinct<'a>(seen: &mut HashSet<&'a str>, capped: &mut bool, cell: &'a str, cap: usize) {
    if *capped || seen.contains(cell) {
        return;
    }
    if seen.len() < cap {
        seen.insert(cell);
    } else {
        *capped = true;
    }
}

fn update_num_bounds<'a>(
    min: &mut Option<(f64, &'a str)>,
    max: &mut Option<(f64, &'a str)>,
    val: f64,
    cell: &'a str,
) {
    if min.is_none_or(|(best, _)| val.total_cmp(&best) == Ordering::Less) {
        *min = Some((val, cell));
    }
    if max.is_none_or(|(best, _)| val.total_cmp(&best) == Ordering::Greater) {
        *max = Some((val, cell));
    }
}

fn update_text_bounds<'a>(min: &mut Option<&'a str>, max: &mut Option<&'a str>, cell: &'a str) {
    if min.is_none_or(|best| cmp_case_insensitive(cell, best) == Ordering::Less) {
        *min = Some(cell);
    }
    if max.is_none_or(|best| cmp_case_insensitive(cell, best) == Ordering::Greater) {
        *max = Some(cell);
    }
}

fn cmp_case_insensitive(left: &str, right: &str) -> Ordering {
    left.chars()
        .flat_map(char::to_lowercase)
        .cmp(right.chars().flat_map(char::to_lowercase))
        .then_with(|| left.cmp(right))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(data: &[&[&str]]) -> Vec<Vec<String>> {
        data.iter()
            .map(|row| row.iter().map(|cell| (*cell).to_owned()).collect())
            .collect()
    }

    #[test]
    fn numeric_column_orders_min_and_max_numerically_and_counts_nulls_and_distinct() {
        let data = rows(&[
            &["Pear", "10"],
            &["Apple", " 9 "],
            &["Fig", "100"],
            &["Plum", ""],
            &["Grape", "  "],
            &["Cherry", "9"],
            &["Short"],
        ]);
        let stats = column_stats(&data, 1, false);
        assert_eq!(
            stats,
            ColumnStats {
                total_rows: 7,
                count: 4,
                nulls: 3,
                distinct: 3,
                distinct_capped: false,
                min: Some("9".to_owned()),
                max: Some("100".to_owned()),
                partial: false,
            }
        );
    }

    #[test]
    fn text_and_mixed_columns_use_case_insensitive_lexicographic_bounds() {
        let data = rows(&[&["pear"], &["Apple"], &["fig"], &["Apple"], &["10"]]);
        let stats = column_stats(&data, 0, false);
        assert_eq!(stats.count, 5);
        assert_eq!(stats.nulls, 0);
        assert_eq!(stats.distinct, 4);
        assert_eq!(stats.min.as_deref(), Some("10"));
        assert_eq!(stats.max.as_deref(), Some("pear"));
    }

    #[test]
    fn all_null_and_empty_tables_produce_no_min_or_max() {
        let all_null = rows(&[[""].as_slice(), &["   "], &[]]);
        let stats = column_stats(&all_null, 0, false);
        assert_eq!(stats.total_rows, 3);
        assert_eq!(stats.count, 0);
        assert_eq!(stats.nulls, 3);
        assert_eq!(stats.distinct, 0);
        assert_eq!(stats.min, None);
        assert_eq!(stats.max, None);

        let empty = column_stats(&[], 0, true);
        assert_eq!(empty.total_rows, 0);
        assert_eq!(empty.count, 0);
        assert_eq!(empty.nulls, 0);
        assert!(empty.partial);
    }

    #[test]
    fn distinct_tracking_caps_cleanly_while_preserving_exact_min_max() {
        let data = rows(&[&["50"], &["20"], &["90"], &["5"], &["100"]]);
        let stats = column_stats_with_cap((&data, &[]), 0, false, 3);
        assert_eq!(stats.count, 5);
        assert_eq!(stats.distinct, 3);
        assert!(stats.distinct_capped);
        assert_eq!(stats.min.as_deref(), Some("5"));
        assert_eq!(stats.max.as_deref(), Some("100"));
    }

    #[test]
    fn explicit_null_flags_separate_sql_null_from_literal_null_text() {
        let data = rows(&[
            &["1250.5", "NULL"],
            &["420.25", "NULL"],
            &["9900", "ok"],
            &["NULL", "alpha"],
        ]);
        let null_flags = vec![
            vec![false, false], // literal "NULL" text
            vec![false, true],  // SQL NULL
            vec![false, false],
            vec![true, false], // SQL NULL in numeric column
        ];
        let amount = column_stats_with_nulls(&data, &null_flags, 0, false);
        assert_eq!(amount.count, 3);
        assert_eq!(amount.nulls, 1);
        assert_eq!(amount.distinct, 3);
        assert_eq!(amount.min.as_deref(), Some("420.25"));
        assert_eq!(amount.max.as_deref(), Some("9900"));

        let note = column_stats_with_nulls(&data, &null_flags, 1, false);
        assert_eq!(note.count, 3);
        assert_eq!(note.nulls, 1);
        assert_eq!(note.distinct, 3);
        assert_eq!(note.min.as_deref(), Some("alpha"));
        assert_eq!(note.max.as_deref(), Some("ok"));
    }
}
