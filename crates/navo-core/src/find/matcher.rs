use std::borrow::Cow;
use std::cell::RefCell;
use std::io::{self, Read};
use std::sync::atomic::{AtomicBool, Ordering};

use aho_corasick::AhoCorasick;
use encoding_rs::UTF_16BE;
use memchr::memmem;
use regex::{Regex, RegexBuilder};

use super::{FindQuery, NameFilter};
use decode::{Decoders, bom_len, snippet};
use prefilter::{AsciiFold, Prefilter};

mod bytes;
mod decode;
mod prefilter;
mod spans;

#[cfg(test)]
pub(in crate::find) use decode::{chunk_growths, reset_chunk_growths};

const CHUNK: usize = 1024 * 1024;
const PROBE: usize = 8192;
const HIT_LIMIT: usize = 1000;

thread_local! {
    static CHUNK_BUFFER: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

pub struct Compiled {
    kind: Kind,
    prefilter: Prefilter,
    name: Option<NameFilter>,
    decoders: Decoders,
}

enum Kind {
    Empty,
    Literal(Box<memmem::Finder<'static>>),
    Fold {
        ascii: Option<AsciiFold>,
        unicode: AhoCorasick,
    },
    Regex(Regex),
    Bytes(Vec<u8>),
}

impl Compiled {
    /// Compiles a find query into a matcher, rejecting invalid token combinations.
    pub fn new(query: &FindQuery) -> Result<Self, String> {
        validate_query(query)?;
        let (kind, prefilter) = compile_kind(query)?;
        let name = query.name.as_deref().map(NameFilter::new).transpose()?;
        Ok(Self {
            kind,
            prefilter,
            name,
            decoders: Decoders::new(&query.encodings),
        })
    }

    /// The `name:` filter, when the query has one.
    #[must_use]
    pub fn name_filter(&self) -> Option<&NameFilter> {
        self.name.as_ref()
    }

    /// Whether matching this query requires reading file contents.
    #[must_use]
    pub fn needs_scan(&self) -> bool {
        !matches!(self.kind, Kind::Empty)
    }

    fn visit(&self, text: &str, fold: &mut FoldScratch, mut visit: impl FnMut(usize) -> bool) {
        match &self.kind {
            Kind::Empty | Kind::Bytes(_) => {}
            Kind::Literal(finder) => {
                finder.find_iter(text.as_bytes()).all(visit);
            }
            Kind::Regex(regex) => {
                regex.find_iter(text).all(|found| visit(found.start()));
            }
            Kind::Fold { ascii, unicode } => {
                if let Some(fast) = ascii.as_ref().filter(|_| text.is_ascii()) {
                    fast.visit(text.as_bytes(), visit);
                } else {
                    visit_folded(unicode, text, fold, visit);
                }
            }
        }
    }
}

fn validate_query(query: &FindQuery) -> Result<(), String> {
    if query.hex.is_some() {
        if query.regex || query.word {
            return Err("hex: cannot be combined with re: or word:".to_owned());
        }
        if !query.text.is_empty() {
            return Err("hex: cannot be combined with text".to_owned());
        }
    }
    if query.invert && query.text.is_empty() {
        return Err("not: needs text to look for".to_owned());
    }
    Ok(())
}

fn compile_kind(query: &FindQuery) -> Result<(Kind, Prefilter), String> {
    if let Some(hex) = &query.hex {
        let kind = if hex.is_empty() {
            Kind::Empty
        } else {
            Kind::Bytes(hex.clone())
        };
        return Ok((kind, Prefilter::Empty));
    }
    if query.text.is_empty() {
        return Ok((Kind::Empty, Prefilter::Empty));
    }
    if query.word || query.regex {
        let pattern = match (query.word, query.regex) {
            (false, _) => Cow::Borrowed(query.text.as_str()),
            (true, true) => Cow::Owned(format!(r"\b(?:{})\b", query.text)),
            (true, false) => Cow::Owned(format!(r"\b(?:{})\b", regex::escape(&query.text))),
        };
        let regex = RegexBuilder::new(&pattern)
            .case_insensitive(!query.case)
            .build()
            .map_err(|error| error.to_string())?;
        let prefilter = Prefilter::build(query, Some(&pattern));
        return Ok((Kind::Regex(regex), prefilter));
    }
    if query.case {
        let finder = Box::new(memmem::Finder::new(query.text.as_bytes()).into_owned());
        let prefilter = Prefilter::build(query, None);
        return Ok((Kind::Literal(finder), prefilter));
    }
    let lower = query.text.to_lowercase();
    let ascii = lower.is_ascii().then(|| AsciiFold::new(lower.as_bytes()));
    let unicode = AhoCorasick::new([lower]).map_err(|error| error.to_string())?;
    let prefilter = Prefilter::build(query, None);
    Ok((Kind::Fold { ascii, unicode }, prefilter))
}

/// Reusable folding buffers, cleared per line so they never reallocate per line.
#[derive(Default)]
struct FoldScratch {
    folded: String,
    offsets: Vec<usize>,
}

fn visit_folded(
    matcher: &AhoCorasick,
    text: &str,
    scratch: &mut FoldScratch,
    mut visit: impl FnMut(usize) -> bool,
) {
    scratch.folded.clear();
    scratch.offsets.clear();
    for (offset, character) in text.char_indices() {
        for lower in character.to_lowercase() {
            scratch.folded.push(lower);
            scratch.offsets.resize(scratch.folded.len(), offset);
        }
    }
    for found in matcher.find_iter(&scratch.folded) {
        if !visit(scratch.offsets[found.start()]) {
            break;
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineHit {
    pub line: u64,
    pub column: u32,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skip {
    Binary,
    Cancelled,
    Document,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileHits {
    pub hits: Vec<LineHit>,
    pub total: u32,
    pub skipped: Option<Skip>,
}

pub fn scan(
    mut reader: impl Read,
    compiled: &Compiled,
    cancel: &AtomicBool,
) -> io::Result<FileHits> {
    if let Kind::Bytes(needle) = &compiled.kind {
        return bytes::scan_bytes(reader, needle, cancel);
    }
    let mut head = [0u8; PROBE];
    let mut filled = 0;
    while filled < head.len() && !cancel.load(Ordering::Relaxed) {
        let count = read_chunk(&mut reader, &mut head[filled..])?;
        if count == 0 {
            break;
        }
        filled += count;
    }
    let head = &head[..filled];
    let mut scanner = Scanner::new(head, compiled, cancel);
    if scanner.cancelled() || scanner.is_binary(head) {
        return Ok(scanner.found);
    }
    let skip = bom_len(head);
    scanner.push(&head[skip..]);
    CHUNK_BUFFER.with(|cell| {
        let mut fallback = Vec::new();
        let mut shared = cell.try_borrow_mut().ok();
        let buffer: &mut Vec<u8> = match shared.as_mut() {
            Some(guard) => {
                prepare_chunk(guard);
                guard
            }
            None => {
                fallback.resize(CHUNK, 0);
                &mut fallback
            }
        };
        while !scanner.cancelled() {
            let count = read_chunk(&mut reader, buffer)?;
            if count == 0 {
                scanner.finish();
                scanner.cancelled();
                break;
            }
            scanner.push(&buffer[..count]);
        }
        Ok::<(), io::Error>(())
    })?;
    Ok(scanner.found)
}

/// Grows the reused chunk buffer to `CHUNK`, counting capacity growths in tests.
fn prepare_chunk(buffer: &mut Vec<u8>) {
    if buffer.capacity() < CHUNK {
        #[cfg(test)]
        decode::note_chunk_growth();
    }
    if buffer.len() < CHUNK {
        buffer.resize(CHUNK, 0);
    }
}

pub(super) fn read_chunk(reader: &mut impl Read, buffer: &mut [u8]) -> io::Result<usize> {
    loop {
        match reader.read(buffer) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            result => return result,
        }
    }
}

struct Scanner<'a> {
    compiled: &'a Compiled,
    cancel: &'a AtomicBool,
    wide: Option<&'static encoding_rs::Encoding>,
    decoders: Decoders,
    fold: FoldScratch,
    seen: Vec<u32>,
    pending: Vec<u8>,
    line: u64,
    found: FileHits,
}

impl<'a> Scanner<'a> {
    fn new(head: &[u8], compiled: &'a Compiled, cancel: &'a AtomicBool) -> Self {
        let wide = compiled.decoders.wide_from_head(head);
        Self {
            compiled,
            cancel,
            wide,
            decoders: compiled.decoders,
            fold: FoldScratch::default(),
            seen: Vec::new(),
            pending: Vec::new(),
            line: 1,
            found: FileHits::default(),
        }
    }

    fn cancelled(&mut self) -> bool {
        if !self.cancel.load(Ordering::Relaxed) {
            return false;
        }
        self.found.skipped = Some(Skip::Cancelled);
        true
    }

    fn is_binary(&mut self, head: &[u8]) -> bool {
        if self.wide.is_none() && memchr::memchr(0, head).is_some() {
            self.found.skipped = Some(Skip::Binary);
            return true;
        }
        false
    }

    fn push(&mut self, bytes: &[u8]) {
        if self.wide.is_some() {
            self.push_wide(bytes);
            return;
        }
        if bytes.is_empty() {
            return;
        }
        let Some(first_nl) = memchr::memchr(b'\n', bytes) else {
            self.pending.extend_from_slice(bytes);
            return;
        };
        self.flush_first_line(&bytes[..first_nl]);
        if self.cancelled() {
            return;
        }
        let rest = &bytes[first_nl + 1..];
        let Some(last_nl) = memchr::memrchr(b'\n', rest) else {
            self.pending.extend_from_slice(rest);
            return;
        };
        self.scan_narrow_chunk(&rest[..=last_nl]);
        if !self.cancelled() {
            self.pending.extend_from_slice(&rest[last_nl + 1..]);
        }
    }

    fn flush_first_line(&mut self, prefix: &[u8]) {
        if self.pending.is_empty() {
            self.record_narrow_line(prefix);
        } else {
            self.pending.extend_from_slice(prefix);
            let pending = std::mem::take(&mut self.pending);
            self.record_narrow_line(&pending);
            self.pending = pending;
            self.pending.clear();
        }
        self.line = self.line.saturating_add(1);
    }

    fn scan_narrow_chunk(&mut self, chunk: &[u8]) {
        let mut line = self.line;
        self.compiled
            .prefilter
            .scan_chunk(chunk, self.decoders, &mut line, |row, line_no| {
                self.line = line_no;
                self.record_line(row);
                !self.cancelled()
            });
        self.line = line;
    }

    fn push_wide(&mut self, bytes: &[u8]) {
        const UNIT: usize = 2;
        let previous = self.pending.len() / UNIT * UNIT;
        self.pending.extend_from_slice(bytes);
        let pending = std::mem::take(&mut self.pending);
        let mut start = 0;
        let target = if self.wide == Some(UTF_16BE) {
            [0, 10]
        } else {
            [10, 0]
        };
        for at in (previous..pending.len() / UNIT * UNIT).step_by(UNIT) {
            if pending[at..at + UNIT] != target {
                continue;
            }
            self.record_line(&pending[start..at]);
            self.line = self.line.saturating_add(1);
            start = at + UNIT;
            if self.cancelled() {
                break;
            }
        }
        self.pending = pending;
        self.pending.drain(..start);
    }

    fn record_narrow_line(&mut self, bytes: &[u8]) {
        if self.compiled.prefilter.line_may_match(bytes, self.decoders) {
            self.record_line(bytes);
        }
    }

    fn record_line(&mut self, bytes: &[u8]) {
        self.seen.clear();
        let single = self.wide.is_some() || self.decoders.is_single();
        self.decoders.decode(bytes, self.wide, |decoded| {
            self.visit_text(decoded.strip_suffix('\r').unwrap_or(decoded), single);
        });
    }

    fn visit_text(&mut self, text: &str, single_decoder: bool) {
        let mut previous = 0;
        let mut column = 0;
        let mut last_col = None;
        self.compiled.visit(text, &mut self.fold, |start| {
            if self.cancel.load(Ordering::Relaxed) {
                return false;
            }
            column += text[previous..start].chars().count();
            previous = start;
            let at = u32::try_from(column + 1).unwrap_or(u32::MAX);
            if !record_seen_column(at, single_decoder, &mut last_col, &mut self.seen) {
                return true;
            }
            self.found.total = self.found.total.saturating_add(1);
            if self.found.hits.len() < HIT_LIMIT {
                self.found.hits.push(LineHit {
                    line: self.line,
                    column: at,
                    text: snippet(text, column),
                });
            }
            true
        });
    }

    fn finish(&mut self) {
        if !self.pending.is_empty() && !self.cancelled() {
            let pending = std::mem::take(&mut self.pending);
            if self.wide.is_some() {
                self.record_line(&pending)
            } else {
                self.record_narrow_line(&pending)
            }
        }
    }
}

fn record_seen_column(at: u32, single: bool, last: &mut Option<u32>, seen: &mut Vec<u32>) -> bool {
    if single {
        return last.replace(at) != Some(at);
    }
    if seen.contains(&at) {
        return false;
    }
    seen.push(at);
    true
}
