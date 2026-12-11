//! Sound SIMD byte prefilters for narrow (single-byte and UTF-8) content scans.
//!
//! Every prefilter guarantees zero false negatives for the selected query and narrow decoders;
//! candidate lines are always verified by the exact decoder and matcher.

use std::fmt::Write as _;

use memchr::memmem;
use regex::bytes::{Regex as BytesRegex, RegexBuilder as BytesRegexBuilder};

use super::super::FindQuery;
use super::decode::Decoders;

/// Approximate English/source byte frequencies (lower = rarer, preferred for SIMD prefiltering).
const ASCII_FREQ: [u8; 128] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 120, 200, 0, 0, 120, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 250, 15, 45, 20, 15, 15, 20, 35, 55, 55, 30, 25, 70, 65, 85, 45, 75, 70, 55, 45, 40, 40,
    35, 35, 35, 35, 65, 55, 35, 60, 35, 15, 15, 200, 60, 115, 125, 240, 85, 80, 150, 195, 18, 42,
    145, 100, 190, 205, 85, 12, 175, 185, 220, 110, 45, 75, 25, 70, 14, 30, 25, 30, 10, 95, 10,
    200, 60, 115, 125, 240, 85, 80, 150, 195, 18, 42, 145, 100, 190, 205, 85, 12, 175, 185, 220,
    110, 45, 75, 25, 70, 14, 35, 20, 35, 10, 0,
];

/// Minimum ASCII run length in a non-ASCII needle to prefer ASCII scanning over non-ASCII byte scan.
const MIN_CHUNK_ASCII_RUN: usize = 3;

/// Rarest-byte SIMD case-insensitive finder for pure-ASCII needles.
pub(super) struct AsciiFold {
    needle: Vec<u8>,
    rare_idx: usize,
    rare_lo: u8,
    rare_hi: Option<u8>,
}

impl AsciiFold {
    pub(super) fn new(needle_ascii: &[u8]) -> Self {
        let needle: Vec<u8> = needle_ascii.iter().map(u8::to_ascii_lowercase).collect();
        let rare_idx = rarest_ascii_index(&needle);
        let rare_lo = needle.get(rare_idx).copied().unwrap_or(0);
        let rare_hi = rare_lo
            .is_ascii_lowercase()
            .then(|| rare_lo.to_ascii_uppercase());
        Self {
            needle,
            rare_idx,
            rare_lo,
            rare_hi,
        }
    }

    pub(super) fn len(&self) -> usize {
        self.needle.len()
    }

    /// Finds the first ASCII case-insensitive occurrence of `self.needle` in `hay`.
    pub(super) fn find(&self, hay: &[u8]) -> Option<usize> {
        let len = self.needle.len();
        if len == 0 || hay.len() < len {
            return None;
        }
        if len == 1 {
            return match self.rare_hi {
                Some(hi) => memchr::memchr2(self.rare_lo, hi, hay),
                None => memchr::memchr(self.rare_lo, hay),
            };
        }
        let search = &hay[self.rare_idx..hay.len() - (len - 1 - self.rare_idx)];
        match self.rare_hi {
            Some(hi) => memchr::memchr2_iter(self.rare_lo, hi, search)
                .find(|&start| hay[start..start + len].eq_ignore_ascii_case(&self.needle)),
            None => memchr::memchr_iter(self.rare_lo, search)
                .find(|&start| hay[start..start + len].eq_ignore_ascii_case(&self.needle)),
        }
    }

    /// Visits non-overlapping leftmost-first ASCII case-insensitive match start offsets.
    pub(super) fn visit(&self, hay: &[u8], mut visit: impl FnMut(usize) -> bool) {
        let len = self.needle.len();
        if len == 0 {
            return;
        }
        let mut offset = 0;
        while let Some(rel) = self.find(&hay[offset..]) {
            let start = offset + rel;
            if !visit(start) {
                return;
            }
            offset = start + len;
        }
    }
}

/// Safe contiguous ASCII substring extracted from a non-ASCII needle.
pub(super) enum AsciiRun {
    Exact(Box<memmem::Finder<'static>>),
    Fold(AsciiFold),
}

impl AsciiRun {
    fn len(&self) -> usize {
        match self {
            Self::Exact(finder) => finder.needle().len(),
            Self::Fold(fold) => fold.len(),
        }
    }

    pub(super) fn find(&self, hay: &[u8]) -> Option<usize> {
        match self {
            Self::Exact(finder) => finder.find(hay),
            Self::Fold(fold) => fold.find(hay),
        }
    }
}

/// Chunk-level SIMD prefilter strategy for narrow files.
pub(super) enum Prefilter {
    Empty,
    AsciiLiteral(Box<memmem::Finder<'static>>),
    AsciiFold(AsciiFold),
    AsciiFoldUnicode {
        ascii: AsciiFold,
        non_ascii: BytesRegex,
    },
    NonAscii {
        ascii_run: Option<AsciiRun>,
    },
    RegexBytes {
        regex: BytesRegex,
        reject_cr: bool,
    },
    LineByLine,
}

impl Prefilter {
    /// Builds the fastest sound narrow-file prefilter for `query`.
    pub(super) fn build(query: &FindQuery, regex_pattern: Option<&str>) -> Self {
        if query.hex.is_some() || query.text.is_empty() {
            return Self::Empty;
        }
        if query.regex {
            return regex_pattern.map_or(Self::LineByLine, |pat| {
                build_regex_prefilter(pat, query.case)
            });
        }
        if query.word {
            return build_word_prefilter(query, regex_pattern);
        }
        if query.case {
            return build_literal_prefilter(&query.text);
        }
        build_fold_prefilter(&query.text.to_lowercase())
    }

    /// Cheap whole-line gate used for boundary lines and EOF tail lines.
    pub(super) fn line_may_match(&self, line: &[u8], decoders: Decoders) -> bool {
        match self {
            Self::Empty => false,
            Self::AsciiLiteral(finder) => finder.find(line).is_some(),
            Self::AsciiFold(fold) => fold.find(line).is_some(),
            Self::AsciiFoldUnicode { ascii, non_ascii } => {
                if line.is_ascii() {
                    ascii.find(line).is_some()
                } else {
                    non_ascii.is_match(line)
                }
            }
            Self::NonAscii { ascii_run } => {
                !line.is_ascii()
                    && ascii_run
                        .as_ref()
                        .is_none_or(|run| run.find(line).is_some())
            }
            Self::RegexBytes { regex, reject_cr } => {
                !regex_bytes_sound(line, decoders, *reject_cr) || regex.is_match(line)
            }
            Self::LineByLine => true,
        }
    }

    /// Scans a complete `\n`-terminated narrow chunk, invoking `on_line` only on candidate lines.
    ///
    /// Updates `*line` accurately across skipped lines; stops early if `on_line` returns `false`.
    pub(super) fn scan_chunk(
        &self,
        chunk: &[u8],
        decoders: Decoders,
        line: &mut u64,
        on_line: impl FnMut(&[u8], u64) -> bool,
    ) {
        match self {
            Self::Empty => {}
            Self::AsciiLiteral(finder) => {
                scan_chunk_hits(chunk, line, |s| finder.find(s), |_| true, on_line);
            }
            Self::AsciiFold(fold) => {
                scan_chunk_hits(chunk, line, |s| fold.find(s), |_| true, on_line);
            }
            Self::AsciiFoldUnicode { ascii, non_ascii } if chunk.is_ascii() => {
                scan_chunk_hits(chunk, line, |s| ascii.find(s), |_| true, on_line);
            }
            Self::AsciiFoldUnicode { non_ascii, .. } => {
                scan_chunk_hits(
                    chunk,
                    line,
                    |s| non_ascii.find(s).map(|m| m.start()),
                    |_| true,
                    on_line,
                );
            }
            Self::NonAscii { ascii_run } => {
                scan_non_ascii_chunk(chunk, ascii_run.as_ref(), line, on_line);
            }
            Self::RegexBytes { regex, reject_cr }
                if regex_bytes_sound(chunk, decoders, *reject_cr) =>
            {
                scan_chunk_hits(
                    chunk,
                    line,
                    |s| regex.find(s).map(|m| m.start()),
                    |_| true,
                    on_line,
                );
            }
            Self::RegexBytes { .. } | Self::LineByLine => scan_lines_plain(chunk, line, on_line),
        }
    }
}

fn scan_non_ascii_chunk(
    chunk: &[u8],
    ascii_run: Option<&AsciiRun>,
    line: &mut u64,
    on_line: impl FnMut(&[u8], u64) -> bool,
) {
    if chunk.is_ascii() {
        *line = line.saturating_add(count_newlines(chunk));
        return;
    }
    match ascii_run {
        Some(run) if run.len() >= MIN_CHUNK_ASCII_RUN => {
            scan_chunk_hits(chunk, line, |s| run.find(s), |row| !row.is_ascii(), on_line);
        }
        other => {
            scan_chunk_hits(
                chunk,
                line,
                find_non_ascii,
                |row| other.is_none_or(|run| run.find(row).is_some()),
                on_line,
            );
        }
    }
}

fn scan_chunk_hits(
    chunk: &[u8],
    line: &mut u64,
    mut next_hit: impl FnMut(&[u8]) -> Option<usize>,
    mut verify_line: impl FnMut(&[u8]) -> bool,
    mut on_line: impl FnMut(&[u8], u64) -> bool,
) {
    let mut pos = 0;
    while pos < chunk.len() {
        let Some(rel) = next_hit(&chunk[pos..]) else {
            *line = line.saturating_add(count_newlines(&chunk[pos..]));
            return;
        };
        let hit = pos + rel;
        if hit >= chunk.len() {
            *line = line.saturating_add(count_newlines(&chunk[pos..]));
            return;
        }
        let line_start = memchr::memrchr(b'\n', &chunk[pos..hit]).map_or(pos, |idx| pos + idx + 1);
        let line_end = hit + memchr::memchr(b'\n', &chunk[hit..]).unwrap_or(chunk.len() - hit);
        *line = line.saturating_add(count_newlines(&chunk[pos..line_start]));
        let current = *line;
        *line = line.saturating_add(1);
        let row = &chunk[line_start..line_end];
        if verify_line(row) && !on_line(row, current) {
            return;
        }
        pos = (line_end + 1).min(chunk.len());
    }
}

fn scan_lines_plain(chunk: &[u8], line: &mut u64, mut on_line: impl FnMut(&[u8], u64) -> bool) {
    let mut start = 0;
    for nl in memchr::memchr_iter(b'\n', chunk) {
        let current = *line;
        *line = line.saturating_add(1);
        if !on_line(&chunk[start..nl], current) {
            return;
        }
        start = nl + 1;
    }
}

fn build_literal_prefilter(text: &str) -> Prefilter {
    if text.is_ascii() {
        Prefilter::AsciiLiteral(Box::new(memmem::Finder::new(text.as_bytes()).into_owned()))
    } else {
        Prefilter::NonAscii {
            ascii_run: longest_safe_ascii_run(text, true),
        }
    }
}

fn build_fold_prefilter(lower: &str) -> Prefilter {
    if !lower.is_ascii() {
        return Prefilter::NonAscii {
            ascii_run: longest_safe_ascii_run(lower, false),
        };
    }
    build_ascii_fold_prefilter(lower.as_bytes(), false)
}

fn build_word_prefilter(query: &FindQuery, regex_pattern: Option<&str>) -> Prefilter {
    if !query.text.is_ascii() {
        return regex_pattern.map_or(Prefilter::LineByLine, |pat| {
            build_regex_prefilter(pat, query.case)
        });
    }
    if query.case {
        return Prefilter::AsciiLiteral(Box::new(
            memmem::Finder::new(query.text.as_bytes()).into_owned(),
        ));
    }
    build_ascii_fold_prefilter(query.text.to_ascii_lowercase().as_bytes(), true)
}

fn build_ascii_fold_prefilter(bytes: &[u8], for_regex: bool) -> Prefilter {
    let fold = AsciiFold::new(bytes);
    let needs_unicode = bytes.contains(&b'k')
        || if for_regex {
            bytes.contains(&b's')
        } else {
            bytes.ends_with(b"i")
        };
    if !needs_unicode {
        return Prefilter::AsciiFold(fold);
    }
    match build_unicode_fold_regex(bytes, for_regex) {
        Some(non_ascii) => Prefilter::AsciiFoldUnicode {
            ascii: fold,
            non_ascii,
        },
        None => Prefilter::LineByLine,
    }
}

fn build_regex_prefilter(pattern: &str, case_sensitive: bool) -> Prefilter {
    if pattern.contains(r"\A")
        || pattern.contains(r"\z")
        || pattern.contains(r"\Z")
        || has_inline_flags(pattern)
    {
        return Prefilter::LineByLine;
    }
    let reject_cr = pattern.contains('$');
    match BytesRegexBuilder::new(pattern)
        .case_insensitive(!case_sensitive)
        .multi_line(true)
        .build()
    {
        Ok(regex) => Prefilter::RegexBytes { regex, reject_cr },
        Err(_) => Prefilter::LineByLine,
    }
}

fn has_inline_flags(pattern: &str) -> bool {
    let bytes = pattern.as_bytes();
    let mut at = 0;
    while let Some(rel) = memmem::find(&bytes[at..], b"(?") {
        let next = at + rel + 2;
        if !matches!(bytes.get(next), Some(b':' | b'<' | b'P')) {
            return true;
        }
        at = next;
    }
    false
}

fn regex_bytes_sound(bytes: &[u8], decoders: Decoders, reject_cr: bool) -> bool {
    if reject_cr && memchr::memchr(b'\r', bytes).is_some() {
        return false;
    }
    if bytes.is_ascii() {
        return true;
    }
    decoders.is_utf8_compatible() && std::str::from_utf8(bytes).is_ok()
}

fn build_unicode_fold_regex(needle_lower: &[u8], for_regex: bool) -> Option<BytesRegex> {
    let mut pattern = String::with_capacity(needle_lower.len() * 8);
    for &byte in needle_lower {
        match byte {
            b'k' => pattern.push_str(r"(?:[kK]|\xe2\x84\xaa)"),
            b's' if for_regex => pattern.push_str(r"(?:[sS]|\xc5\xbf)"),
            b'i' if !for_regex => pattern.push_str(r"(?:[iI]|\xc4\xb0)"),
            b'a'..=b'z' => {
                pattern.push('[');
                pattern.push(char::from(byte));
                pattern.push(char::from(byte.to_ascii_uppercase()));
                pattern.push(']');
            }
            _ => {
                let _ = write!(pattern, "\\x{byte:02x}");
            }
        }
    }
    BytesRegexBuilder::new(&pattern).unicode(false).build().ok()
}

fn longest_safe_ascii_run(text: &str, case_sensitive: bool) -> Option<AsciiRun> {
    let bytes = text.as_bytes();
    let mut best: &[u8] = &[];
    let mut start = 0;
    while start < bytes.len() {
        while start < bytes.len() && !is_safe_ascii(bytes[start], case_sensitive) {
            start += 1;
        }
        let mut end = start;
        while end < bytes.len() && is_safe_ascii(bytes[end], case_sensitive) {
            end += 1;
        }
        if end - start > best.len() {
            best = &bytes[start..end];
        }
        start = end;
    }
    if best.is_empty() {
        return None;
    }
    Some(if case_sensitive {
        AsciiRun::Exact(Box::new(memmem::Finder::new(best).into_owned()))
    } else {
        AsciiRun::Fold(AsciiFold::new(best))
    })
}

fn is_safe_ascii(byte: u8, case_sensitive: bool) -> bool {
    byte.is_ascii() && (case_sensitive || !matches!(byte.to_ascii_lowercase(), b'i' | b'k'))
}

fn rarest_ascii_index(needle: &[u8]) -> usize {
    let mut best_idx = 0;
    let mut best_score = u16::MAX;
    for (idx, &byte) in needle.iter().enumerate() {
        let base = u16::from(ASCII_FREQ.get(usize::from(byte)).copied().unwrap_or(255));
        let score = if byte.is_ascii_lowercase() {
            base + 24
        } else {
            base
        };
        if score < best_score {
            best_score = score;
            best_idx = idx;
        }
    }
    best_idx
}

/// Counts LF bytes using `memchr`'s runtime-dispatched AVX2/SSE2 SIMD scanner.
fn count_newlines(bytes: &[u8]) -> u64 {
    u64::try_from(memchr::memchr_iter(b'\n', bytes).count()).unwrap_or(u64::MAX)
}

/// Finds the first byte `>= 0x80` using 64-bit word masking.
fn find_non_ascii(bytes: &[u8]) -> Option<usize> {
    const HIGH_BITS: u64 = 0x8080_8080_8080_8080;
    let (chunks, remainder) = bytes.as_chunks::<8>();
    for (idx, &chunk) in chunks.iter().enumerate() {
        if (u64::from_ne_bytes(chunk) & HIGH_BITS) != 0 {
            let offset = chunk.iter().position(|&b| b >= 0x80).unwrap_or(0);
            return Some(idx * 8 + offset);
        }
    }
    let base = chunks.len() * 8;
    remainder
        .iter()
        .position(|&b| b >= 0x80)
        .map(|offset| base + offset)
}
