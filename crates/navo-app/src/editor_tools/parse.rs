//! Parses CLI linter output (JSON or `file:line:col: severity: message`) into
//! `navo_structured::lint::Diagnostic` values with byte ranges into the edited source text.

use std::borrow::Cow;
use std::ops::Range;

use navo_store::ToolOutputFormat;
use navo_structured::lint::{Diagnostic, Severity};
use serde_json::{Map, Value};

use super::ToolOutput;

/// Maximum diagnostics parsed from one CLI tool invocation.
pub const MAX_DIAGNOSTICS: usize = 2_000;

/// Maximum JSON recursion depth when traversing diagnostic envelopes.
const MAX_JSON_DEPTH: usize = 16;

/// Intermediate parsed diagnostic before mapping line/column positions to byte ranges.
struct RawDiagnostic {
    line: u32,
    col: u32,
    end: Option<(u32, u32)>,
    severity: Severity,
    message: String,
}

/// Precomputed line-start byte offsets for O(1) line lookup and UTF-8-safe range mapping.
struct LineIndex<'a> {
    source: &'a str,
    starts: Vec<usize>,
}

impl<'a> LineIndex<'a> {
    fn new(source: &'a str) -> Self {
        let mut starts = vec![0];
        for (index, byte) in source.bytes().enumerate() {
            if byte == b'\n' {
                starts.push(index + 1);
            }
        }
        Self { source, starts }
    }

    fn line_bounds(&self, line: u32) -> Option<(usize, usize)> {
        let index = usize::try_from(line.saturating_sub(1)).ok()?;
        let raw_start = *self.starts.get(index)?;
        let start = if index == 0 && self.source.starts_with('\u{feff}') {
            '\u{feff}'.len_utf8()
        } else {
            raw_start
        };
        let raw_end = self
            .starts
            .get(index + 1)
            .map_or(self.source.len(), |next| next.saturating_sub(1));
        let end = if raw_end > start
            && self.source.as_bytes().get(raw_end.saturating_sub(1)) == Some(&b'\r')
        {
            raw_end - 1
        } else {
            raw_end
        };
        Some((start, end))
    }

    fn offset(&self, line: u32, col: u32) -> usize {
        let Some((start, end)) = self.line_bounds(line) else {
            return self.source.len();
        };
        let Some(slice) = self.source.get(start..end) else {
            return self.source.len();
        };
        let target = usize::try_from(col.saturating_sub(1)).unwrap_or(usize::MAX);
        slice
            .char_indices()
            .nth(target)
            .map_or(end, |(rel, _)| start + rel)
    }

    fn char_end_on_line(&self, line: u32, start_offset: usize) -> usize {
        let Some((_, end)) = self.line_bounds(line) else {
            return start_offset;
        };
        if start_offset >= end {
            return start_offset;
        }
        self.source
            .get(start_offset..end)
            .and_then(|rest| rest.chars().next())
            .map_or(start_offset, |ch| start_offset + ch.len_utf8())
    }

    fn resolve(&self, raw: RawDiagnostic) -> Diagnostic {
        let line = raw.line.max(1);
        let col = raw.col.max(1);
        let start = self.offset(line, col);
        let end = raw
            .end
            .map(|(end_line, end_col)| self.offset(end_line.max(1), end_col.max(1)))
            .filter(|end_offset| *end_offset > start)
            .unwrap_or_else(|| self.char_end_on_line(line, start));
        let range: Range<usize> = start..end;
        Diagnostic {
            range,
            line,
            col,
            severity: raw.severity,
            message: raw.message,
        }
    }
}

/// Parses diagnostics from both `stdout` and `stderr` of a finished tool run, mapping
/// 1-based line/column positions into UTF-8 byte ranges in `source`.
#[must_use]
pub fn parse_tool_output(
    output: &ToolOutput,
    source: &str,
    format: ToolOutputFormat,
) -> Vec<Diagnostic> {
    let mut raw = Vec::new();
    if !output.stdout.is_empty() {
        let text = String::from_utf8_lossy(&output.stdout);
        collect_text(&text, format, &mut raw, MAX_DIAGNOSTICS);
    }
    if !output.stderr.is_empty() && raw.len() < MAX_DIAGNOSTICS {
        let text = String::from_utf8_lossy(&output.stderr);
        collect_text(&text, format, &mut raw, MAX_DIAGNOSTICS);
    }
    resolve_all(source, raw)
}

/// Parses diagnostics from a single tool output stream (`text`), mapping 1-based line and
/// character column positions into UTF-8 byte ranges in `source`.
#[must_use]
pub fn parse_diagnostics(text: &str, source: &str, format: ToolOutputFormat) -> Vec<Diagnostic> {
    let mut raw = Vec::new();
    collect_text(text, format, &mut raw, MAX_DIAGNOSTICS);
    resolve_all(source, raw)
}

fn resolve_all(source: &str, raw: Vec<RawDiagnostic>) -> Vec<Diagnostic> {
    if raw.is_empty() {
        return Vec::new();
    }
    let index = LineIndex::new(source);
    raw.into_iter().map(|item| index.resolve(item)).collect()
}

fn collect_text(text: &str, format: ToolOutputFormat, out: &mut Vec<RawDiagnostic>, cap: usize) {
    match format {
        ToolOutputFormat::Json => {
            parse_json_stream(text, out, cap);
        }
        ToolOutputFormat::Line => parse_line_stream(text, out, cap),
        ToolOutputFormat::Auto => {
            let trimmed = text.trim_start_matches('\u{feff}').trim_start();
            let looks_json = trimmed.starts_with('[') || trimmed.starts_with('{');
            if !looks_json || !parse_json_stream(trimmed, out, cap) {
                parse_line_stream(text, out, cap);
            }
        }
    }
}

/// Parses a JSON document or newline-delimited JSON stream; returns `true` when at least
/// one valid JSON value was recognised (including an empty array `[]`).
fn parse_json_stream(text: &str, out: &mut Vec<RawDiagnostic>, cap: usize) -> bool {
    let trimmed = text.trim_start_matches('\u{feff}').trim();
    if trimmed.is_empty() {
        return true;
    }
    if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
        collect_json_value(&value, out, cap, 0);
        return true;
    }
    let mut saw_json = false;
    for line in trimmed.lines() {
        if out.len() >= cap {
            break;
        }
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Ok(value) = serde_json::from_str::<Value>(line) {
            saw_json = true;
            collect_json_value(&value, out, cap, 0);
        }
    }
    saw_json
}

/// Extracted 1-based start (and optional end) position from a JSON diagnostic.
struct SpanLocation {
    line: u32,
    col: u32,
    end: Option<(u32, u32)>,
}

fn collect_json_value(value: &Value, out: &mut Vec<RawDiagnostic>, cap: usize, depth: usize) {
    if out.len() >= cap || depth >= MAX_JSON_DEPTH {
        return;
    }
    match value {
        Value::Array(items) => collect_json_array(items, out, cap, depth + 1),
        Value::Object(obj) => collect_json_object(obj, out, cap, depth),
        _ => {}
    }
}

fn collect_json_array(items: &[Value], out: &mut Vec<RawDiagnostic>, cap: usize, depth: usize) {
    for item in items {
        if out.len() >= cap {
            break;
        }
        collect_json_value(item, out, cap, depth);
    }
}

fn collect_json_object(
    obj: &Map<String, Value>,
    out: &mut Vec<RawDiagnostic>,
    cap: usize,
    depth: usize,
) {
    for wrapper in ["diagnostics", "messages"] {
        if let Some(Value::Array(items)) = obj.get(wrapper) {
            collect_json_array(items, out, cap, depth + 1);
            return;
        }
    }
    if let Some(Value::Object(inner)) = obj.get("message") {
        collect_json_object(inner, out, cap, depth + 1);
        return;
    }
    if let Some(diagnostic) = json_object_to_diagnostic(obj) {
        out.push(diagnostic);
    }
}

fn json_object_to_diagnostic(obj: &Map<String, Value>) -> Option<RawDiagnostic> {
    let message = first_str(obj, &["message", "msg", "description"])?
        .trim()
        .to_owned();
    if message.is_empty() {
        return None;
    }
    let span = json_position(obj)?;
    let severity = json_severity(obj);
    Some(RawDiagnostic {
        line: span.line,
        col: span.col,
        end: span.end,
        severity,
        message,
    })
}

fn json_position(obj: &Map<String, Value>) -> Option<SpanLocation> {
    if let Some(Value::Array(spans)) = obj.get("spans") {
        let span = spans
            .iter()
            .filter_map(Value::as_object)
            .find(|span| span.get("is_primary").and_then(Value::as_bool) == Some(true))
            .or_else(|| spans.iter().find_map(Value::as_object))?;
        let line = first_u32(span, &["line_start", "line"])?;
        let col = first_u32(span, &["column_start", "col", "column"]).unwrap_or(1);
        let end = first_u32(span, &["line_end"])
            .map(|end_line| (end_line, first_u32(span, &["column_end"]).unwrap_or(1)));
        return Some(SpanLocation { line, col, end });
    }
    if let Some(Value::Object(location)) = obj.get("location") {
        let line = first_u32(location, &["row", "line"])?;
        let col = first_u32(location, &["column", "col"]).unwrap_or(1);
        let end = obj
            .get("end_location")
            .and_then(Value::as_object)
            .and_then(|end_loc| {
                let end_line = first_u32(end_loc, &["row", "line"])?;
                let end_col = first_u32(end_loc, &["column", "col"]).unwrap_or(1);
                Some((end_line, end_col))
            });
        return Some(SpanLocation { line, col, end });
    }
    let line = first_u32(
        obj,
        &["line", "row", "line_start", "start_line", "startLine"],
    )?;
    let col = first_u32(
        obj,
        &[
            "col",
            "column",
            "column_start",
            "start_col",
            "start_column",
            "startColumn",
        ],
    )
    .unwrap_or(1);
    let end = first_u32(obj, &["end_line", "endLine", "line_end"]).map(|end_line| {
        let end_col =
            first_u32(obj, &["end_col", "end_column", "endColumn", "column_end"]).unwrap_or(1);
        (end_line, end_col)
    });
    Some(SpanLocation { line, col, end })
}

fn json_severity(obj: &Map<String, Value>) -> Severity {
    for key in ["severity", "level", "type"] {
        let Some(value) = obj.get(key) else {
            continue;
        };
        if let Some(text) = value.as_str() {
            return classify_severity_word(text).unwrap_or(Severity::Error);
        }
        if let Some(code) = value.as_u64() {
            return if code <= 1 {
                Severity::Warning
            } else {
                Severity::Error
            };
        }
    }
    Severity::Error
}

fn first_str<'a>(obj: &'a Map<String, Value>, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|key| obj.get(*key).and_then(Value::as_str))
}

fn first_u32(obj: &Map<String, Value>, keys: &[&str]) -> Option<u32> {
    keys.iter()
        .find_map(|key| obj.get(*key).and_then(Value::as_u64))
        .and_then(|value| u32::try_from(value).ok())
}

fn parse_line_stream(text: &str, out: &mut Vec<RawDiagnostic>, cap: usize) {
    for line in text.lines() {
        if out.len() >= cap {
            break;
        }
        let clean = strip_ansi(line);
        let trimmed = clean.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(diagnostic) = parse_single_line(trimmed) {
            out.push(diagnostic);
        }
    }
}

/// Strips ANSI CSI escape sequences (`ESC [ ... final-byte`) when present.
fn strip_ansi(input: &str) -> Cow<'_, str> {
    if !input.contains('\x1b') {
        return Cow::Borrowed(input);
    }
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == 0x1b && bytes.get(index + 1) == Some(&b'[') {
            index += 2;
            while index < bytes.len() && !(0x40..=0x7e).contains(&bytes[index]) {
                index += 1;
            }
            if index < bytes.len() {
                index += 1;
            }
            continue;
        }
        let Some(ch) = input.get(index..).and_then(|rest| rest.chars().next()) else {
            break;
        };
        out.push(ch);
        index += ch.len_utf8();
    }
    Cow::Owned(out)
}

/// Parses `file:line:col: severity: message` (and `file:line: severity: message` / omitted severity).
fn parse_single_line(line: &str) -> Option<RawDiagnostic> {
    let scan_from = windows_drive_prefix_len(line);
    let bytes = line.as_bytes();
    let mut line_only_fallback: Option<(u32, &str)> = None;
    for index in scan_from..bytes.len() {
        if bytes[index] != b':' {
            continue;
        }
        let file = line[..index].trim();
        if file.is_empty() || file.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let after = &line[index + 1..];
        if let Some((line_num, col_num, rest)) = parse_line_col_suffix(after) {
            return build_line_diagnostic(line_num, col_num, rest);
        }
        if line_only_fallback.is_none()
            && let Some((line_num, rest)) = parse_line_only_suffix(after)
        {
            line_only_fallback = Some((line_num, rest));
        }
    }
    let (line_num, rest) = line_only_fallback?;
    build_line_diagnostic(line_num, 1, rest)
}

/// Returns the byte offset past a leading Windows drive prefix (`C:\`, `C:/`, or `\\?\C:\`).
fn windows_drive_prefix_len(line: &str) -> usize {
    let bytes = line.as_bytes();
    if bytes.len() >= 7
        && bytes.starts_with(br"\\?\")
        && bytes[4].is_ascii_alphabetic()
        && bytes[5] == b':'
        && matches!(bytes[6], b'\\' | b'/')
    {
        return 6;
    }
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/')
    {
        return 2;
    }
    0
}

/// Matches `<digits>:<digits>:<rest>` where `<rest>` has non-empty trimmed content.
fn parse_line_col_suffix(after: &str) -> Option<(u32, u32, &str)> {
    let (line_num, rest) = parse_u32_before_colon(after)?;
    let (col_num, rest) = parse_u32_before_colon(rest)?;
    if rest.trim().is_empty() {
        return None;
    }
    Some((line_num, col_num, rest))
}

/// Matches `<digits>: <rest>` (requiring whitespace after `:` so timestamps are not misparsed).
fn parse_line_only_suffix(after: &str) -> Option<(u32, &str)> {
    let (line_num, rest) = parse_u32_before_colon(after)?;
    if !rest.starts_with(char::is_whitespace) || rest.trim().is_empty() {
        return None;
    }
    Some((line_num, rest))
}

fn parse_u32_before_colon(text: &str) -> Option<(u32, &str)> {
    let (digits, rest) = text.split_once(':')?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let value = digits.parse::<u32>().ok()?;
    Some((value, rest))
}

fn build_line_diagnostic(line: u32, col: u32, rest: &str) -> Option<RawDiagnostic> {
    let trimmed = rest.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (severity, message) = split_severity_and_message(trimmed);
    if message.is_empty() {
        return None;
    }
    Some(RawDiagnostic {
        line,
        col,
        end: None,
        severity,
        message,
    })
}

fn split_severity_and_message(text: &str) -> (Severity, String) {
    if let Some((head, tail)) = text.split_once(':')
        && head.len() <= 32
        && let Some((severity, code)) = parse_severity_prefix(head.trim())
    {
        let tail = tail.trim();
        let message = match code {
            Some(code) if !tail.is_empty() => format!("[{code}] {tail}"),
            Some(code) => format!("[{code}]"),
            None => tail.to_owned(),
        };
        return (severity, message);
    }
    (Severity::Error, text.to_owned())
}

fn parse_severity_prefix(head: &str) -> Option<(Severity, Option<&str>)> {
    if let Some((word, rest)) = head.split_once('[') {
        let code = rest.strip_suffix(']')?.trim();
        let severity = classify_severity_word(word.trim())?;
        let code = (!code.is_empty()).then_some(code);
        return Some((severity, code));
    }
    let severity = classify_severity_word(head)?;
    Some((severity, None))
}

fn classify_severity_word(word: &str) -> Option<Severity> {
    match word.to_ascii_lowercase().as_str() {
        "error" | "err" | "fatal" | "critical" | "high" | "e" => Some(Severity::Error),
        "warning" | "warn" | "note" | "info" | "information" | "hint" | "help" | "style"
        | "convention" | "refactor" | "w" => Some(Severity::Warning),
        _ => None,
    }
}
