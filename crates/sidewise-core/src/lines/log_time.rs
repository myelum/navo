//! Log line timestamp parsing and inter-line time delta formatting.
//!
//! Pure, zero-I/O parser supporting ISO-8601 / RFC-3339, slash/dot date-time, time-of-day
//! `HH:MM:SS[.frac]`, and JSONL/kv numeric Unix epochs so the viewer can annotate deltas
//! between visible lines in microseconds.

/// Prefix length scanned for a timestamp on one log line.
const SCAN_PREFIX: usize = 512;
const NS_PER_SEC: i128 = 1_000_000_000;
const NS_PER_MS: i128 = 1_000_000;
const NS_PER_US: i128 = 1_000;
const SECS_PER_DAY: i128 = 86_400;

/// Parsed timestamp from a log line, distinguishing absolute epoch instants from time-of-day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogTimestamp {
    /// Nanoseconds since Unix epoch (1970-01-01T00:00:00Z).
    EpochNs(i128),
    /// Nanoseconds since midnight for time-only log lines (`HH:MM:SS[.frac]`).
    TimeOfDayNs(i64),
}

/// Returns the signed nanosecond delta from `prev` to `curr`, or `None` when formats differ.
#[must_use]
pub fn delta_ns(prev: LogTimestamp, curr: LogTimestamp) -> Option<i128> {
    match (prev, curr) {
        (LogTimestamp::EpochNs(a), LogTimestamp::EpochNs(b)) => Some(b - a),
        (LogTimestamp::TimeOfDayNs(a), LogTimestamp::TimeOfDayNs(b)) => {
            Some(i128::from(b) - i128::from(a))
        }
        _ => None,
    }
}

/// Computes nanosecond deltas between consecutive timestamped lines in `lines`.
///
/// The first timestamped line and lines without a timestamp produce `None`; untimestamped
/// lines do not break the delta chain between surrounding timestamped lines.
#[must_use]
pub fn line_deltas<'a>(lines: impl IntoIterator<Item = &'a str>) -> Vec<Option<i128>> {
    let mut prev: Option<LogTimestamp> = None;
    lines
        .into_iter()
        .map(|line| {
            let ts = parse_log_timestamp(line)?;
            let diff = prev.and_then(|before| delta_ns(before, ts));
            prev = Some(ts);
            diff
        })
        .collect()
}

/// Formats a signed nanosecond delta as a compact, human-readable string (e.g. `+250ms`, `+1.25s`).
#[must_use]
pub fn format_log_delta(delta: i128) -> String {
    if delta == 0 {
        return "+0ms".to_owned();
    }
    let sign = if delta < 0 { '-' } else { '+' };
    let abs = delta.unsigned_abs();
    if abs < 1_000 {
        return format!("{sign}{abs}ns");
    }
    if abs < 1_000_000 {
        return format!("{sign}{}µs", abs / 1_000);
    }
    if abs < 1_000_000_000 {
        return format!("{sign}{}ms", abs / 1_000_000);
    }
    let secs = abs / 1_000_000_000;
    if secs < 60 {
        let ms = (abs % 1_000_000_000) / 1_000_000;
        return if ms == 0 {
            format!("{sign}{secs}s")
        } else if ms.is_multiple_of(10) {
            format!("{sign}{secs}.{:02}s", ms / 10)
        } else {
            format!("{sign}{secs}.{ms:03}s")
        };
    }
    if secs < 3_600 {
        return format!("{sign}{}m{:02}s", secs / 60, secs % 60);
    }
    let hours = secs / 3_600;
    let mins = (secs % 3_600) / 60;
    format!("{sign}{hours}h{mins:02}m")
}

/// Extracts the first recognised timestamp from a log or JSONL line, or `None`.
#[must_use]
pub fn parse_log_timestamp(line: &str) -> Option<LogTimestamp> {
    let mut end = line.len().min(SCAN_PREFIX);
    while end > 0 && !line.is_char_boundary(end) {
        end -= 1;
    }
    let bytes = &line.as_bytes()[..end];
    if let Some(ts) = scan_date_time(bytes) {
        return Some(ts);
    }
    if let Some(ts) = scan_numeric_epoch(bytes) {
        return Some(ts);
    }
    scan_time_only(bytes)
}

/// Scans `bytes` for a full `YYYY[-/.]MM[-/.]DD[T ]HH:MM:SS[.frac][Z|±HH[:]MM]` timestamp.
fn scan_date_time(bytes: &[u8]) -> Option<LogTimestamp> {
    let mut at = 0;
    while at + 19 <= bytes.len() {
        if bytes[at].is_ascii_digit()
            && (at == 0 || !bytes[at - 1].is_ascii_alphanumeric())
            && let Some(ts) = parse_date_time_at(bytes, at)
        {
            return Some(ts);
        }
        at += 1;
    }
    None
}

/// Parses a full date + time starting at `at`.
fn parse_date_time_at(bytes: &[u8], at: usize) -> Option<LogTimestamp> {
    let year = digits4(bytes, at)?;
    let sep = *bytes.get(at + 4)?;
    if !matches!(sep, b'-' | b'/' | b'.') || bytes.get(at + 7) != Some(&sep) {
        return None;
    }
    let month = digits2(bytes, at + 5)?;
    let day = digits2(bytes, at + 8)?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    if !matches!(bytes.get(at + 10), Some(b'T' | b't' | b' ')) {
        return None;
    }
    let (day_ns, after_time) = parse_hms_at(bytes, at + 11)?;
    let tz_secs = parse_tz_offset(bytes, after_time);
    let days = days_from_civil(i64::from(year), month, day);
    let total_ns = i128::from(days) * SECS_PER_DAY * NS_PER_SEC + i128::from(day_ns)
        - i128::from(tz_secs) * NS_PER_SEC;
    Some(LogTimestamp::EpochNs(total_ns))
}

/// Scans `bytes` for a standalone `HH:MM:SS[.frac]` time-of-day timestamp.
fn scan_time_only(bytes: &[u8]) -> Option<LogTimestamp> {
    let mut at = 0;
    while at + 8 <= bytes.len() {
        if bytes[at].is_ascii_digit()
            && (at == 0 || !bytes[at - 1].is_ascii_alphanumeric())
            && let Some((day_ns, end)) = parse_hms_at(bytes, at)
            && bytes.get(end).is_none_or(|&b| !b.is_ascii_alphanumeric())
        {
            return Some(LogTimestamp::TimeOfDayNs(day_ns));
        }
        at += 1;
    }
    None
}

/// Parses `HH:MM:SS[.frac]` starting at `at`, returning `(nanos_since_midnight, end_index)`.
fn parse_hms_at(bytes: &[u8], at: usize) -> Option<(i64, usize)> {
    let hour = digits2(bytes, at)?;
    if hour > 23 || bytes.get(at + 2) != Some(&b':') {
        return None;
    }
    let minute = digits2(bytes, at + 3)?;
    if minute > 59 || bytes.get(at + 5) != Some(&b':') {
        return None;
    }
    let second = digits2(bytes, at + 6)?;
    if second > 59 {
        return None;
    }
    let (frac_ns, end) = parse_fraction_ns(bytes, at + 8);
    let secs = i64::from(hour) * 3_600 + i64::from(minute) * 60 + i64::from(second);
    Some((secs * 1_000_000_000 + frac_ns, end))
}

/// Parses an optional `[.,]digits` fractional second into nanoseconds (`0..1_000_000_000`).
fn parse_fraction_ns(bytes: &[u8], at: usize) -> (i64, usize) {
    if !matches!(bytes.get(at), Some(b'.' | b',')) {
        return (0, at);
    }
    let mut ns = 0i64;
    let mut scale = 100_000_000i64;
    let mut count = 0usize;
    while let Some(&b) = bytes.get(at + 1 + count) {
        if !b.is_ascii_digit() {
            break;
        }
        if scale > 0 {
            ns += i64::from(b - b'0') * scale;
            scale /= 10;
        }
        count += 1;
    }
    if count == 0 {
        (0, at)
    } else {
        (ns, at + 1 + count)
    }
}

/// Parses an optional timezone offset (`Z`, `+HH:MM`, `-HHMM`) into signed seconds east of UTC.
fn parse_tz_offset(bytes: &[u8], at: usize) -> i64 {
    let Some(&sign_byte) = bytes.get(at) else {
        return 0;
    };
    if matches!(sign_byte, b'Z' | b'z') {
        return 0;
    }
    let sign = match sign_byte {
        b'+' => 1i64,
        b'-' => -1i64,
        _ => return 0,
    };
    let Some(hours) = digits2(bytes, at + 1) else {
        return 0;
    };
    let min_at = if bytes.get(at + 3) == Some(&b':') {
        at + 4
    } else {
        at + 3
    };
    let Some(mins) = digits2(bytes, min_at) else {
        return 0;
    };
    if hours > 23 || mins > 59 {
        return 0;
    }
    sign * (i64::from(hours) * 3_600 + i64::from(mins) * 60)
}

/// Scans `bytes` for a JSONL or `key=value` numeric Unix timestamp (`ts`, `time`, `timestamp`).
fn scan_numeric_epoch(bytes: &[u8]) -> Option<LogTimestamp> {
    let keys: [&[u8]; 4] = [b"timestamp", b"time", b"ts", b"@timestamp"];
    for key in keys {
        if let Some(after) = find_key_value_start(bytes, key)
            && let Some(ts) = parse_epoch_number(bytes, after)
        {
            return Some(ts);
        }
    }
    None
}

/// Finds the start of the value immediately following `key` + `:` or `=` (optionally quoted).
fn find_key_value_start(bytes: &[u8], key: &[u8]) -> Option<usize> {
    let mut at = 0;
    while at + key.len() < bytes.len() {
        let boundary_ok = at == 0 || !bytes[at - 1].is_ascii_alphanumeric();
        if boundary_ok && bytes[at..at + key.len()].eq_ignore_ascii_case(key) {
            let mut cursor = at + key.len();
            if bytes.get(cursor) == Some(&b'"') {
                cursor += 1;
            }
            while bytes.get(cursor).is_some_and(|&b| b == b' ' || b == b'\t') {
                cursor += 1;
            }
            if matches!(bytes.get(cursor), Some(b':' | b'=')) {
                cursor += 1;
                while bytes.get(cursor).is_some_and(|&b| b == b' ' || b == b'\t') {
                    cursor += 1;
                }
                return Some(cursor);
            }
        }
        at += 1;
    }
    None
}

/// Parses a Unix epoch integer or decimal (seconds, ms, µs, or ns) starting at `at`.
fn parse_epoch_number(bytes: &[u8], at: usize) -> Option<LogTimestamp> {
    let mut end = at;
    while bytes.get(end).is_some_and(u8::is_ascii_digit) {
        end += 1;
    }
    let digits = end - at;
    if !(9..=19).contains(&digits) {
        return None;
    }
    let whole: i128 = std::str::from_utf8(&bytes[at..end]).ok()?.parse().ok()?;
    let (frac_ns, after) = parse_fraction_ns(bytes, end);
    if bytes.get(after).is_some_and(u8::is_ascii_alphanumeric) {
        return None;
    }
    let ns = match digits {
        9..=10 => whole * NS_PER_SEC + i128::from(frac_ns),
        11..=13 => whole * NS_PER_MS,
        14..=16 => whole * NS_PER_US,
        17..=19 => whole,
        _ => return None,
    };
    Some(LogTimestamp::EpochNs(ns))
}

/// Converts a proleptic Gregorian date to days since 1970-01-01 (Howard Hinnant's algorithm).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = (y - era * 400) as u64;
    let m = u64::from(month);
    let d = u64::from(day);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

/// Reads two ASCII digits at `at`.
fn digits2(bytes: &[u8], at: usize) -> Option<u32> {
    let pair = bytes.get(at..at + 2)?;
    if !pair.iter().all(u8::is_ascii_digit) {
        return None;
    }
    Some(u32::from(pair[0] - b'0') * 10 + u32::from(pair[1] - b'0'))
}

/// Reads four ASCII digits at `at`.
fn digits4(bytes: &[u8], at: usize) -> Option<u32> {
    let high = digits2(bytes, at)?;
    let low = digits2(bytes, at + 2)?;
    Some(high * 100 + low)
}
