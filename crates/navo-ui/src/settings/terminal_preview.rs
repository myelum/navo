//! Terminal scheme picker cards and live preview element for Settings → Terminal's inspector.
//!
//! Reuses NV13c's [`TerminalGrid`] element with a fixed sample buffer so scheme, contrast lift,
//! typography, cursor, and padding changes preview live.

use std::sync::{Arc, OnceLock};

use gpui_kit::base::TestSupportExt;
use gpui_kit::{RenderOnce, Role};
use navo_store::TerminalCursor;
use navo_term::grid::{CursorShape, Grid, Snapshot, Viewport};
use navo_term::{Sink, Size};

use super::controls::Picks;
use super::values::{Change, Value, Values};
use super::{Handler, SheetEvent};
use crate::prelude::*;
use crate::terminal::{GridStyle, RowCache, TerminalGrid};
use crate::tokens::{self, TerminalColors, TerminalScheme, Theme};

const CARD_WIDTH: f32 = 80.0;
const SWATCH_HEIGHT: f32 = 42.0;
const PREVIEW_COLS: u16 = 38;
const PREVIEW_ROWS: u16 = 5;
const PREVIEW_HEIGHT: f32 = 112.0;

fn sample_snapshot() -> Arc<Snapshot> {
    static SNAP: OnceLock<Arc<Snapshot>> = OnceLock::new();
    Arc::clone(SNAP.get_or_init(|| {
        let grid = Grid::new(
            Size {
                cols: PREVIEW_COLS,
                rows: PREVIEW_ROWS,
            },
            16,
            || {},
        );
        let sample = concat!(
            "\x1b[1;34m~/navo\x1b[0m $ cargo test\r\n",
            "\x1b[32mok\x1b[0m  grid::damage  \x1b[33mwarn\x1b[0m\r\n",
            "\x1b[1;31merr\x1b[0m pty::timeout  \x1b[36m!= ->\x1b[0m\r\n",
            "\x1b[1;34m~/navo\x1b[0m $ ",
        );
        grid.output(sample.as_bytes());
        Arc::new(grid.snapshot(Viewport::default()))
    }))
}

fn to_grid_cursor(cursor: TerminalCursor) -> CursorShape {
    match cursor {
        TerminalCursor::Block => CursorShape::Block,
        TerminalCursor::Bar => CursorShape::Bar,
        TerminalCursor::Underline => CursorShape::Underline,
    }
}

/// Renders the 3-column grid of clickable terminal colour-scheme cards in the inspector.
pub(super) fn scheme_cards(picks: &Picks<'_>, keep_readable: bool) -> impl IntoElement + use<> {
    let t = picks.t;
    let cards = picks.options.iter().enumerate().map(|(index, option)| {
        let is_on = index == picks.at;
        let scheme = TerminalScheme::ALL
            .get(index)
            .copied()
            .unwrap_or(TerminalScheme::Navo);
        let palette = TerminalColors::from_scheme(scheme, t.mode, keep_readable, &t.colors);
        let card = div()
            .id(("settings-terminal-scheme", index))
            .role(Role::RadioButton)
            .aria_label(option.text())
            .aria_selected(is_on)
            .test_support()
            .flex()
            .flex_col()
            .gap(t.spacing.xs)
            .w(px(CARD_WIDTH))
            .cursor_pointer()
            .text_size(t.typography.tiny)
            .text_color(if is_on { t.colors.text } else { t.colors.muted })
            .when(is_on, |el| el.font_weight(FontWeight::SEMIBOLD))
            .child(scheme_swatch(t, palette, is_on))
            .child(div().truncate().child(option.text()));
        attach_pick(card, picks.send, picks.field, index)
    });
    div()
        .id("settings-terminal-schemes")
        .role(Role::RadioGroup)
        .aria_label(navo_l10n::tr("settings-terminal-scheme"))
        .test_support()
        .flex()
        .flex_wrap()
        .gap(t.spacing.md)
        .pt(t.spacing.sm)
        .children(cards)
}

fn scheme_swatch(t: &Theme, palette: TerminalColors, is_on: bool) -> Div {
    let dots = [1usize, 2, 3, 4, 5, 6].map(|idx| {
        div()
            .size(px(6.0))
            .rounded(t.radii.full)
            .bg(palette.ansi[idx])
    });
    div()
        .flex()
        .flex_col()
        .justify_between()
        .h(px(SWATCH_HEIGHT))
        .p(t.spacing.xs)
        .rounded(t.radii.md)
        .border_2()
        .border_color(if is_on {
            t.colors.accent
        } else {
            t.colors.line
        })
        .bg(palette.background)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .child(
                    div()
                        .h(px(3.0))
                        .w(px(28.0))
                        .rounded(t.radii.full)
                        .bg(palette.text),
                )
                .child(
                    div()
                        .h(px(7.0))
                        .w(px(4.0))
                        .rounded(px(1.0))
                        .bg(palette.cursor),
                ),
        )
        .child(div().flex().items_center().gap(px(3.0)).children(dots))
}

fn attach_pick<E: StatefulInteractiveElement>(
    element: E,
    send: Option<&Handler>,
    field: super::fields::Field,
    index: usize,
) -> E {
    let Some(send) = send.cloned() else {
        return element;
    };
    let change = Change {
        field,
        value: Value::Pick(index),
    };
    element.on_click(move |_, window, cx| send(&SheetEvent::Set(change.clone()), window, cx))
}

/// Live preview of the terminal grid inside Settings → Terminal's inspector.
#[derive(IntoElement)]
pub(super) struct TerminalPreview {
    scheme: TerminalScheme,
    keep_readable: bool,
    font: SharedString,
    font_size: u16,
    line_height: f32,
    cursor: TerminalCursor,
    padding: u16,
}

impl TerminalPreview {
    /// Captures the live terminal appearance values from `values` for preview rendering.
    pub(super) fn from_values(values: &Values) -> Self {
        Self {
            scheme: values.terminal_scheme(),
            keep_readable: values.terminal_keep_readable(),
            font: SharedString::from(values.terminal_font().to_owned()),
            font_size: values.terminal_font_size(),
            line_height: values.terminal_line_height(),
            cursor: values.terminal_cursor(),
            padding: values.terminal_padding(),
        }
    }
}

impl RenderOnce for TerminalPreview {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens::current(cx).clone();
        let colors =
            TerminalColors::from_scheme(self.scheme, t.mode, self.keep_readable, &t.colors);
        let cache = window.use_keyed_state("settings-terminal-preview-cache", cx, |_, _| {
            RowCache::new()
        });
        let style = GridStyle {
            font_family: Some(self.font),
            font_size: px(f32::from(self.font_size).clamp(10.0, 18.0)),
            line_height: self.line_height,
            padding: px(f32::from(self.padding).min(14.0)),
            colors: Some(colors),
            cursor_shape: Some(to_grid_cursor(self.cursor)),
            blink_enabled: false,
            bottom_radius: t.radii.md,
            ..GridStyle::default()
        };
        let label = SharedString::from(navo_l10n::tr("settings-terminal-preview"));
        div()
            .id("settings-terminal-preview")
            .role(Role::Region)
            .aria_label(label.clone())
            .test_support()
            .flex()
            .flex_col()
            .gap(t.spacing.xs)
            .child(
                div()
                    .text_size(t.typography.tiny)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.colors.muted)
                    .child(label),
            )
            .child(
                div()
                    .w_full()
                    .h(px(PREVIEW_HEIGHT))
                    .rounded(t.radii.md)
                    .border_1()
                    .border_color(t.colors.line)
                    .bg(colors.background)
                    .overflow_hidden()
                    .child(
                        TerminalGrid::new(sample_snapshot(), cache)
                            .style(style)
                            .height(px(PREVIEW_HEIGHT)),
                    ),
            )
    }
}
