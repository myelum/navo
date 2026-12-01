//! Pointer-to-cell mapping, terminal interaction preferences, and non-flashing bell sound hook.

use gpui_kit::{Pixels, Point};
use navo_store::TerminalBell;
use navo_term::grid::{SelectionMode, Side};

/// Measured pixel geometry of the painted terminal grid for hit-testing pointer events.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct GridLayout {
    pub origin: Point<Pixels>,
    pub cell_width: Pixels,
    pub cell_height: Pixels,
    pub cols: u16,
    pub rows: u16,
}

/// Interactive behaviour preferences for the built-in terminal drawer (NV13g, NV13h).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalPrefs {
    /// Whether releasing a non-empty drag selection automatically copies to the clipboard.
    pub copy_on_select: bool,
    /// Whether `Ctrl+C` copies an active selection instead of sending `0x03` to the shell.
    pub ctrl_c_copies: bool,
    /// Bell notification mode (`Off`, `Tab`, or `Sound`; never flashes).
    pub bell: TerminalBell,
    /// Whether OSC 133 gutter marks, block overlays, and command ticks are shown.
    pub prompt_marks: bool,
}

impl Default for TerminalPrefs {
    fn default() -> Self {
        Self {
            copy_on_select: false,
            ctrl_c_copies: true,
            bell: TerminalBell::Tab,
            prompt_marks: true,
        }
    }
}

/// Maps a window-relative pointer `position` onto a visible `(row, col, side)` cell anchor.
#[must_use]
pub(crate) fn pixel_to_cell(position: Point<Pixels>, layout: GridLayout) -> (usize, usize, Side) {
    let cw = f32::from(layout.cell_width);
    let ch = f32::from(layout.cell_height);
    if cw <= 0.0 || ch <= 0.0 || layout.cols == 0 || layout.rows == 0 {
        return (0, 0, Side::Left);
    }
    let max_row = usize::from(layout.rows.saturating_sub(1));
    let max_col = usize::from(layout.cols.saturating_sub(1));
    let dx = f32::from(position.x - layout.origin.x);
    let dy = f32::from(position.y - layout.origin.y);

    let row = if dy <= 0.0 {
        0
    } else {
        ((dy / ch).floor() as usize).min(max_row)
    };
    let (col, side) = if dx <= 0.0 {
        (0, Side::Left)
    } else {
        let raw_col = (dx / cw).floor() as usize;
        if raw_col > max_col {
            (max_col, Side::Right)
        } else {
            let frac = (dx / cw) - (raw_col as f32);
            let side = if frac < 0.5 { Side::Left } else { Side::Right };
            (raw_col, side)
        }
    };
    (row, col, side)
}

/// Maps pointer click count (`1`, `2`, `3+`) to [`SelectionMode`].
#[must_use]
pub(crate) fn click_selection_mode(click_count: usize) -> SelectionMode {
    match click_count {
        2 => SelectionMode::Word,
        n if n >= 3 => SelectionMode::Line,
        _ => SelectionMode::Simple,
    }
}

/// Triggers a quiet non-blocking system bell sound via `navo-term` (guarded against Windows
/// SoundSentry visual flashes; returns `false` on non-Windows and in tests so callers fall back
/// to the static tab bell indicator).
pub fn play_bell_sound() -> bool {
    navo_term::play_safe_bell()
}
