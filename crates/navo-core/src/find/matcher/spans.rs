//! Byte ranges of the matches inside one line of text, for UI highlighting.
//!
//! Every range lands on a UTF-8 char boundary of the caller's text, so the UI can slice it.

use std::ops::Range;

use aho_corasick::AhoCorasick;
use memchr::memmem;

use super::{Compiled, Kind};

/// Minimum hex digits of the byte offset that prefixes a formatted hex row.
const ROW_PREFIX: usize = 8;
/// Bytes one formatted hex byte takes: two digits and a leading space.
const ROW_BYTE: usize = 3;
/// Bytes one full formatted hex row carries before it wraps to the next row.
const ROW_BYTES: usize = 16;
/// Chunk size for bounded first-match case-folded scans on very long lines.
const FOLD_CHUNK_BYTES: usize = 2048;

impl Compiled {
    /// Collects the byte ranges of every match in `text`, replacing `out`.
    ///
    /// Mirrors [`Compiled`]'s scanner: literal and folded text, regex, and the byte pairs of a
    /// formatted hex row. An empty query pushes nothing.
    pub fn spans(&self, text: &str, out: &mut Vec<Range<usize>>) {
        out.clear();
        match &self.kind {
            Kind::Empty => {}
            Kind::Literal(finder) => push_literal(text, finder, out),
            Kind::Fold { ascii, unicode } => {
                if let Some(fold) = ascii.as_ref().filter(|_| text.is_ascii()) {
                    push_ascii_folded(fold, text, out);
                } else {
                    push_folded(unicode, text, out);
                }
            }
            Kind::Regex(regex) => out.extend(regex.find_iter(text).map(|found| found.range())),
            Kind::Bytes(needle) => push_hex_row(text, needle, out),
        }
    }

    /// Returns the byte range of the first match in `text` without scanning the rest of the line.
    #[must_use]
    pub fn first_span(&self, text: &str) -> Option<Range<usize>> {
        match &self.kind {
            Kind::Empty => None,
            Kind::Literal(finder) => {
                let len = finder.needle().len();
                (len > 0)
                    .then(|| finder.find(text.as_bytes()).map(|start| start..start + len))
                    .flatten()
            }
            Kind::Fold { ascii, unicode } => {
                if let Some(fold) = ascii.as_ref().filter(|_| text.is_ascii()) {
                    fold.find(text.as_bytes())
                        .map(|start| start..start + fold.len())
                } else {
                    first_folded(unicode, text)
                }
            }
            Kind::Regex(regex) => regex.find(text).map(|found| found.range()),
            Kind::Bytes(needle) => {
                let mut out = Vec::new();
                push_hex_row(text, needle, &mut out);
                out.into_iter().next()
            }
        }
    }
}

/// Returns the first case-folded match in `text`, scanning in bounded chunks on long lines.
fn first_folded(matcher: &AhoCorasick, text: &str) -> Option<Range<usize>> {
    let max_pat = matcher.max_pattern_len();
    if max_pat == 0 {
        return None;
    }
    if text.len() <= FOLD_CHUNK_BYTES || max_pat.saturating_mul(4) >= FOLD_CHUNK_BYTES {
        return first_folded_slice(matcher, text);
    }
    let overlap_chars = max_pat.saturating_sub(1);
    let mut chunk_start = 0;
    while chunk_start < text.len() {
        let target = chunk_start.saturating_add(FOLD_CHUNK_BYTES).min(text.len());
        let chunk_end = text.floor_char_boundary(target);
        let chunk_end = if chunk_end <= chunk_start {
            char_end(text, chunk_start)
        } else {
            chunk_end
        };
        if let Some(range) = first_folded_slice(matcher, &text[chunk_start..chunk_end]) {
            return Some((chunk_start + range.start)..(chunk_start + range.end));
        }
        if chunk_end >= text.len() {
            break;
        }
        let next_start = rewind_chars(&text[chunk_start..chunk_end], overlap_chars)
            .map_or(chunk_end, |offset| chunk_start + offset);
        chunk_start = if next_start > chunk_start {
            next_start
        } else {
            chunk_end
        };
    }
    None
}

fn first_folded_slice(matcher: &AhoCorasick, text: &str) -> Option<Range<usize>> {
    let mut folded = String::with_capacity(text.len());
    let mut starts = Vec::with_capacity(text.len());
    for (offset, character) in text.char_indices() {
        for lower in character.to_lowercase() {
            folded.push(lower);
            starts.resize(folded.len(), offset);
        }
    }
    let found = matcher.find(&folded)?;
    Some(folded_span(text, &starts, found))
}

fn folded_span(text: &str, starts: &[usize], found: aho_corasick::Match) -> Range<usize> {
    let start = starts[found.start()];
    if found.is_empty() {
        return start..start;
    }
    let last_start = starts[found.end() - 1];
    let end = match starts.get(found.end()).copied() {
        Some(next) if next > last_start => next,
        _ => char_end(text, last_start),
    };
    start..end
}

fn rewind_chars(slice: &str, count: usize) -> Option<usize> {
    if count == 0 {
        return None;
    }
    slice
        .char_indices()
        .rev()
        .nth(count.saturating_sub(1))
        .map(|(offset, _)| offset)
}

/// Pushes a range per literal occurrence, matching whole bytes only.
fn push_literal(text: &str, finder: &memmem::Finder<'static>, out: &mut Vec<Range<usize>>) {
    let len = finder.needle().len();
    if len == 0 {
        return;
    }
    out.extend(
        finder
            .find_iter(text.as_bytes())
            .map(|start| start..start + len),
    );
}

/// Pushes a range per ASCII case-folded occurrence without allocating.
fn push_ascii_folded(fold: &super::prefilter::AsciiFold, text: &str, out: &mut Vec<Range<usize>>) {
    let len = fold.len();
    fold.visit(text.as_bytes(), |start| {
        out.push(start..start + len);
        true
    });
}

/// Pushes a range per case-folded occurrence, mapped back to `text`'s char boundaries.
fn push_folded(matcher: &AhoCorasick, text: &str, out: &mut Vec<Range<usize>>) {
    let mut folded = String::with_capacity(text.len());
    let mut starts = Vec::with_capacity(text.len());
    for (offset, character) in text.char_indices() {
        for lower in character.to_lowercase() {
            folded.push(lower);
            starts.resize(folded.len(), offset);
        }
    }
    for found in matcher.find_iter(&folded) {
        let span = folded_span(text, &starts, found);
        if let Some(last) = out.last_mut()
            && span.start < last.end
        {
            last.end = last.end.max(span.end);
        } else {
            out.push(span);
        }
    }
}

/// The exclusive end offset of the char that starts at `start`, or `start` at the text end.
fn char_end(text: &str, start: usize) -> usize {
    text[start..]
        .chars()
        .next()
        .map_or(start, |character| start + character.len_utf8())
}

/// Pushes a range per needle occurrence among the byte pairs of a formatted hex row.
///
/// `bytes.rs` writes one row per match, starting on the row where the match begins, so a needle
/// either fits inside that row or continues past the last byte of a full 16-byte row.
fn push_hex_row(text: &str, needle: &[u8], out: &mut Vec<Range<usize>>) {
    let Some(first) = row_bytes_start(text) else {
        return;
    };
    if needle.is_empty() {
        return;
    }
    let pattern = hex_pattern(needle);
    let len = row_len(text, first);
    let mut index = 0;
    while index < len {
        let take = needle.len().min(len - index);
        let whole = take == needle.len();
        let wraps = len == ROW_BYTES && !whole;
        let width = take * ROW_BYTE - 1;
        let text_at = token_span(text, first, index, take);
        if (whole || wraps) && text_at == pattern.get(..width) {
            let start = first + index * ROW_BYTE;
            out.push(start..start + width);
            index += take;
        } else {
            index += 1;
        }
    }
}

/// The text of `take` byte pairs starting at byte pair `index` of the row that starts at `first`.
fn token_span(text: &str, first: usize, index: usize, take: usize) -> Option<&[u8]> {
    let start = first + index * ROW_BYTE;
    text.as_bytes().get(start..start + take * ROW_BYTE - 1)
}

/// The number of byte pairs written in the formatted hex row that starts at `first`.
fn row_len(text: &str, first: usize) -> usize {
    let Some(rest) = text.as_bytes().get(first..) else {
        return 0;
    };
    rest.chunks(ROW_BYTE)
        .take_while(|chunk| chunk.len() >= 2 && chunk[..2].iter().all(u8::is_ascii_hexdigit))
        .count()
}

/// The offset of the first byte pair in a `"XXXXXXXX  4D 5A"` row, when the row has that shape.
///
/// `bytes.rs` writes at least 8 hex digits, so rows past 4 GiB keep their 9 or more digits.
fn row_bytes_start(text: &str) -> Option<usize> {
    let digits = text.bytes().take_while(u8::is_ascii_hexdigit).count();
    if digits < ROW_PREFIX || !text.get(digits..)?.starts_with("  ") {
        return None;
    }
    Some(digits + 2)
}

/// The upper-case `"4D 5A"` form of `needle`, as a formatted hex row writes it.
fn hex_pattern(needle: &[u8]) -> Vec<u8> {
    const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
    let mut pattern = Vec::with_capacity(needle.len() * ROW_BYTE);
    for byte in needle {
        if !pattern.is_empty() {
            pattern.push(b' ');
        }
        pattern.push(DIGITS[usize::from(byte >> 4)]);
        pattern.push(DIGITS[usize::from(byte & 0x0F)]);
    }
    pattern
}
