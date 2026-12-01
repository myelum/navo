//! Built-in terminal settings rows (`Section::Terminal`), choice tables, ranges, and value
//! accessors backed by `navo-store`'s `[terminal]` table.

use navo_store::{TerminalBell, TerminalCursor, TerminalStart};

use super::fields::{Choice, Control, F, Field, FieldSpec, Look, S, choice, spec};
use super::values::{Value, Values};
use crate::tokens::TerminalScheme;

const TERMINAL_STARTS: [Choice; 2] = [
    choice("settings-terminal-start-pane", "pane"),
    choice("settings-terminal-start-home", "home"),
];

pub(super) const TERMINAL_LINE_HEIGHTS: [Choice; 5] = [
    choice("1.0", "1.0"),
    choice("1.2", "1.2"),
    choice("1.4", "1.4"),
    choice("1.6", "1.6"),
    choice("1.8", "1.8"),
];

const LINE_HEIGHT_TENTHS: [u16; 5] = [10, 12, 14, 16, 18];

const TERMINAL_CURSORS: [Choice; 3] = [
    choice("settings-terminal-cursor-block", "block"),
    choice("settings-terminal-cursor-bar", "bar"),
    choice("settings-terminal-cursor-underline", "underline"),
];

pub(super) const TERMINAL_SCHEMES: [Choice; 6] = [
    choice("settings-terminal-scheme-navo", "navo"),
    choice("settings-terminal-scheme-one-dark", "one-dark"),
    choice("settings-terminal-scheme-catppuccin", "catppuccin"),
    choice("settings-terminal-scheme-tokyo-night", "tokyo-night"),
    choice("settings-terminal-scheme-gruvbox", "gruvbox"),
    choice("settings-terminal-scheme-dracula", "dracula"),
];

const TERMINAL_BELLS: [Choice; 3] = [
    choice("settings-terminal-bell-off", "off"),
    choice("settings-terminal-bell-tab", "tab"),
    choice("settings-terminal-bell-sound", "sound"),
];

/// Every built-in terminal setting shown on Settings → Terminal while `[modules] terminal` is on.
pub(super) const TERMINAL_FIELDS: [FieldSpec; 18] = [
    spec(
        (F::TerminalShell, S::Terminal, "terminal.shell"),
        ("settings-terminal-shell", "settings-terminal-shell-help"),
        Control::Text,
    ),
    spec(
        (F::TerminalStartIn, S::Terminal, "terminal.start-in"),
        (
            "settings-terminal-start-in",
            "settings-terminal-start-in-help",
        ),
        Control::Choices(&TERMINAL_STARTS, Look::Segments),
    ),
    spec(
        (F::TerminalPromptMarks, S::Terminal, "terminal.prompt-marks"),
        (
            "settings-terminal-prompt-marks",
            "settings-terminal-prompt-marks-help",
        ),
        Control::Toggle,
    ),
    spec(
        (F::TerminalFont, S::Terminal, "terminal.font"),
        ("settings-terminal-font", "settings-terminal-font-help"),
        Control::Text,
    ),
    spec(
        (F::TerminalFontSize, S::Terminal, "terminal.font-size"),
        (
            "settings-terminal-font-size",
            "settings-terminal-font-size-help",
        ),
        Control::Number,
    ),
    spec(
        (F::TerminalLineHeight, S::Terminal, "terminal.line-height"),
        (
            "settings-terminal-line-height",
            "settings-terminal-line-height-help",
        ),
        Control::Choices(&TERMINAL_LINE_HEIGHTS, Look::Segments),
    ),
    spec(
        (F::TerminalCursor, S::Terminal, "terminal.cursor"),
        ("settings-terminal-cursor", "settings-terminal-cursor-help"),
        Control::Choices(&TERMINAL_CURSORS, Look::Segments),
    ),
    spec(
        (F::TerminalBlink, S::Terminal, "terminal.blink"),
        ("settings-terminal-blink", "settings-terminal-blink-help"),
        Control::Toggle,
    ),
    spec(
        (F::TerminalScheme, S::Terminal, "terminal.scheme"),
        ("settings-terminal-scheme", "settings-terminal-scheme-help"),
        Control::Choices(&TERMINAL_SCHEMES, Look::TerminalSchemes),
    ),
    spec(
        (
            F::TerminalKeepReadable,
            S::Terminal,
            "terminal.keep-readable",
        ),
        (
            "settings-terminal-keep-readable",
            "settings-terminal-keep-readable-help",
        ),
        Control::Toggle,
    ),
    spec(
        (F::TerminalOpacity, S::Terminal, "terminal.opacity"),
        (
            "settings-terminal-opacity",
            "settings-terminal-opacity-help",
        ),
        Control::Number,
    ),
    spec(
        (F::TerminalPadding, S::Terminal, "terminal.padding"),
        (
            "settings-terminal-padding",
            "settings-terminal-padding-help",
        ),
        Control::Number,
    ),
    spec(
        (
            F::TerminalDrawerHeight,
            S::Terminal,
            "terminal.drawer-height",
        ),
        (
            "settings-terminal-drawer-height",
            "settings-terminal-drawer-height-help",
        ),
        Control::Number,
    ),
    spec(
        (F::TerminalSideWidth, S::Terminal, "terminal.side-width"),
        (
            "settings-terminal-side-width",
            "settings-terminal-side-width-help",
        ),
        Control::Number,
    ),
    spec(
        (F::TerminalScrollback, S::Terminal, "terminal.scrollback"),
        (
            "settings-terminal-scrollback",
            "settings-terminal-scrollback-help",
        ),
        Control::Number,
    ),
    spec(
        (
            F::TerminalCopyOnSelect,
            S::Terminal,
            "terminal.copy-on-select",
        ),
        (
            "settings-terminal-copy-on-select",
            "settings-terminal-copy-on-select-help",
        ),
        Control::Toggle,
    ),
    spec(
        (
            F::TerminalCtrlCCopies,
            S::Terminal,
            "terminal.ctrl-c-copies",
        ),
        (
            "settings-terminal-ctrl-c-copies",
            "settings-terminal-ctrl-c-copies-help",
        ),
        Control::Toggle,
    ),
    spec(
        (F::TerminalBell, S::Terminal, "terminal.bell"),
        ("settings-terminal-bell", "settings-terminal-bell-help"),
        Control::Choices(&TERMINAL_BELLS, Look::Segments),
    ),
];

/// Valid numeric bounds for built-in terminal numeric fields.
pub(super) fn number_range(field: Field) -> Option<(i64, i64)> {
    match field {
        Field::TerminalFontSize => Some((8, 36)),
        Field::TerminalOpacity => Some((30, 100)),
        Field::TerminalPadding => Some((0, 32)),
        Field::TerminalDrawerHeight => Some((10, 90)),
        Field::TerminalSideWidth => Some((240, 1200)),
        Field::TerminalScrollback => Some((100, 100_000)),
        _ => None,
    }
}

/// Converts a `TerminalLineHeight` pick index into tenths of a line (`10..=18`).
pub(super) fn line_height_tenths(pick: usize) -> u16 {
    LINE_HEIGHT_TENTHS.get(pick).copied().unwrap_or(14)
}

impl Values {
    /// Returns where new built-in terminal sessions start (`Pane` or `Home`).
    pub fn terminal_start_in(&self) -> TerminalStart {
        match self.get(Field::TerminalStartIn) {
            Value::Pick(1) => TerminalStart::Home,
            _ => TerminalStart::Pane,
        }
    }

    /// Returns the configured built-in terminal font family.
    pub fn terminal_font(&self) -> &str {
        match self.get(Field::TerminalFont) {
            Value::Text(text) if !text.trim().is_empty() => text.as_ref(),
            _ => navo_store::Terminal::DEFAULT_FONT,
        }
    }

    /// Returns the terminal grid font size in points, clamped to `8..=36` (default `13`).
    pub fn terminal_font_size(&self) -> u16 {
        match self.get(Field::TerminalFontSize) {
            Value::Number(value) => u16::try_from((*value).clamp(8, 36)).unwrap_or(13),
            _ => 13,
        }
    }

    /// Returns the terminal grid line-height multiplier (default `1.4`).
    pub fn terminal_line_height(&self) -> f32 {
        let pick = match self.get(Field::TerminalLineHeight) {
            Value::Pick(at) => *at,
            _ => 2,
        };
        f32::from(line_height_tenths(pick)) / 10.0
    }

    /// Returns the configured terminal cursor shape (`Block`, `Bar`, or `Underline`).
    pub fn terminal_cursor(&self) -> TerminalCursor {
        match self.get(Field::TerminalCursor) {
            Value::Pick(1) => TerminalCursor::Bar,
            Value::Pick(2) => TerminalCursor::Underline,
            _ => TerminalCursor::Block,
        }
    }

    /// Returns whether the terminal cursor blinks (always off under reduced motion).
    pub fn terminal_blink(&self) -> bool {
        self.flag(Field::TerminalBlink)
    }

    /// Returns the selected terminal colour scheme (`Navo` follows the live Navo theme).
    pub fn terminal_scheme(&self) -> TerminalScheme {
        let pick = match self.get(Field::TerminalScheme) {
            Value::Pick(at) => *at,
            _ => 0,
        };
        TerminalScheme::ALL
            .get(pick)
            .copied()
            .unwrap_or(TerminalScheme::Navo)
    }

    /// Returns whether low-contrast scheme colours are lifted to AA contrast.
    pub fn terminal_keep_readable(&self) -> bool {
        self.flag(Field::TerminalKeepReadable)
    }

    /// Returns the inner padding around the terminal grid in points (`0..=32`, default `8`).
    pub fn terminal_padding(&self) -> u16 {
        match self.get(Field::TerminalPadding) {
            Value::Number(value) => u16::try_from((*value).clamp(0, 32)).unwrap_or(8),
            _ => 8,
        }
    }

    /// Returns the scrollback history size in lines (`100..=100_000`, default `10_000`).
    pub fn terminal_scrollback(&self) -> usize {
        match self.get(Field::TerminalScrollback) {
            Value::Number(value) => usize::try_from((*value).clamp(100, 100_000)).unwrap_or(10_000),
            _ => 10_000,
        }
    }

    /// Returns the configured built-in terminal bell behaviour (never flashes).
    pub fn terminal_bell(&self) -> TerminalBell {
        match self.get(Field::TerminalBell) {
            Value::Pick(0) => TerminalBell::Off,
            Value::Pick(2) => TerminalBell::Sound,
            _ => TerminalBell::Tab,
        }
    }
}
