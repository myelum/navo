//! Monotonic line numbering over the bounded scrollback: counts lines evicted from its top and
//! bumps an epoch whenever stored line numbers can no longer be trusted (history clear, reset,
//! column reflow).

use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::{Dimensions, Grid as TermGrid};
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Cell as TermCell;
use alacritty_terminal::term::{Term, TermMode};
use alacritty_terminal::vte::ansi::Processor;
use alacritty_terminal::vte::{Params, Parser, Perform};

use super::Dims;
use crate::Size;

/// Largest slice parsed between two looks at the scrollback.
const MAX_STEP: usize = 4 * 1024;

/// Identity of one history row: history rows never change, so the same cells at the same
/// address are the same line.
#[derive(Clone, Copy)]
struct Marker {
    address: usize,
    hash: u64,
}

/// The stable-numbering state of the primary screen's scrollback.
pub(super) struct Origin {
    capacity: usize,
    evicted: usize,
    epoch: u64,
    history: usize,
    /// The newest history row at the last look.
    marker: Option<Marker>,
    /// A resize may have pulled the marker back onto the screen.
    search_screen: bool,
    probe: Parser,
}

impl Origin {
    pub(super) fn new(capacity: usize) -> Self {
        Self {
            capacity,
            evicted: 0,
            epoch: 0,
            history: 0,
            marker: None,
            search_screen: false,
            probe: Parser::new(),
        }
    }

    /// Lines dropped off the top of the scrollback since the grid was created.
    pub(super) fn evicted(&self) -> usize {
        self.evicted
    }

    /// Changes whenever earlier stable line numbers became meaningless.
    pub(super) fn epoch(&self) -> u64 {
        self.epoch
    }

    /// Parses `bytes` into `term` in steps small enough that the marker row cannot be evicted
    /// and recycled between two looks. A step that loses it anyway bumps the epoch.
    pub(super) fn feed<T: EventListener>(
        &mut self,
        term: &mut Term<T>,
        parser: &mut Processor,
        bytes: &[u8],
    ) {
        let step = (self.capacity / 2).clamp(1, MAX_STEP);
        for slice in bytes.chunks(step) {
            let was_alt = is_alt(term);
            let mut seen = ClearSeen::default();
            self.probe.advance(&mut seen, slice);
            parser.advance(term, slice);
            // A history clear on the alternate screen leaves the primary scrollback alone.
            if seen.reset || (seen.history && !(was_alt && is_alt(term))) {
                self.invalidate(term);
            } else {
                self.sync(term);
            }
        }
    }

    /// Resizes `term`. A column change reflows every line, so earlier block anchors are dropped
    /// via an epoch bump rather than remapped (ConPTY async redraws invalidate local row predictions).
    pub(super) fn resize<T: EventListener>(&mut self, term: &mut Term<T>, size: Size) {
        let reflows = usize::from(size.cols) != term.columns();
        let shrunk = term.screen_lines().saturating_sub(usize::from(size.rows));
        let was_alt = is_alt(term);
        term.resize(Dims(size));
        // The primary scrollback is out of reach on the alternate screen: if the resize may
        // have evicted lines there, give up on the old numbers.
        let unseen_eviction = was_alt && self.history.saturating_add(shrunk) > self.capacity;
        if reflows || unseen_eviction {
            self.invalidate(term);
        } else {
            self.search_screen = true;
            self.sync(term);
        }
    }

    /// Drops trust in every earlier line number so stale block anchors are discarded cleanly
    /// instead of drifting after async PTY redraws or scrollback clears.
    pub(super) fn invalidate<T>(&mut self, term: &Term<T>) {
        self.epoch = self.epoch.wrapping_add(1);
        self.search_screen = false;
        if is_alt(term) {
            self.marker = None;
        } else {
            self.remember(term.grid());
        }
    }

    fn sync<T>(&mut self, term: &Term<T>) {
        if is_alt(term) {
            return;
        }
        let grid = term.grid();
        let history = grid.history_size();
        match self.marker {
            Some(marker) => match self.find(grid, marker) {
                Some(line) => {
                    // Lines pushed into history since the marker was the newest one.
                    let pushed = isize::try_from(-1 - line).unwrap_or(0);
                    let expected = self.history.saturating_add_signed(pushed);
                    let lost = expected.saturating_sub(history);
                    self.evicted = self.evicted.saturating_add(lost);
                }
                None => self.epoch = self.epoch.wrapping_add(1),
            },
            // Without a marker a full scrollback may already have dropped lines uncounted.
            None if history >= self.capacity => self.epoch = self.epoch.wrapping_add(1),
            None => {}
        }
        self.search_screen = false;
        self.remember(grid);
    }

    fn remember(&mut self, grid: &TermGrid<TermCell>) {
        self.history = grid.history_size();
        self.marker = (self.history > 0).then(|| marker_at(grid, Line(-1)));
    }

    fn find(&self, grid: &TermGrid<TermCell>, marker: Marker) -> Option<i32> {
        let history = i32::try_from(grid.history_size()).unwrap_or(i32::MAX);
        let screen = if self.search_screen {
            i32::try_from(grid.screen_lines()).unwrap_or(0)
        } else {
            0
        };
        (-history..0).rev().chain(0..screen).find(|&line| {
            address_of(grid, Line(line)) == marker.address
                && marker_at(grid, Line(line)).hash == marker.hash
        })
    }
}

fn is_alt<T>(term: &Term<T>) -> bool {
    term.mode().contains(TermMode::ALT_SCREEN)
}

fn address_of(grid: &TermGrid<TermCell>, line: Line) -> usize {
    std::ptr::from_ref(&grid[line][Column(0)]).addr()
}

fn marker_at(grid: &TermGrid<TermCell>, line: Line) -> Marker {
    let row = &grid[line];
    // FNV-1a over the row's characters.
    let hash = (0..grid.columns()).fold(0xcbf2_9ce4_8422_2325_u64, |hash, col| {
        (hash ^ u64::from(u32::from(row[Column(col)].c))).wrapping_mul(0x100_0000_01b3)
    });
    Marker {
        address: address_of(grid, line),
        hash,
    }
}

/// Spots `ESC[3J` (clear scrollback) and `ESC c` (full reset) in the output stream.
#[derive(Default)]
struct ClearSeen {
    history: bool,
    reset: bool,
}

impl Perform for ClearSeen {
    fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], _ignore: bool, action: char) {
        let first = params.iter().next().and_then(|param| param.first());
        if action == 'J' && intermediates.is_empty() && first == Some(&3) {
            self.history = true;
        }
    }

    fn esc_dispatch(&mut self, intermediates: &[u8], _ignore: bool, byte: u8) {
        if intermediates.is_empty() && byte == b'c' {
            self.reset = true;
        }
    }
}
