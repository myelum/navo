//! Streaming JSONL structured columns view for the paged text viewer.
//!
//! Discovers top-level JSON object keys strictly from the currently visible page of rows so
//! multi-gigabyte `.jsonl` / `.ndjson` files render aligned columns with O(visible rows) memory.

use gpui_kit::base::{ObservedElement, TestSupportExt};
use gpui_kit::{Role, Stateful};
use navo_l10n::tr;
use serde_json::{Map, Value};
use sidewise_kit::languages::lines::{LogLevel, detect_log_level};

use super::lines::TextLine;
use super::row_view::{DeltaTone, RowDelta};
use crate::prelude::*;
use crate::tokens::Theme;

/// Maximum number of structured columns drawn on screen at once.
pub(super) const MAX_JSONL_COLUMNS: usize = 8;
/// Stride used in `("jsonl-cell", row * CELL_STRIDE + col)` element ids.
pub(super) const CELL_STRIDE: usize = 16;
const MAX_CELL_CHARS: usize = 160;
const CHAR_PX: f32 = 7.5;
const CELL_PAD_PX: f32 = 16.;
const MIN_COL_PX: f32 = 64.;
const MAX_COL_PX: f32 = 240.;
const MIN_MESSAGE_PX: f32 = 180.;

/// Metadata for one discovered JSONL column on the current page.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct JsonlColumn {
    pub key: String,
    pub width_px: f32,
    pub is_level: bool,
    pub is_message: bool,
}

/// Parsed representation of one visible row in JSONL column mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum JsonlRowKind {
    Fields(Vec<String>),
    Raw(String),
}

/// Structured column table derived from one visible page of `TextLine`s.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct JsonlPage {
    pub columns: Vec<JsonlColumn>,
    pub rows: Vec<JsonlRowKind>,
}

/// Look options shared across JSONL header and row rendering.
pub(super) struct JsonlLook<'a> {
    pub t: &'a Theme,
    pub row_height: Pixels,
    pub numbers: bool,
    pub digits: usize,
    pub delta_width: usize,
    pub deltas: &'a [Option<RowDelta>],
}

/// Priority bucket for ordering common log keys ahead of arbitrary fields.
fn key_priority(key: &str) -> u8 {
    if is_time_key(key) {
        0
    } else if is_level_key(key) {
        1
    } else if is_source_key(key) {
        2
    } else if is_message_key(key) {
        4
    } else {
        3
    }
}

fn is_time_key(key: &str) -> bool {
    key.eq_ignore_ascii_case("ts")
        || key.eq_ignore_ascii_case("time")
        || key.eq_ignore_ascii_case("timestamp")
        || key.eq_ignore_ascii_case("@timestamp")
        || key.eq_ignore_ascii_case("datetime")
}

fn is_level_key(key: &str) -> bool {
    key.eq_ignore_ascii_case("level")
        || key.eq_ignore_ascii_case("lvl")
        || key.eq_ignore_ascii_case("severity")
        || key.eq_ignore_ascii_case("log_level")
}

fn is_source_key(key: &str) -> bool {
    key.eq_ignore_ascii_case("service")
        || key.eq_ignore_ascii_case("target")
        || key.eq_ignore_ascii_case("logger")
        || key.eq_ignore_ascii_case("component")
        || key.eq_ignore_ascii_case("module")
}

fn is_message_key(key: &str) -> bool {
    key.eq_ignore_ascii_case("msg")
        || key.eq_ignore_ascii_case("message")
        || key.eq_ignore_ascii_case("error")
        || key.eq_ignore_ascii_case("err")
}

/// Formats one JSON value as a single-line compact cell string.
fn format_cell(value: &Value) -> String {
    let raw = match value {
        Value::Null => return String::new(),
        Value::Bool(b) => return b.to_string(),
        Value::Number(n) => return n.to_string(),
        Value::String(s) => s.replace(['\r', '\n', '\t'], " "),
        Value::Array(_) | Value::Object(_) => value.to_string(),
    };
    truncate_cell(&raw)
}

/// Truncates long cell text at `MAX_CELL_CHARS` with a trailing ellipsis.
fn truncate_cell(text: &str) -> String {
    let mut chars = text.chars();
    let kept: String = chars.by_ref().take(MAX_CELL_CHARS).collect();
    if chars.next().is_some() {
        format!("{kept}…")
    } else {
        kept
    }
}

/// Discovers ordered column keys across visible JSON object lines (capped at `MAX_JSONL_COLUMNS`).
fn discover_keys(parsed: &[Option<Map<String, Value>>]) -> Vec<String> {
    let mut seen: Vec<(String, usize)> = Vec::new();
    for map in parsed.iter().flatten() {
        for key in map.keys() {
            if !seen.iter().any(|(existing, _)| existing == key) {
                let order = seen.len();
                seen.push((key.clone(), order));
            }
        }
    }
    seen.sort_by_key(|(key, order)| (key_priority(key), *order));
    let mut keys: Vec<String> = seen.into_iter().map(|(key, _)| key).collect();
    if keys.len() > MAX_JSONL_COLUMNS {
        let trailing_msg = keys
            .iter()
            .position(|key| is_message_key(key))
            .filter(|&at| at >= MAX_JSONL_COLUMNS)
            .map(|at| keys[at].clone());
        keys.truncate(MAX_JSONL_COLUMNS);
        if let Some(msg) = trailing_msg
            && let Some(last) = keys.last_mut()
        {
            *last = msg;
        }
    }
    keys
}

/// Parses one visible page of `TextLine`s into aligned JSONL columns, or `None` if no JSON objects exist.
pub(super) fn parse_jsonl_page(lines: &[TextLine]) -> Option<JsonlPage> {
    let parsed: Vec<Option<Map<String, Value>>> = lines
        .iter()
        .map(|line| {
            let trimmed = line.text.trim();
            if !trimmed.starts_with('{') {
                return None;
            }
            match serde_json::from_str::<Value>(trimmed).ok()? {
                Value::Object(map) => Some(map),
                _ => None,
            }
        })
        .collect();
    let keys = discover_keys(&parsed);
    if keys.is_empty() {
        return None;
    }
    let mut max_chars: Vec<usize> = keys.iter().map(|key| key.chars().count()).collect();
    let mut rows = Vec::with_capacity(lines.len());
    for (line, obj) in lines.iter().zip(parsed) {
        let Some(map) = obj else {
            rows.push(JsonlRowKind::Raw(line.text.clone()));
            continue;
        };
        let cells: Vec<String> = keys
            .iter()
            .enumerate()
            .map(|(col, key)| {
                let cell = map.get(key).map(format_cell).unwrap_or_default();
                max_chars[col] = max_chars[col].max(cell.chars().count());
                cell
            })
            .collect();
        rows.push(JsonlRowKind::Fields(cells));
    }
    let last_col = keys.len().saturating_sub(1);
    let columns = keys
        .into_iter()
        .enumerate()
        .map(|(idx, key)| {
            let width_px =
                (max_chars[idx] as f32 * CHAR_PX + CELL_PAD_PX).clamp(MIN_COL_PX, MAX_COL_PX);
            let is_message = is_message_key(&key) || idx == last_col;
            JsonlColumn {
                is_level: is_level_key(&key),
                is_message,
                key,
                width_px,
            }
        })
        .collect();
    Some(JsonlPage { columns, rows })
}

/// Colour token for a cell inside a severity level column.
fn level_cell_color(t: &Theme, value: &str) -> Hsla {
    let probe = format!("level={value}");
    match detect_log_level(&probe) {
        Some(LogLevel::Error) => t.colors.mark,
        Some(LogLevel::Warn) => t.colors.warn,
        Some(LogLevel::Info) => t.colors.accent_text,
        Some(LogLevel::Debug | LogLevel::Trace) => t.colors.muted,
        None => t.colors.text,
    }
}

/// Builds the sticky column header row for the structured JSONL view.
fn header_row(look: &JsonlLook<'_>, columns: &[JsonlColumn]) -> ObservedElement<Stateful<Div>> {
    let t = look.t;
    div()
        .id("jsonl-header")
        .test_support()
        .flex()
        .flex_none()
        .items_center()
        .gap(t.spacing.md)
        .h(look.row_height)
        .px(t.spacing.xl)
        .border_b_1()
        .border_color(t.colors.line)
        .bg(t.colors.rail)
        .text_size(t.typography.tiny)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.colors.muted)
        .whitespace_nowrap()
        .overflow_hidden()
        .when(look.numbers, |row| {
            row.child(
                div()
                    .flex_none()
                    .child(format!("{:>width$}", "#", width = look.digits)),
            )
        })
        .when(look.delta_width > 0, |row| {
            row.child(div().flex_none().child(format!(
                "{:>width$}",
                tr("log-tools-delta"),
                width = look.delta_width
            )))
        })
        .children(columns.iter().enumerate().map(|(col_idx, col)| {
            let cell = div()
                .id(("jsonl-col", col_idx))
                .aria_label(col.key.clone())
                .test_support()
                .truncate()
                .child(col.key.clone());
            if col.is_message {
                cell.flex_1().min_w(px(MIN_MESSAGE_PX))
            } else {
                cell.flex_none().w(px(col.width_px))
            }
        }))
}

/// Renders the aligned delta cell for one JSONL row when timestamp deltas are enabled.
fn row_delta_cell(look: &JsonlLook<'_>, index: usize) -> ObservedElement<Stateful<Div>> {
    let t = look.t;
    let delta = look.deltas.get(index).and_then(Option::as_ref);
    let shown = delta.map_or("", |item| item.text.as_str());
    let color = match delta.map(|item| item.tone) {
        Some(DeltaTone::Slow) => t.colors.warn,
        Some(DeltaTone::Backwards) => t.colors.mark,
        Some(DeltaTone::Normal) | None => t.colors.muted,
    };
    div()
        .id(("paged-delta", index))
        .aria_label(shown.to_owned())
        .test_support()
        .flex_none()
        .text_color(color)
        .child(format!("{shown:>width$}", width = look.delta_width))
}

/// Renders one structured field cell at `(row_index, col_idx)`.
fn field_cell(
    t: &Theme,
    row_index: usize,
    col_idx: usize,
    (col, text): (&JsonlColumn, &str),
) -> ObservedElement<Stateful<Div>> {
    let color = if col.is_level {
        level_cell_color(t, text)
    } else {
        t.colors.text
    };
    let cell = div()
        .id(("jsonl-cell", row_index * CELL_STRIDE + col_idx))
        .aria_label(text.to_owned())
        .test_support()
        .truncate()
        .text_color(color)
        .when(col.is_level, |c| c.font_weight(FontWeight::SEMIBOLD))
        .child(text.to_owned());
    if col.is_message {
        cell.flex_1().min_w(px(MIN_MESSAGE_PX))
    } else {
        cell.flex_none().w(px(col.width_px))
    }
}

/// Builds one structured JSONL row with optional line number and timestamp delta.
fn data_row(
    look: &JsonlLook<'_>,
    index: usize,
    line: &TextLine,
    (columns, kind): (&[JsonlColumn], &JsonlRowKind),
) -> AnyElement {
    let t = look.t;
    let number = line
        .line
        .map(|number| number.to_string())
        .unwrap_or_default();
    let row = div()
        .id(("paged-row", index))
        .aria_label(line.text.clone())
        .test_support()
        .flex()
        .flex_none()
        .items_center()
        .gap(t.spacing.md)
        .h(look.row_height)
        .px(t.spacing.xl)
        .whitespace_nowrap()
        .overflow_hidden()
        .when(look.numbers, |row| {
            row.child(
                div()
                    .id(("paged-line", index))
                    .aria_label(number.clone())
                    .test_support()
                    .flex_none()
                    .text_color(t.colors.muted)
                    .child(format!("{number:>width$}", width = look.digits)),
            )
        })
        .when(look.delta_width > 0, |row| {
            row.child(row_delta_cell(look, index))
        });
    match kind {
        JsonlRowKind::Fields(cells) => row
            .children(
                columns
                    .iter()
                    .zip(cells)
                    .enumerate()
                    .map(|(col_idx, (col, text))| field_cell(t, index, col_idx, (col, text))),
            )
            .into_any_element(),
        JsonlRowKind::Raw(raw) => row
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(t.colors.muted)
                    .child(raw.clone()),
            )
            .into_any_element(),
    }
}

/// Renders the structured JSONL column header and rows for `lines`, or `None` if no JSON objects exist.
pub(super) fn jsonl_table(look: &JsonlLook<'_>, lines: &[TextLine]) -> Option<AnyElement> {
    let page = parse_jsonl_page(lines)?;
    let body = lines
        .iter()
        .zip(&page.rows)
        .enumerate()
        .map(|(index, (line, kind))| data_row(look, index, line, (&page.columns, kind)));
    Some(
        div()
            .flex()
            .flex_col()
            .child(header_row(look, &page.columns))
            .children(body)
            .into_any_element(),
    )
}

/// Calm status notice shown above raw rows when JSONL column mode is on for a non-JSON page.
pub(super) fn jsonl_none_banner(t: &Theme) -> ObservedElement<Stateful<Div>> {
    let message = tr("log-tools-jsonl-none");
    div()
        .id("jsonl-empty")
        .role(Role::Status)
        .aria_label(message.clone())
        .test_support()
        .flex_none()
        .px(t.spacing.xl)
        .py(t.spacing.xs)
        .border_b_1()
        .border_color(t.colors.line)
        .bg(t.colors.rail)
        .text_size(t.typography.small)
        .text_color(t.colors.muted)
        .child(SharedString::from(message))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(n: u64, text: &str) -> TextLine {
        TextLine {
            start: n * 10,
            text_from: n * 10,
            end: n * 10 + text.len() as u64,
            next: n * 10 + text.len() as u64 + 1,
            text: text.to_owned(),
            spans: Vec::new(),
            line: Some(n),
        }
    }

    #[test]
    fn discovers_and_orders_jsonl_columns_and_formats_cells() {
        let lines = [
            line(
                1,
                r#"{"msg":"boot","service":"api","ts":"2026-12-01T10:00:00Z","level":"info","code":200}"#,
            ),
            line(
                2,
                r#"{"ts":"2026-12-01T10:00:01Z","level":"error","msg":"boom","extra":{"ok":false}}"#,
            ),
            line(3, "plain non-json continuation"),
        ];
        let page = parse_jsonl_page(&lines).expect("jsonl page");
        let keys: Vec<&str> = page.columns.iter().map(|c| c.key.as_str()).collect();
        assert_eq!(keys, vec!["ts", "level", "service", "code", "extra", "msg"]);
        assert_eq!(
            page.rows[0],
            JsonlRowKind::Fields(vec![
                "2026-12-01T10:00:00Z".into(),
                "info".into(),
                "api".into(),
                "200".into(),
                String::new(),
                "boot".into(),
            ])
        );
        assert_eq!(
            page.rows[1],
            JsonlRowKind::Fields(vec![
                "2026-12-01T10:00:01Z".into(),
                "error".into(),
                String::new(),
                String::new(),
                r#"{"ok":false}"#.into(),
                "boom".into(),
            ])
        );
        assert_eq!(
            page.rows[2],
            JsonlRowKind::Raw("plain non-json continuation".into())
        );
    }

    #[test]
    fn non_json_page_returns_none() {
        let lines = [line(1, "2026-12-01 INFO plain text")];
        assert!(parse_jsonl_page(&lines).is_none());
    }
}
