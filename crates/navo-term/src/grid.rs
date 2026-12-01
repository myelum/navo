//! The terminal grid: an `alacritty_terminal::Term` fed by a session's output, read by the UI
//! as a `Snapshot` in Navo types. Output sets a dirty flag and wakes the UI once until the next
//! snapshot, so a burst never queues repaints.

use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{self, Column, Line, Side as TermSide};
use alacritty_terminal::selection::{Selection as TermSelection, SelectionType};
use alacritty_terminal::term::cell::{Cell as TermCell, Flags};
use alacritty_terminal::term::{Config, Term, TermDamage, TermMode};
use alacritty_terminal::vte::ansi::{
    self, ClearMode, CursorShape as TermShape, Handler as _, NamedColor, Processor, Rgb,
};
use parking_lot::{Mutex, MutexGuard};

use crate::{ReplyFn, Sink, Size};

/// Default history kept above the visible rows, in lines.
pub const DEFAULT_SCROLLBACK: usize = 10_000;
/// Output parsed per lock; a fair unlock after each chunk lets a waiting snapshot in.
const FEED_CHUNK: usize = 64 * 1024;

/// A cell colour: the theme's default, an ANSI palette index (0–255) or a literal RGB.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Color {
    /// The theme's default foreground or background.
    #[default]
    Default,
    /// An ANSI palette index: 0–15 the named colours, 16–255 the extended palette.
    Ansi(u8),
    /// A literal colour as red, green and blue.
    Rgb(u8, u8, u8),
}

/// How many columns a cell's character spans.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Width {
    #[default]
    Single,
    /// The first of a wide character's two cells.
    Wide,
    /// The second cell of a wide character; draw nothing.
    Spacer,
}

/// One character cell with its colours and style.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    /// The character drawn in the cell (a space when empty).
    pub c: char,
    /// How many columns the character spans.
    pub width: Width,
    /// The text colour.
    pub fg: Color,
    /// The background colour.
    pub bg: Color,
    /// SGR 1: bold text.
    pub bold: bool,
    /// SGR 2: faint text, painted at reduced strength.
    pub dim: bool,
    /// SGR 3: italic text.
    pub italic: bool,
    /// Any underline style (single, double, curly, dotted, dashed).
    pub underline: bool,
    /// SGR 7: foreground and background swapped.
    pub inverse: bool,
    /// SGR 8: the character is not drawn.
    pub hidden: bool,
    /// SGR 9: a line through the text.
    pub strikeout: bool,
}

impl Default for Cell {
    fn default() -> Self {
        Self {
            c: ' ',
            width: Width::Single,
            fg: Color::Default,
            bg: Color::Default,
            bold: false,
            dim: false,
            italic: false,
            underline: false,
            inverse: false,
            hidden: false,
            strikeout: false,
        }
    }
}

/// One visible row, one entry per column.
pub type RowCells = Vec<Cell>;

/// How the cursor is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorShape {
    Block,
    HollowBlock,
    Underline,
    Bar,
}

/// The cursor's cell in viewport coordinates (row 0 = top visible row).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub row: u16,
    pub col: u16,
    pub shape: CursorShape,
}

/// A grid position: `line` 0 is the top screen row, negative lines are in the scrollback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Point {
    pub line: i32,
    pub col: usize,
}

/// The selected cells, `start` top-left and `end` bottom-right, inclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub start: Point,
    pub end: Point,
    /// A rectangular (block) selection rather than a run of text.
    pub block: bool,
}

/// Which granularity a pointer selection expands to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionMode {
    /// Character-by-character range.
    Simple,
    /// Word under the pointer (double-click).
    Word,
    /// Entire line under the pointer (triple-click).
    Line,
}

/// Which half of a cell a pointer anchor lies on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

/// Which part of the history to show: `offset` lines above the bottom (clamped to the history).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Viewport {
    pub offset: usize,
}

/// Terminal modes the input encoder needs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modes {
    /// Pastes are wrapped in `ESC[200~` … `ESC[201~`.
    pub bracketed_paste: bool,
    /// Arrow keys send `ESC O` sequences instead of `ESC [`.
    pub app_cursor: bool,
}

/// What the UI paints: the visible rows and which of them changed since the last snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub rows: Vec<RowCells>,
    /// `None` while the shell hides the cursor or it is scrolled out of view.
    pub cursor: Option<Cursor>,
    pub selection: Option<Selection>,
    /// Lines the view is scrolled above the bottom.
    pub display_offset: usize,
    /// Visible rows changed since the previous snapshot, ascending, each once.
    pub damaged: Vec<u16>,
}

/// Terminal theme RGB defaults used to answer OSC 10/11/12 colour queries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThemeRgb {
    pub fg: (u8, u8, u8),
    pub bg: (u8, u8, u8),
    pub cursor: (u8, u8, u8),
}

impl Default for ThemeRgb {
    fn default() -> Self {
        Self {
            fg: (0x1e, 0x24, 0x2b),
            bg: (0xf6, 0xf8, 0xfa),
            cursor: (0x0f, 0x76, 0x6e),
        }
    }
}

/// Forwards terminal query replies (`PtyWrite`, OSC 10/11/12 `ColorRequest`) and tracks bell events.
#[derive(Clone, Default)]
struct GridEvents {
    reply: Arc<Mutex<Option<ReplyFn>>>,
    theme: Arc<Mutex<ThemeRgb>>,
    bell_count: Arc<AtomicU64>,
}

impl GridEvents {
    fn send_reply(&self, bytes: &[u8]) {
        let sender = self.reply.lock().clone();
        if let Some(reply) = sender {
            reply(bytes);
        }
    }
}

impl EventListener for GridEvents {
    fn send_event(&self, event: Event) {
        match event {
            Event::PtyWrite(text) => self.send_reply(text.as_bytes()),
            Event::ColorRequest(index, formatter) => {
                let theme = *self.theme.lock();
                let rgb = if index == NamedColor::Foreground as usize {
                    Some(theme.fg)
                } else if index == NamedColor::Background as usize {
                    Some(theme.bg)
                } else if index == NamedColor::Cursor as usize {
                    Some(theme.cursor)
                } else {
                    None
                };
                if let Some((r, g, b)) = rgb {
                    let reply = formatter(Rgb { r, g, b });
                    self.send_reply(reply.as_bytes());
                }
            }
            Event::Bell => {
                self.bell_count.fetch_add(1, Ordering::AcqRel);
            }
            _ => {}
        }
    }
}

/// `Size` in the shape `Term` wants.
struct Dims(Size);

impl Dimensions for Dims {
    fn total_lines(&self) -> usize {
        self.screen_lines()
    }

    fn screen_lines(&self) -> usize {
        usize::from(self.0.rows)
    }

    fn columns(&self) -> usize {
        usize::from(self.0.cols)
    }
}

struct State {
    term: Term<GridEvents>,
    parser: Processor,
    exit: Option<Option<u32>>,
}

/// A terminal grid shared by the session's sink thread (writer) and the UI (reader).
pub struct Grid {
    state: Mutex<State>,
    events: GridEvents,
    dirty: AtomicBool,
    revision: AtomicU64,
    wake: Box<dyn Fn() + Send + Sync>,
    /// Runs under the lock after each output chunk, so tests can see the handover.
    #[cfg(test)]
    chunk_hook: Option<Box<dyn Fn() + Send + Sync>>,
}

impl Grid {
    /// A blank grid of `size` keeping `scrollback` history lines. `wake` runs on the output
    /// thread when the grid turns dirty; it must only schedule a repaint, never block.
    pub fn new(size: Size, scrollback: usize, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let config = Config {
            scrolling_history: scrollback,
            // Input encoder emits standard xterm sequences; never advertise Kitty CSI-u mode.
            kitty_keyboard: false,
            ..Config::default()
        };
        let events = GridEvents::default();
        let state = State {
            term: Term::new(config, &Dims(size), events.clone()),
            parser: Processor::new(),
            exit: None,
        };
        Self {
            state: Mutex::new(state),
            events,
            dirty: AtomicBool::new(false),
            revision: AtomicU64::new(1),
            wake: Box::new(wake),
            #[cfg(test)]
            chunk_hook: None,
        }
    }

    /// Updates the RGB colours reported to shells querying OSC 10/11/12.
    pub fn set_theme_rgb(&self, theme: ThemeRgb) {
        *self.events.theme.lock() = theme;
    }

    /// Runs `hook` under the lock after each output chunk (the Linux-only handover test).
    #[cfg(all(test, target_os = "linux"))]
    pub(crate) fn with_chunk_hook(mut self, hook: impl Fn() + Send + Sync + 'static) -> Self {
        self.chunk_hook = Some(Box::new(hook));
        self
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock()
    }

    /// Sets the dirty flag; only the change from clean wakes the UI.
    fn mark_dirty(&self) {
        if !self.dirty.swap(true, Ordering::AcqRel) {
            (self.wake)();
        }
    }

    /// Whether output arrived since the last snapshot.
    pub fn is_dirty(&self) -> bool {
        self.dirty.load(Ordering::Acquire)
    }

    /// Monotonic revision incremented on every grid output, resize, or clear.
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    /// Resizes the grid; the caller resizes the PTY to the same size.
    pub fn resize(&self, size: Size) {
        self.lock().term.resize(Dims(size));
        self.revision.fetch_add(1, Ordering::AcqRel);
        self.mark_dirty();
    }

    /// History lines held above the screen.
    pub fn history_len(&self) -> usize {
        self.lock().term.grid().history_size()
    }

    /// Total retained lines (`history_size + screen_lines`).
    pub fn total_lines(&self) -> usize {
        let state = self.lock();
        let grid = state.term.grid();
        grid.history_size().saturating_add(grid.screen_lines())
    }

    /// Visible screen line count.
    pub fn screen_lines(&self) -> usize {
        self.lock().term.grid().screen_lines()
    }

    /// Monotonic grid line of the cursor (`history_size + cursor_row`).
    pub fn cursor_line(&self) -> usize {
        self.cursor_position().0
    }

    /// Absolute `(line, col)` position of the cursor (`history_size + cursor_row`, `cursor_col`).
    pub fn cursor_position(&self) -> (usize, usize) {
        let state = self.lock();
        let grid = state.term.grid();
        let row = usize::try_from(grid.cursor.point.line.0).unwrap_or(0);
        let line = grid.history_size().saturating_add(row);
        (line, grid.cursor.point.column.0)
    }

    /// Extracts plain text across absolute line range `range` (`0` = oldest retained history line),
    /// joining wrapped lines without newlines and trimming trailing spaces on non-wrapped rows.
    pub fn lines_text(&self, range: Range<usize>) -> String {
        if range.start >= range.end {
            return String::new();
        }
        let state = self.lock();
        let grid = state.term.grid();
        let history = grid.history_size();
        let total = history.saturating_add(grid.screen_lines());
        let cols = grid.columns();
        let start = range.start.min(total);
        let end = range.end.min(total);
        if start >= end || cols == 0 {
            return String::new();
        }
        let mut out = String::new();
        let mut prev_wrapped = false;
        for abs_line in start..end {
            if abs_line > start && !prev_wrapped {
                out.push('\n');
            }
            let Some(line_idx) = abs_to_grid_line(abs_line, history) else {
                break;
            };
            let row = &grid[line_idx];
            prev_wrapped = append_row_text(&mut out, row, 0, cols);
        }
        out
    }

    /// Extracts trimmed plain text from `abs_line` starting at `start_col`.
    pub fn line_text_from_col(&self, abs_line: usize, start_col: usize) -> Option<String> {
        let state = self.lock();
        let grid = state.term.grid();
        let history = grid.history_size();
        let total = history.saturating_add(grid.screen_lines());
        let cols = grid.columns();
        if abs_line >= total || start_col >= cols {
            return None;
        }
        let line_idx = abs_to_grid_line(abs_line, history)?;
        let mut out = String::new();
        append_row_text(&mut out, &grid[line_idx], start_col, cols);
        let trimmed = out.trim().to_owned();
        (!trimmed.is_empty()).then_some(trimmed)
    }

    /// Visits every retained line (`0..total_lines`) in ascending order, reusing one scratch
    /// buffer and providing `(abs_line, text, byte_to_col)` where `byte_to_col.len() == text.len() + 1`
    /// maps every UTF-8 byte offset (plus trailing sentinel) to its exact grid column index.
    pub fn for_each_line(&self, mut visit: impl FnMut(usize, &str, &[usize])) {
        let state = self.lock();
        let grid = state.term.grid();
        let history = grid.history_size();
        let total = history.saturating_add(grid.screen_lines());
        let cols = grid.columns();
        if cols == 0 {
            return;
        }
        let mut buf = String::with_capacity(cols);
        let mut byte_to_col = Vec::with_capacity(cols.saturating_add(1));
        for abs_line in 0..total {
            let Some(line_idx) = abs_to_grid_line(abs_line, history) else {
                break;
            };
            buf.clear();
            byte_to_col.clear();
            fill_line_with_cols(&mut buf, &mut byte_to_col, &grid[line_idx], cols);
            if !buf.is_empty() {
                visit(abs_line, &buf, &byte_to_col);
            }
        }
    }

    /// The modes the shell turned on, for encoding keys and pastes.
    pub fn modes(&self) -> Modes {
        let mode = *self.lock().term.mode();
        Modes {
            bracketed_paste: mode.contains(TermMode::BRACKETED_PASTE),
            app_cursor: mode.contains(TermMode::APP_CURSOR),
        }
    }

    /// The shell's exit once it ended: `Some(None)` when its status could not be read.
    pub fn exit(&self) -> Option<Option<u32>> {
        self.lock().exit
    }

    /// Clears a recorded exit status before restarting a shell in the same grid.
    pub fn clear_exit(&self) {
        self.lock().exit = None;
        self.mark_dirty();
    }

    /// Monotonic count of BEL (`0x07`) events received from the shell (never flashes).
    pub fn bell_count(&self) -> u64 {
        self.events.bell_count.load(Ordering::Acquire)
    }

    /// Starts a selection anchored at visible viewport `(row, col)` and `side`.
    pub fn start_selection(&self, row: usize, col: usize, side: Side, mode: SelectionMode) {
        let mut state = self.lock();
        let point = clamp_point(&state.term, row, col);
        let ty = match mode {
            SelectionMode::Simple => SelectionType::Simple,
            SelectionMode::Word => SelectionType::Semantic,
            SelectionMode::Line => SelectionType::Lines,
        };
        state.term.selection = Some(TermSelection::new(ty, point, to_term_side(side)));
        drop(state);
        self.mark_dirty();
    }

    /// Extends the active selection to visible viewport `(row, col)` and `side`.
    pub fn update_selection(&self, row: usize, col: usize, side: Side) {
        let mut state = self.lock();
        let point = clamp_point(&state.term, row, col);
        if let Some(sel) = state.term.selection.as_mut() {
            sel.update(point, to_term_side(side));
        }
        drop(state);
        self.mark_dirty();
    }

    /// Clears any active selection; returns whether a selection was present.
    pub fn clear_selection(&self) -> bool {
        let had = self.lock().term.selection.take().is_some();
        if had {
            self.mark_dirty();
        }
        had
    }

    /// Selects all non-empty scrollback and screen content.
    pub fn select_all(&self) {
        let mut state = self.lock();
        let grid = state.term.grid();
        let history = i32::try_from(grid.history_size()).unwrap_or(i32::MAX);
        let screen = i32::try_from(grid.screen_lines()).unwrap_or(1);
        let cols = grid.columns();
        if cols == 0 || screen <= 0 {
            return;
        }
        let top = Line(-history);
        let mut bottom = Line(screen - 1);
        while bottom > top && line_is_blank(&grid[bottom], cols) {
            bottom -= 1;
        }
        if bottom == top && line_is_blank(&grid[top], cols) {
            state.term.selection = None;
            drop(state);
            self.mark_dirty();
            return;
        }
        let mut sel = TermSelection::new(
            SelectionType::Simple,
            index::Point::new(top, Column(0)),
            TermSide::Left,
        );
        sel.update(index::Point::new(bottom, Column(cols - 1)), TermSide::Right);
        state.term.selection = Some(sel);
        drop(state);
        self.mark_dirty();
    }

    /// Returns whether a non-empty selection range is active without allocating text.
    pub fn has_selection(&self) -> bool {
        self.lock()
            .term
            .selection
            .as_ref()
            .is_some_and(|sel| !sel.is_empty())
    }

    /// Returns the currently selected text, or `None` when no non-empty selection exists.
    pub fn selected_text(&self) -> Option<String> {
        self.lock()
            .term
            .selection_to_string()
            .filter(|text| !text.is_empty())
    }

    /// Clears the visible screen, scrollback history, and any selection, resetting the cursor
    /// via `Handler::goto(0, 0)` so wrap flags clear properly.
    pub fn clear(&self) {
        let mut state = self.lock();
        state.term.selection = None;
        state.term.clear_screen(ClearMode::All);
        state.term.clear_screen(ClearMode::Saved);
        state.term.goto(0, 0);
        drop(state);
        self.revision.fetch_add(1, Ordering::AcqRel);
        self.mark_dirty();
    }

    /// Clears the dirty flag and reads the visible rows at `viewport`. Damage is taken: the
    /// next snapshot reports only rows changed after this one.
    pub fn snapshot(&self, viewport: Viewport) -> Snapshot {
        let dirty = self.dirty.swap(false, Ordering::AcqRel);
        let mut state = self.lock();
        let term = &mut state.term;
        let moved = scroll_to(term, viewport.offset);
        let damaged = if dirty || moved {
            take_damage(term)
        } else {
            Vec::new()
        };
        Snapshot {
            rows: rows(term),
            cursor: cursor(term),
            selection: selection(term),
            display_offset: term.grid().display_offset(),
            damaged,
        }
    }
}

impl Sink for Grid {
    fn output(&self, bytes: &[u8]) {
        for chunk in bytes.chunks(FEED_CHUNK) {
            let mut state = self.lock();
            let State { term, parser, .. } = &mut *state;
            parser.advance(term, chunk);
            #[cfg(test)]
            if let Some(hook) = &self.chunk_hook {
                hook();
            }
            // A plain unlock lets this thread retake the lock before a parked reader wakes.
            MutexGuard::unlock_fair(state);
        }
        if !bytes.is_empty() {
            self.revision.fetch_add(1, Ordering::AcqRel);
            self.mark_dirty();
        }
    }

    fn exited(&self, code: Option<u32>) {
        self.lock().exit = Some(code);
        self.mark_dirty();
    }

    fn cursor_line(&self) -> Option<usize> {
        Some(self.cursor_line())
    }

    fn cursor_pos(&self) -> Option<(usize, usize)> {
        Some(self.cursor_position())
    }

    fn attach_reply(&self, reply: ReplyFn) {
        *self.events.reply.lock() = Some(reply);
    }
}

/// Moves the view `offset` lines above the bottom; returns whether it moved.
fn scroll_to(term: &mut Term<GridEvents>, offset: usize) -> bool {
    let current = term.grid().display_offset();
    let target = offset.min(term.grid().history_size());
    if target == current {
        return false;
    }
    let distance = i32::try_from(target.abs_diff(current)).unwrap_or(i32::MAX);
    let delta = if target > current {
        distance
    } else {
        -distance
    };
    term.scroll_display(Scroll::Delta(delta));
    true
}

fn take_damage(term: &mut Term<GridEvents>) -> Vec<u16> {
    let rows = term.screen_lines();
    let mut damaged: Vec<u16> = match term.damage() {
        TermDamage::Full => (0..rows)
            .filter_map(|row| u16::try_from(row).ok())
            .collect(),
        TermDamage::Partial(lines) => lines
            .map(|bounds| bounds.line)
            .filter(|&line| line < rows)
            .filter_map(|line| u16::try_from(line).ok())
            .collect(),
    };
    term.reset_damage();
    damaged.sort_unstable();
    damaged.dedup();
    damaged
}

/// Grid line of viewport row `row`.
fn line_of(row: usize, display_offset: usize) -> Line {
    let row = i32::try_from(row).unwrap_or(i32::MAX);
    Line(row.saturating_sub(i32::try_from(display_offset).unwrap_or(i32::MAX)))
}

fn clamp_point(term: &Term<GridEvents>, row: usize, col: usize) -> index::Point {
    let grid = term.grid();
    let max_row = grid.screen_lines().saturating_sub(1);
    let max_col = grid.columns().saturating_sub(1);
    let line = line_of(row.min(max_row), grid.display_offset());
    index::Point::new(line, Column(col.min(max_col)))
}

fn to_term_side(side: Side) -> TermSide {
    match side {
        Side::Left => TermSide::Left,
        Side::Right => TermSide::Right,
    }
}

fn line_is_blank(row: &alacritty_terminal::grid::Row<TermCell>, cols: usize) -> bool {
    (0..cols).all(|c| row[Column(c)].c == ' ' || row[Column(c)].c == '\0')
}

fn abs_to_grid_line(abs_line: usize, history: usize) -> Option<Line> {
    let abs = i64::try_from(abs_line).ok()?;
    let hist = i64::try_from(history).ok()?;
    i32::try_from(abs - hist).ok().map(Line)
}

fn append_row_text(
    out: &mut String,
    row: &alacritty_terminal::grid::Row<TermCell>,
    start_col: usize,
    cols: usize,
) -> bool {
    let wrapped = cols > 0 && row[Column(cols - 1)].flags.contains(Flags::WRAPLINE);
    let end_col = if wrapped {
        cols
    } else {
        let mut last = cols;
        while last > start_col {
            let cell = &row[Column(last - 1)];
            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                last -= 1;
                continue;
            }
            if cell.c == ' ' || cell.c == '\0' {
                last -= 1;
            } else {
                break;
            }
        }
        last
    };
    for col in start_col..end_col {
        let cell = &row[Column(col)];
        if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
            continue;
        }
        out.push(if cell.c == '\0' { ' ' } else { cell.c });
    }
    wrapped
}

fn fill_line_with_cols(
    out: &mut String,
    byte_to_col: &mut Vec<usize>,
    row: &alacritty_terminal::grid::Row<TermCell>,
    cols: usize,
) {
    let mut end_col = cols;
    while end_col > 0 {
        let cell = &row[Column(end_col - 1)];
        if cell.flags.contains(Flags::WIDE_CHAR_SPACER) || cell.c == ' ' || cell.c == '\0' {
            end_col -= 1;
        } else {
            break;
        }
    }
    if end_col == 0 {
        return;
    }
    let mut last_end = 0usize;
    for col in 0..end_col {
        let cell = &row[Column(col)];
        if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
            continue;
        }
        let ch = if cell.c == '\0' { ' ' } else { cell.c };
        let width = if cell.flags.contains(Flags::WIDE_CHAR) {
            2
        } else {
            1
        };
        let len = ch.len_utf8();
        out.push(ch);
        for _ in 0..len {
            byte_to_col.push(col);
        }
        last_end = col.saturating_add(width);
    }
    byte_to_col.push(last_end);
}

fn rows(term: &Term<GridEvents>) -> Vec<RowCells> {
    let grid = term.grid();
    let offset = grid.display_offset();
    (0..grid.screen_lines())
        .map(|row| {
            let line = &grid[line_of(row, offset)];
            (0..grid.columns())
                .map(|col| cell(&line[Column(col)]))
                .collect()
        })
        .collect()
}

fn cell(cell: &TermCell) -> Cell {
    let flags = cell.flags;
    let width = if flags.contains(Flags::WIDE_CHAR) {
        Width::Wide
    } else if flags.contains(Flags::WIDE_CHAR_SPACER) {
        Width::Spacer
    } else {
        Width::Single
    };
    Cell {
        c: cell.c,
        width,
        fg: color(cell.fg),
        bg: color(cell.bg),
        bold: flags.contains(Flags::BOLD),
        dim: flags.contains(Flags::DIM),
        italic: flags.contains(Flags::ITALIC),
        underline: flags.intersects(Flags::ALL_UNDERLINES),
        inverse: flags.contains(Flags::INVERSE),
        hidden: flags.contains(Flags::HIDDEN),
        strikeout: flags.contains(Flags::STRIKEOUT),
    }
}

fn color(color: ansi::Color) -> Color {
    match color {
        ansi::Color::Spec(rgb) => Color::Rgb(rgb.r, rgb.g, rgb.b),
        ansi::Color::Indexed(index) => Color::Ansi(index),
        ansi::Color::Named(named) => named_color(named),
    }
}

/// Palette names map to their index, dim colours to their base; the rest is the default.
fn named_color(named: NamedColor) -> Color {
    let index = named as usize;
    let first_dim = NamedColor::DimBlack as usize;
    let palette = if index < 16 {
        Some(index)
    } else if (first_dim..=NamedColor::DimWhite as usize).contains(&index) {
        Some(index - first_dim)
    } else {
        None
    };
    palette
        .and_then(|index| u8::try_from(index).ok())
        .map_or(Color::Default, Color::Ansi)
}

fn cursor(term: &Term<GridEvents>) -> Option<Cursor> {
    let content = term.renderable_content();
    let shape = match content.cursor.shape {
        TermShape::Block => CursorShape::Block,
        TermShape::HollowBlock => CursorShape::HollowBlock,
        TermShape::Underline => CursorShape::Underline,
        TermShape::Beam => CursorShape::Bar,
        TermShape::Hidden => return None,
    };
    let point = content.cursor.point;
    let row = point
        .line
        .0
        .checked_add(i32::try_from(content.display_offset).ok()?)?;
    let row = u16::try_from(row).ok()?;
    (usize::from(row) < term.screen_lines()).then_some(Cursor {
        row,
        col: u16::try_from(point.column.0).ok()?,
        shape,
    })
}

fn selection(term: &Term<GridEvents>) -> Option<Selection> {
    let range = term.renderable_content().selection?;
    let point = |point: index::Point| Point {
        line: point.line.0,
        col: point.column.0,
    };
    Some(Selection {
        start: point(range.start),
        end: point(range.end),
        block: range.is_block,
    })
}
