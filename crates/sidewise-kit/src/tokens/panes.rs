//! The file panes' grounds and row washes (Deep Water). The washes are translucent so one set
//! composites on both the focused and the idle pane.

use gpui_kit::{Hsla, transparent_black};

use super::design_b::ok;
use super::palette::{Tokens, lch};
use super::{Mode, SystemPalette};

/// Where the idle pane sits between the window ground and the focused pane.
const IDLE_STEP: f32 = 0.55;
/// Where the strong line sits between the hairline and the faint ink.
const STRONG_LINE_STEP: f32 = 0.29;
const CURSOR_ALPHA: f32 = 0.16;
const CURSOR_EDGE_ALPHA: f32 = 0.55;
const MARK_ALPHA: f32 = 0.085;
const HOVER_ALPHA: f32 = 0.045;

/// The grounds of the two kinds of pane and everything a file row draws on them.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct PaneLook {
    /// The focused pane.
    pub active: Hsla,
    /// A pane without focus sits one step lower.
    pub idle: Hsla,
    /// The accent line along the top of the focused pane.
    pub edge: Hsla,
    /// The wash under the focused pane's header; it fades to nothing.
    pub lift: Hsla,
    /// A line stronger than the hairline: idle cursor, floating bars.
    pub line_strong: Hsla,
    /// A row under the pointer.
    pub hover: Hsla,
    /// The cursor row of the focused pane, and its edge.
    pub cursor: Hsla,
    pub cursor_edge: Hsla,
    /// A marked row, and the text on it.
    pub mark: Hsla,
    pub mark_text: Hsla,
    /// The two leaves of the folder icon.
    pub folder: Hsla,
    pub folder_back: Hsla,
}

fn folder_front(mode: Mode) -> Hsla {
    match mode {
        Mode::Light => ok(76., 0.13, 80.),
        Mode::Dark => ok(80., 0.11, 80.),
    }
}

fn folder_back(mode: Mode) -> Hsla {
    match mode {
        Mode::Light => ok(66., 0.13, 70.),
        Mode::Dark => ok(70., 0.11, 72.),
    }
}

pub(super) fn pane_look(mode: Mode, t: &Tokens) -> PaneLook {
    let accent = t.accent.color();
    let (lift_alpha, ink, mark_text) = match mode {
        Mode::Light => (
            0.09,
            ok(30., 0.04, 240.),
            lch(41., t.accent.c, t.accent.h + 6.),
        ),
        Mode::Dark => (
            0.075,
            ok(95., 0.02, 230.),
            lch(87., t.accent.c * 0.74, t.accent.h - 4.),
        ),
    };
    PaneLook {
        active: t.surface.color(),
        idle: t.bg.mix(t.surface, IDLE_STEP).color(),
        edge: accent,
        lift: accent.opacity(lift_alpha),
        line_strong: t.border.mix(t.border_strong, STRONG_LINE_STEP).color(),
        hover: ink.opacity(HOVER_ALPHA),
        cursor: accent.opacity(CURSOR_ALPHA),
        cursor_edge: accent.opacity(CURSOR_EDGE_ALPHA),
        mark: accent.opacity(MARK_ALPHA),
        mark_text: mark_text.color(),
        folder: folder_front(mode),
        folder_back: folder_back(mode),
    }
}

/// The Windows contrast mapping: no washes, only system colours.
pub(super) fn contrast_panes(p: &SystemPalette) -> PaneLook {
    PaneLook {
        active: p.window,
        idle: p.window,
        edge: p.highlight,
        lift: transparent_black(),
        line_strong: p.window_text,
        hover: transparent_black(),
        cursor: p.highlight,
        cursor_edge: p.highlight,
        mark: transparent_black(),
        mark_text: p.hot_light,
        folder: p.window_text,
        folder_back: p.window_text,
    }
}
