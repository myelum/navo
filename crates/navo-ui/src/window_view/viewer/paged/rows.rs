use std::time::Instant;

use navo_core::paging::{ByteSource, HEX_WIDTH, LineIndex};
#[cfg(test)]
use sidewise_kit::languages::lines::Span;

use super::PagedView;
use super::lines::{HexLine, PagedKind, Screen, TextLine, hex_lines, text_lines};
use super::log_filter::{LogFilter, apply_filtered_moves, filtered_text_lines};
use super::moves::{Frame, Move, apply_moves};
use super::syntax::timing::FillTiming;
use super::syntax::{PageInputs, fill_page};
use crate::prelude::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Want {
    pub top: u64,
    pub count: usize,
    pub kind: PagedKind,
    pub index_rev: u64,
    pub source_rev: u64,
    pub lexer_rev: u64,
    pub filter_rev: u64,
}

impl Want {
    /// The state-cache key of this want: its source and lexer revisions (D8).
    pub(super) fn key(&self) -> (u64, u64) {
        (self.source_rev, self.lexer_rev)
    }
}

pub(super) enum Drawn {
    Hex(Screen<HexLine>),
    Text(Screen<TextLine>),
}

struct Filled {
    want: Want,
    drawn: Result<Drawn, String>,
    filtered: bool,
    timing: FillTiming,
}

pub(super) struct FillResult {
    pub top: u64,
    pub note: Option<String>,
    pub drawn: Result<Drawn, String>,
    pub filtered: bool,
    pub fill_us: u64,
    pub lex_us: u64,
}

#[derive(Default)]
pub(super) struct RowCache {
    filled: Option<Filled>,
    pending: Option<gpui_kit::Task<()>>,
    pub fills: u64,
}

pub(super) enum Shown<'a> {
    Hex(&'a [HexLine]),
    Text(&'a [TextLine]),
    Failed(&'a str),
}

pub(super) struct Screenful<'a> {
    pub shown: Shown<'a>,
    pub missing: usize,
    pub end: u64,
    /// False when the rows were filled under an older lexer (D9): they draw plain.
    pub colours: bool,
    pub timing: Option<FillTiming>,
}

struct Rows<'a, L> {
    lines: &'a [L],
    missing: usize,
    end: u64,
}

fn from_top<L>(
    lines: &[L],
    want: Want,
    len: u64,
    span: impl Fn(&L) -> (u64, u64),
) -> Option<Rows<'_, L>> {
    let at = lines.iter().position(|line| span(line).0 == want.top)?;
    let lines = &lines[at..lines.len().min(at + want.count)];
    let end = lines.last().map_or(want.top, |line| span(line).1);
    let missing = if end < len {
        want.count - lines.len()
    } else {
        0
    };
    Some(Rows {
        lines,
        missing,
        end,
    })
}

fn empty(want: Want, len: u64) -> Screenful<'static> {
    let shown = match want.kind {
        PagedKind::Hex => Shown::Hex(&[]),
        PagedKind::Text => Shown::Text(&[]),
    };
    let missing = if want.top < len { want.count } else { 0 };
    Screenful {
        shown,
        missing,
        end: want.top,
        colours: false,
        timing: None,
    }
}

fn hex_span(len: u64) -> impl Fn(&HexLine) -> (u64, u64) {
    move |line| (line.start, (line.start + HEX_WIDTH).min(len))
}

fn text_span(line: &TextLine) -> (u64, u64) {
    (line.start, line.next)
}

impl RowCache {
    /// Returns the spans of the filled text row at `index` (empty when none is filled).
    #[cfg(test)]
    pub(super) fn text_spans(&self, index: usize) -> Vec<Span> {
        match self.filled.as_ref().map(|filled| &filled.drawn) {
            Some(Ok(Drawn::Text(screen))) => screen
                .lines
                .get(index)
                .map(|line| line.spans.clone())
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    pub(super) fn screen(&self, want: Want, len: u64) -> Screenful<'_> {
        let Some(filled) = self.filled.as_ref().filter(|filled| {
            filled.want.kind == want.kind
                && filled.want.source_rev == want.source_rev
                && filled.want.filter_rev == want.filter_rev
        }) else {
            return empty(want, len);
        };
        let same_top = filled.want.top == want.top;
        let found = match &filled.drawn {
            Err(error) if same_top => {
                return Screenful {
                    shown: Shown::Failed(error),
                    missing: 0,
                    end: want.top,
                    colours: false,
                    timing: None,
                };
            }
            Err(_) => None,
            Ok(Drawn::Hex(screen)) => from_top(&screen.lines, want, len, hex_span(len))
                .map(|rows| (Shown::Hex(rows.lines), rows.missing, rows.end)),
            Ok(Drawn::Text(screen)) => from_top(&screen.lines, want, len, text_span)
                .map(|rows| (Shown::Text(rows.lines), rows.missing, rows.end)),
        };
        match found {
            Some((shown, missing, end)) => {
                let missing = if filled.filtered && same_top && filled.want.count >= want.count {
                    0
                } else {
                    missing
                };
                Screenful {
                    shown,
                    missing,
                    end,
                    colours: filled.want.lexer_rev == want.lexer_rev,
                    timing: Some(filled.timing.clone()),
                }
            }
            None if same_top => empty(want, 0),
            None => empty(want, len),
        }
    }
}

pub(super) fn fill<S: ByteSource + ?Sized>(
    source: &S,
    want: Want,
    moves: &[Move],
    index: Option<&LineIndex>,
    filter: Option<&LogFilter>,
) -> FillResult {
    let frame = Frame {
        source,
        kind: want.kind,
        count: want.count as u64,
        index,
    };
    if want.kind == PagedKind::Text
        && let Some(filter) = filter
    {
        let (top, note) = apply_filtered_moves(&frame, want.top, moves, filter);
        let drawn = filtered_text_lines(source, top, want.count, index, filter).map(Drawn::Text);
        return FillResult {
            top,
            note,
            drawn,
            filtered: true,
            fill_us: 0,
            lex_us: 0,
        };
    }
    let (top, note) = apply_moves(&frame, want.top, moves);
    let drawn = match want.kind {
        PagedKind::Hex => hex_lines(source, top, want.count).map(Drawn::Hex),
        PagedKind::Text => text_lines(source, top, want.count, index).map(Drawn::Text),
    };
    FillResult {
        top,
        note,
        drawn,
        filtered: false,
        fill_us: 0,
        lex_us: 0,
    }
}

impl PagedView {
    pub(super) fn want(&self) -> Want {
        Want {
            top: self.top,
            count: usize::try_from(self.rows).unwrap_or(usize::MAX),
            kind: self.kind,
            index_rev: self.index_rev,
            source_rev: self.source_rev,
            lexer_rev: self.syntax.rev,
            filter_rev: self.log_tools.rev,
        }
    }

    pub(super) fn request_rows(&mut self, cx: &mut Context<Self>) {
        let want = self.want();
        self.syntax.reset_cache(want.key());
        if self.cache.pending.is_some() {
            return;
        }
        let is_filled = self
            .cache
            .filled
            .as_ref()
            .is_some_and(|filled| filled.want == want);
        if is_filled && self.moves.is_empty() {
            return;
        }
        let requested = Instant::now();
        let source = self.source.clone();
        let index = self.index.clone();
        let lexer = self.syntax.lexing(want.key());
        let filter = self.log_tools.active_filter();
        let (moves, through) = self.moves.send();
        self.cache.fills += 1;
        self.cache.pending = Some(cx.spawn(async move |this, cx| {
            let filled = cx
                .background_spawn(async move {
                    let with = PageInputs {
                        moves: &moves,
                        index: index.as_deref(),
                        lexer,
                        filter: filter.as_deref(),
                    };
                    fill_page(&*source, want, with)
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.rows_filled((want, through, requested), filled, cx)
            });
        }));
    }

    fn rows_filled(
        &mut self,
        sent: (Want, u64, Instant),
        filled: FillResult,
        cx: &mut Context<Self>,
    ) {
        let (want, through, requested) = sent;
        self.cache.pending = None;
        self.top = filled.top;
        self.moves.land(through);
        if let Some(note) = filled.note {
            self.note = Some(note.into());
        }
        let want = Want {
            top: filled.top,
            ..want
        };
        let rows = match &filled.drawn {
            Ok(Drawn::Hex(screen)) => screen.lines.len(),
            Ok(Drawn::Text(screen)) => screen.lines.len(),
            Err(_) => 0,
        };
        let timing = FillTiming::new(requested, (filled.fill_us, filled.lex_us), rows);
        self.cache.filled = Some(Filled {
            want,
            drawn: filled.drawn,
            filtered: filled.filtered,
            timing,
        });
        self.request_rows(cx);
        if self.moves.is_empty() {
            self.resume_find(cx);
        }
        cx.notify();
    }
}
