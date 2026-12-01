//! Plain text of retained lines addressed by stable line numbers (evicted count plus position):
//! soft-wrapped rows join into one logical line and combining marks stay with their cell. Long
//! reads take the grid lock in bounded batches so output and painting keep flowing.

use std::ops::Range;

use alacritty_terminal::grid::{Dimensions, Row};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::cell::{Cell as TermCell, Flags};

use super::{Grid, State};

/// Rows read per lock hold.
const BATCH_ROWS: usize = 256;
/// A logical line longer than this is split, bounding one lock hold.
const MAX_LOGICAL_ROWS: usize = 256;

/// The cells a match covers: `start_col` on `start_line` up to (not including) `end_col` on
/// `end_line`, in stable line numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellSpan {
    pub start_line: usize,
    pub start_col: usize,
    pub end_line: usize,
    pub end_col: usize,
}

/// Where one character of a logical line sits on the grid.
#[derive(Clone, Copy, Debug)]
struct CellAt {
    byte: usize,
    line: usize,
    col: usize,
    width: usize,
}

/// One soft-wrapped run of rows as a single string.
#[derive(Clone, Debug, Default)]
pub struct LogicalLine {
    pub text: String,
    cells: Vec<CellAt>,
}

impl LogicalLine {
    fn push(&mut self, line: usize, col: usize, ch: char, width: usize) {
        self.cells.push(CellAt {
            byte: self.text.len(),
            line,
            col,
            width,
        });
        self.text.push(ch);
    }

    /// The cells behind the non-empty byte range `bytes` of `text`.
    pub fn span(&self, bytes: Range<usize>) -> Option<CellSpan> {
        if bytes.is_empty() || bytes.end > self.text.len() {
            return None;
        }
        let at = |limit: usize| self.cells.partition_point(|cell| cell.byte < limit);
        let first = self.cells.get(at(bytes.start + 1).checked_sub(1)?)?;
        let last = self.cells.get(at(bytes.end).checked_sub(1)?)?;
        Some(CellSpan {
            start_line: first.line,
            start_col: first.col,
            end_line: last.line,
            end_col: last.col.saturating_add(last.width),
        })
    }
}

/// One bounded read of logical lines.
#[derive(Clone, Debug)]
pub struct LineBatch {
    /// The numbering epoch the lines were read in.
    pub epoch: u64,
    /// Non-empty logical lines in ascending order.
    pub lines: Vec<LogicalLine>,
    /// Stable line to continue from, or `None` at the end.
    pub next: Option<usize>,
}

/// Progress of one [`Grid::text_in`] read.
#[derive(Default)]
struct Copied {
    text: String,
    /// Next stable line to read.
    at: usize,
    newline_due: bool,
}

/// Text copied out of the grid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtractedText {
    pub text: String,
    /// The byte cap was reached and the rest was left out.
    pub truncated: bool,
}

impl State {
    /// Stable numbers of the retained lines.
    fn retained(&self) -> Range<usize> {
        let grid = self.term.grid();
        let origin = self.origin.evicted();
        origin..origin + grid.history_size() + grid.screen_lines()
    }

    /// The row at stable line `line`, which must be retained.
    fn row(&self, line: usize) -> &Row<TermCell> {
        let grid = self.term.grid();
        let offset = line.saturating_sub(self.origin.evicted());
        let history = i64::try_from(grid.history_size()).unwrap_or(i64::MAX);
        let index = i64::try_from(offset).unwrap_or(i64::MAX) - history;
        &grid[Line(i32::try_from(index).unwrap_or(0))]
    }

    /// The logical line starting at `at`, read up to `end`, and the line after it.
    fn logical_line(&self, mut at: usize, end: usize) -> (LogicalLine, usize) {
        let cols = self.term.grid().columns();
        let mut line = LogicalLine::default();
        let limit = end.min(at.saturating_add(MAX_LOGICAL_ROWS));
        while at < limit {
            let wrapped = visit_row(self.row(at), 0..cols, |col, ch, width| {
                line.push(at, col, ch, width);
            });
            at += 1;
            if !wrapped {
                break;
            }
        }
        (line, at)
    }

    /// Appends one batch of rows before `end`, stopping once `max_bytes` is reached.
    fn append_rows(&self, copied: &mut Copied, end: usize, max_bytes: usize) {
        let cols = self.term.grid().columns();
        let stop = end.min(copied.at.saturating_add(BATCH_ROWS));
        while copied.at < stop && copied.text.len() < max_bytes {
            if copied.newline_due {
                copied.text.push('\n');
            }
            let row = self.row(copied.at);
            let text = &mut copied.text;
            copied.newline_due = !visit_row(row, 0..cols, |_, ch, _| text.push(ch));
            copied.at += 1;
        }
    }

    /// Whether stored numbers of `epoch` still address the visible (primary) buffer.
    fn is_current(&self, epoch: u64) -> bool {
        self.origin.epoch() == epoch && !self.term.mode().contains(TermMode::ALT_SCREEN)
    }
}

impl Grid {
    /// Reads logical lines starting at stable line `from` (clamped to the retained range).
    pub fn logical_lines(&self, from: usize) -> LineBatch {
        let state = self.lock();
        let retained = state.retained();
        let mut at = from.max(retained.start);
        let stop = at.saturating_add(BATCH_ROWS);
        let mut lines = Vec::new();
        while at < retained.end && at < stop {
            let (line, next) = state.logical_line(at, retained.end);
            at = next;
            if !line.text.is_empty() {
                lines.push(line);
            }
        }
        LineBatch {
            epoch: state.origin.epoch(),
            lines,
            next: (at < retained.end).then_some(at),
        }
    }

    /// Text of the stable line range `range`, clipped to what is still retained and capped at
    /// about `max_bytes`. `None` when the numbering of `epoch` is gone, the alternate screen
    /// is showing, or every line of the range was evicted.
    pub fn text_in(
        &self,
        epoch: u64,
        range: Range<usize>,
        max_bytes: usize,
    ) -> Option<ExtractedText> {
        let mut copied = Copied {
            at: range.start,
            ..Copied::default()
        };
        let mut read_any = range.is_empty();
        loop {
            let state = self.lock();
            if !state.is_current(epoch) {
                return None;
            }
            let retained = state.retained();
            copied.at = copied.at.max(retained.start);
            let end = range.end.min(retained.end);
            read_any |= copied.at < end;
            state.append_rows(&mut copied, end, max_bytes);
            if copied.at >= end || copied.text.len() >= max_bytes {
                return read_any.then_some(ExtractedText {
                    truncated: copied.at < end,
                    text: copied.text,
                });
            }
        }
    }

    /// Trimmed text of the logical line starting at column `col` of stable line `line`.
    pub fn logical_text_from(&self, epoch: u64, line: usize, col: usize) -> Option<String> {
        let state = self.lock();
        let retained = state.retained();
        let cols = state.term.grid().columns();
        if !state.is_current(epoch) || !retained.contains(&line) || col >= cols {
            return None;
        }
        let mut out = String::new();
        let mut start = col;
        for at in line..retained.end.min(line.saturating_add(MAX_LOGICAL_ROWS)) {
            if !visit_row(state.row(at), start..cols, |_, ch, _| out.push(ch)) {
                break;
            }
            start = 0;
        }
        let trimmed = out.trim().to_owned();
        (!trimmed.is_empty()).then_some(trimmed)
    }
}

/// Whether `row` soft-wraps into the next one.
pub(super) fn is_wrapped(row: &Row<TermCell>, cols: usize) -> bool {
    cols > 0 && row[Column(cols - 1)].flags.contains(Flags::WRAPLINE)
}

/// Visits `(column, char, cell width)` for the characters of `row` within `span`, combining
/// marks after their base. Trailing blanks of a row that does not wrap are left out. Returns
/// whether the row wraps.
fn visit_row(
    row: &Row<TermCell>,
    span: Range<usize>,
    mut visit: impl FnMut(usize, char, usize),
) -> bool {
    let wrapped = is_wrapped(row, span.end);
    let spacer = Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER;
    let mut end = span.end;
    while !wrapped && end > span.start {
        let cell = &row[Column(end - 1)];
        let blank = matches!(cell.c, ' ' | '\0') && cell.zerowidth().is_none();
        if !blank && !cell.flags.intersects(spacer) {
            break;
        }
        end -= 1;
    }
    for col in span.start..end {
        let cell = &row[Column(col)];
        if cell.flags.intersects(spacer) {
            continue;
        }
        let width = if cell.flags.contains(Flags::WIDE_CHAR) {
            2
        } else {
            1
        };
        visit(col, if cell.c == '\0' { ' ' } else { cell.c }, width);
        for &mark in cell.zerowidth().unwrap_or_default() {
            visit(col, mark, width);
        }
    }
    wrapped
}
