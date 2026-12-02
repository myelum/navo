//! The terminal grid: an `alacritty_terminal::Term` fed by a session's output, read by the UI
//! as a `Snapshot` in Navo types. Output sets a dirty flag and wakes the UI once until the next
//! snapshot, so a burst never queues repaints.

mod origin;
mod text;
mod view;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use alacritty_terminal::event::{Event, EventListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{self, Column, Line, Side as TermSide};
use alacritty_terminal::selection::{Selection as TermSelection, SelectionType};
use alacritty_terminal::term::cell::Cell as TermCell;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{ClearMode, Handler as _, NamedColor, Processor, Rgb};
use parking_lot::{Mutex, MutexGuard};

use crate::{Anchor, ReplyFn, Sink, Size};
use origin::Origin;
use view::{cursor, rows, scroll_to, selection, take_damage};

pub use text::{CellSpan, ExtractedText, LineBatch, LogicalLine};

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

/// The grid's size and line numbering. Positions count from `0` = oldest retained line; adding
/// `origin` gives the stable number that survives scrollback eviction while `epoch` holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GridMetrics {
    pub history: usize,
    pub screen_lines: usize,
    pub columns: usize,
    /// Position of the cursor's line.
    pub cursor_line: usize,
    /// Lines evicted from the scrollback so far.
    pub origin: usize,
    /// Changes when earlier stable numbers stop meaning anything (clear, reset, reflow).
    pub epoch: u64,
    /// A full-screen application is showing its own buffer.
    pub alt_screen: bool,
}

impl GridMetrics {
    /// Retained lines: history plus the screen.
    pub fn total_lines(&self) -> usize {
        self.history.saturating_add(self.screen_lines)
    }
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
    origin: Origin,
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
            origin: Origin::new(scrollback),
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
    /// Column reflow bumps the epoch to drop prior block anchors rather than remapping, because
    /// ConPTY redraws the viewport asynchronously and invalidates local row predictions.
    pub fn resize(&self, size: Size) {
        let mut state = self.lock();
        let State { term, origin, .. } = &mut *state;
        origin.resize(term, size);
        drop(state);
        self.revision.fetch_add(1, Ordering::AcqRel);
        self.mark_dirty();
    }

    /// History lines held above the screen.
    pub fn history_len(&self) -> usize {
        self.lock().term.grid().history_size()
    }

    /// Size and stable numbering of the grid, read under one lock.
    pub fn metrics(&self) -> GridMetrics {
        let state = self.lock();
        let grid = state.term.grid();
        let history = grid.history_size();
        let row = usize::try_from(grid.cursor.point.line.0).unwrap_or(0);
        GridMetrics {
            history,
            screen_lines: grid.screen_lines(),
            columns: grid.columns(),
            cursor_line: history.saturating_add(row),
            origin: state.origin.evicted(),
            epoch: state.origin.epoch(),
            alt_screen: state.term.mode().contains(TermMode::ALT_SCREEN),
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
        self.clear_buffers();
        self.revision.fetch_add(1, Ordering::AcqRel);
        self.mark_dirty();
    }

    /// Detaches the PTY reply sender and empties screen/scrollback buffers on session teardown
    /// without waking the UI, so the writer thread and ConPTY pipe handle close immediately.
    pub fn detach(&self) {
        *self.events.reply.lock() = None;
        self.clear_buffers();
    }

    fn clear_buffers(&self) {
        let mut state = self.lock();
        state.term.selection = None;
        state.term.clear_screen(ClearMode::All);
        state.term.clear_screen(ClearMode::Saved);
        state.term.goto(0, 0);
        let State { term, origin, .. } = &mut *state;
        origin.invalidate(term);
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
            let State {
                term,
                parser,
                origin,
                ..
            } = &mut *state;
            origin.feed(term, parser, chunk);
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
        *self.events.reply.lock() = None;
        self.lock().exit = Some(code);
        self.mark_dirty();
    }

    fn anchor(&self) -> Option<Anchor> {
        let state = self.lock();
        let grid = state.term.grid();
        let cursor = grid.cursor.point;
        let row = usize::try_from(cursor.line.0).unwrap_or(0);
        let origin = state.origin.evicted();
        let line = origin + grid.history_size() + row;
        // The cursor's logical line may continue on wrapped rows below it.
        let below = grid.screen_lines().saturating_sub(row + 1);
        let wrapped_rows = (0..below)
            .map_while(|step| {
                let at = cursor.line.0.checked_add(i32::try_from(step).ok()?)?;
                text::is_wrapped(&grid[Line(at)], grid.columns()).then_some(())
            })
            .count();
        Some(Anchor {
            line,
            col: cursor.column.0,
            logical_end: line + wrapped_rows,
            origin,
            epoch: state.origin.epoch(),
            alt_screen: state.term.mode().contains(TermMode::ALT_SCREEN),
        })
    }

    fn attach_reply(&self, reply: ReplyFn) {
        *self.events.reply.lock() = Some(reply);
    }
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
