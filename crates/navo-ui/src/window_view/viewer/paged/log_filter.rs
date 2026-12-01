//! Streaming log filter for paged text views: level bitmask plus include/exclude regexes.
//!
//! Every read and move streams through `ByteSource` one row at a time so filtering never loads
//! the whole file into memory.

use std::sync::atomic::{AtomicBool, Ordering};

use navo_core::paging::{ByteSource, LineIndex, Row, read_full, row_at, row_start_at, rows_up};
use regex::{Regex, RegexBuilder};
use sidewise_kit::languages::lines::{LogLevel, detect_log_level};

use super::lines::{Screen, TextLine, starts_line};
use super::moves::{Frame, Move};

/// Compiled regex and DFA memory cap (1 MiB, matching editor regex find).
const REGEX_SIZE_LIMIT: usize = 1024 * 1024;
/// Byte scan cap per single page fill or move step so sparse matches never hang a fill.
const SCAN_BUDGET_BYTES: u64 = 16 * 1024 * 1024;
/// Byte interval between progress reports during background match counting.
const COUNT_PROGRESS_BYTES: u64 = 256 * 1024;

/// Why an include or exclude filter pattern could not be compiled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum FilterPatternError {
    TooComplex,
    Syntax(String),
}

/// Active streaming filter over paged log lines.
#[derive(Debug)]
pub(super) struct LogFilter {
    levels: u8,
    include: Option<Regex>,
    exclude: Option<Regex>,
}

impl LogFilter {
    /// Compiles a filter from enabled levels and optional include/exclude regex patterns.
    ///
    /// Returns `Ok(None)` when every level is enabled and both patterns are empty.
    pub(super) fn compile(
        levels: u8,
        include: &str,
        exclude: &str,
    ) -> Result<Option<Self>, FilterPatternError> {
        let include = compile_optional(include)?;
        let exclude = compile_optional(exclude)?;
        if levels == LogLevel::ALL_MASK && include.is_none() && exclude.is_none() {
            return Ok(None);
        }
        Ok(Some(Self {
            levels,
            include,
            exclude,
        }))
    }

    /// Returns true when `text` passes the level bitmask, include regex and exclude regex.
    #[must_use]
    pub(super) fn matches(&self, text: &str) -> bool {
        if self.levels != LogLevel::ALL_MASK {
            let Some(level) = detect_log_level(text) else {
                return false;
            };
            if self.levels & level.bit() == 0 {
                return false;
            }
        }
        if let Some(regex) = &self.include
            && !regex.is_match(text)
        {
            return false;
        }
        if let Some(regex) = &self.exclude
            && regex.is_match(text)
        {
            return false;
        }
        true
    }
}

/// Compiles a non-empty regex pattern under `REGEX_SIZE_LIMIT`.
fn compile_optional(pattern: &str) -> Result<Option<Regex>, FilterPatternError> {
    if pattern.is_empty() {
        return Ok(None);
    }
    RegexBuilder::new(pattern)
        .size_limit(REGEX_SIZE_LIMIT)
        .dfa_size_limit(REGEX_SIZE_LIMIT)
        .build()
        .map(Some)
        .map_err(|err| match err {
            regex::Error::CompiledTooBig(_) => FilterPatternError::TooComplex,
            other => FilterPatternError::Syntax(other.to_string()),
        })
}

/// Decodes one row's bytes into a UTF-8 string and returns `(text_from, text)`.
fn decode_row<S: ByteSource + ?Sized>(src: &S, row: Row) -> Result<(u64, String), String> {
    let len = usize::try_from(row.end.saturating_sub(row.start)).unwrap_or(usize::MAX);
    let mut bytes = vec![0u8; len];
    let read = read_full(src, row.start, &mut bytes)?;
    let layout = src.layout();
    let skip = if row.start == 0 {
        layout.bom_len().min(read)
    } else {
        0
    };
    Ok((row.start + skip as u64, layout.decode(&bytes[skip..read])))
}

/// Builds a `TextLine` with its real original file line number when `index` covers `row.start`.
fn build_line<S: ByteSource + ?Sized>(
    src: &S,
    row: Row,
    (text_from, text): (u64, String),
    index: Option<&LineIndex>,
) -> Result<TextLine, String> {
    let line = match index {
        Some(index) if row.start < index.scanned() && starts_line(src, row.start)? => {
            index.line_number(src, row.start)?
        }
        _ => None,
    };
    Ok(TextLine {
        start: row.start,
        text_from,
        end: row.end,
        next: row.next,
        text,
        spans: Vec::new(),
        line,
    })
}

/// Reads up to `count` matching text rows starting at `top`, streaming through `src`.
pub(super) fn filtered_text_lines<S: ByteSource + ?Sized>(
    src: &S,
    top: u64,
    count: usize,
    index: Option<&LineIndex>,
    filter: &LogFilter,
) -> Result<Screen<TextLine>, String> {
    let len = src.len();
    let mut lines = Vec::with_capacity(count);
    let mut at = top;
    let mut scanned = 0u64;
    while lines.len() < count && at < len && scanned < SCAN_BUDGET_BYTES {
        let row = row_at(src, at)?;
        let decoded = decode_row(src, row)?;
        scanned = scanned.saturating_add(row.next.saturating_sub(row.start).max(1));
        if filter.matches(&decoded.1) {
            lines.push(build_line(src, row, decoded, index)?);
        }
        if row.next <= at {
            break;
        }
        at = row.next;
    }
    Ok(Screen { lines })
}

/// Finds the first matching row at or after `from` within `budget` bytes.
fn next_match<S: ByteSource + ?Sized>(
    src: &S,
    from: u64,
    filter: &LogFilter,
    budget: u64,
) -> Result<Option<Row>, String> {
    let len = src.len();
    let mut at = from;
    let mut scanned = 0u64;
    while at < len && scanned < budget {
        let row = row_at(src, at)?;
        let (_, text) = decode_row(src, row)?;
        if filter.matches(&text) {
            return Ok(Some(row));
        }
        scanned = scanned.saturating_add(row.next.saturating_sub(row.start).max(1));
        if row.next <= at {
            break;
        }
        at = row.next;
    }
    Ok(None)
}

/// Finds the last matching row strictly before `before` within `budget` bytes.
fn prev_match<S: ByteSource + ?Sized>(
    src: &S,
    before: u64,
    filter: &LogFilter,
    budget: u64,
) -> Result<Option<Row>, String> {
    let mut at = before;
    let mut scanned = 0u64;
    while at > 0 && scanned < budget {
        let prev = rows_up(src, at, 1)?;
        if prev >= at {
            break;
        }
        let row = row_at(src, prev)?;
        let (_, text) = decode_row(src, row)?;
        if filter.matches(&text) {
            return Ok(Some(row));
        }
        scanned = scanned.saturating_add(at.saturating_sub(prev).max(1));
        at = prev;
    }
    Ok(None)
}

/// Returns the top offset showing the last `count` matching rows before EOF.
fn filtered_end_top<S: ByteSource + ?Sized>(
    src: &S,
    count: u64,
    filter: &LogFilter,
) -> Result<u64, String> {
    let len = src.len();
    if len == 0 {
        return Ok(0);
    }
    let want = count.max(1);
    let mut found = 0u64;
    let mut top = 0u64;
    let mut scanned = 0u64;
    let mut at = row_start_at(src, len)?;
    loop {
        if at < len {
            let row = row_at(src, at)?;
            let (_, text) = decode_row(src, row)?;
            if filter.matches(&text) {
                top = row.start;
                found += 1;
                if found >= want {
                    return Ok(top);
                }
            }
            scanned = scanned.saturating_add(row.next.saturating_sub(row.start).max(1));
        }
        if at == 0 || scanned >= SCAN_BUDGET_BYTES {
            break;
        }
        let prev = rows_up(src, at, 1)?;
        if prev >= at {
            break;
        }
        at = prev;
    }
    Ok(top)
}

/// Steps forward or backward by `rows` matching lines from `top`.
fn filtered_step<S: ByteSource + ?Sized>(
    src: &S,
    top: u64,
    rows: i64,
    count: u64,
    filter: &LogFilter,
) -> Result<u64, String> {
    let steps = rows.unsigned_abs();
    let mut at = top;
    if rows > 0 {
        let end = filtered_end_top(src, count, filter)?;
        for _ in 0..steps {
            let current = row_at(src, at)?;
            let Some(next) = next_match(src, current.next, filter, SCAN_BUDGET_BYTES)? else {
                break;
            };
            at = next.start;
        }
        return Ok(at.min(end).max(top));
    }
    for _ in 0..steps {
        let Some(prev) = prev_match(src, at, filter, SCAN_BUDGET_BYTES)? else {
            break;
        };
        at = prev.start;
    }
    Ok(at)
}

/// Snaps `target` to the nearest matching row at or after `target`, falling back before `target`.
fn snap_to_match<S: ByteSource + ?Sized>(
    src: &S,
    target: u64,
    filter: &LogFilter,
) -> Result<u64, String> {
    let start = row_start_at(src, target.min(src.len()))?;
    if let Some(row) = next_match(src, start, filter, SCAN_BUDGET_BYTES)? {
        return Ok(row.start);
    }
    if let Some(row) = prev_match(src, start, filter, SCAN_BUDGET_BYTES)? {
        return Ok(row.start);
    }
    Ok(start)
}

/// Applies one paged move under an active `LogFilter`.
fn apply_one<S: ByteSource + ?Sized>(
    frame: &Frame<'_, S>,
    top: u64,
    to: Move,
    filter: &LogFilter,
) -> Result<u64, String> {
    let src = frame.source;
    match to {
        Move::Rows(rows) => filtered_step(src, top, rows, frame.count, filter),
        Move::End => filtered_end_top(src, frame.count, filter),
        Move::Fraction(fraction) => {
            let target = (src.len() as f64 * fraction) as u64;
            let end = filtered_end_top(src, frame.count, filter)?;
            Ok(snap_to_match(src, target, filter)?.min(end))
        }
        Move::Offset(offset) => snap_to_match(src, offset, filter),
        Move::Realign => snap_to_match(src, top, filter),
        Move::Line(line) => {
            let Some(index) = frame.index else {
                return Err("Not indexed yet.".to_owned());
            };
            match index.line_start(src, line)? {
                Some(start) => snap_to_match(src, start, filter),
                None if index.is_done() && index.scanned() >= src.len() => {
                    Err(format!("There is no line {line}."))
                }
                None => Err("Not indexed yet.".to_owned()),
            }
        }
    }
}

/// Applies queued moves under an active `LogFilter` and ensures `top` rests on a match when one exists.
pub(super) fn apply_filtered_moves<S: ByteSource + ?Sized>(
    frame: &Frame<'_, S>,
    top: u64,
    moves: &[Move],
    filter: &LogFilter,
) -> (u64, Option<String>) {
    if moves.is_empty() {
        let snapped = snap_to_match(frame.source, top, filter).unwrap_or(top);
        return (snapped, None);
    }
    moves.iter().fold((top, None), |(top, note), to| {
        match apply_one(frame, top, *to, filter) {
            Ok(moved) => (moved, note),
            Err(error) => (top, Some(error)),
        }
    })
}

/// Streams through `src` counting lines that pass `filter` without buffering the file.
pub(super) fn count_filtered<S: ByteSource + ?Sized>(
    src: &S,
    filter: &LogFilter,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64),
) -> Result<Option<u64>, String> {
    let len = src.len();
    let mut at = 0u64;
    let mut matched = 0u64;
    let mut reported_at = 0u64;
    while at < len {
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let row = row_at(src, at)?;
        let (_, text) = decode_row(src, row)?;
        if filter.matches(&text) {
            matched += 1;
        }
        if row.next <= at {
            break;
        }
        at = row.next;
        if at.saturating_sub(reported_at) >= COUNT_PROGRESS_BYTES {
            reported_at = at;
            progress(matched);
        }
    }
    Ok(Some(matched))
}
