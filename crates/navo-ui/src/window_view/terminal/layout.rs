//! Docked drawer/side-panel splitter layout, module-off notice, and title-bar button for the
//! built-in terminal host.

use std::path::PathBuf;

use super::NavoWindow;
use crate::prelude::*;
use crate::primitives::Splitter;
use crate::settings::{Change, Field, Value};
use crate::terminal::{
    DEFAULT_DRAWER_HEIGHT_PCT, DEFAULT_SIDE_WIDTH, MIN_DRAWER_HEIGHT, MIN_SIDE_WIDTH,
    SIDE_STACK_BELOW, TerminalOffNotice, TerminalPlacement, title_bar_terminal_button,
};
use crate::tokens;

pub(super) fn drawer_pct_to_ratio(pct: u16) -> f32 {
    1.0 - (f32::from(pct.clamp(10, 90)) / 100.0)
}

fn ratio_to_drawer_pct(ratio: f32) -> u16 {
    let pct = ((1.0 - ratio) * 100.0).round() as i64;
    u16::try_from(pct.clamp(10, 90)).unwrap_or(DEFAULT_DRAWER_HEIGHT_PCT)
}

pub(super) fn side_px_to_ratio(width_px: u16, viewport_w: f32) -> f32 {
    if !viewport_w.is_finite() || viewport_w <= 1.0 {
        return 0.65;
    }
    (1.0 - (f32::from(width_px.clamp(240, 1200)) / viewport_w)).clamp(0.1, 0.9)
}

fn ratio_to_side_px(ratio: f32, viewport_w: f32) -> u16 {
    if !viewport_w.is_finite() || viewport_w <= 1.0 {
        return DEFAULT_SIDE_WIDTH;
    }
    let px_val = ((1.0 - ratio) * viewport_w).round() as i64;
    u16::try_from(px_val.clamp(240, 1200)).unwrap_or(DEFAULT_SIDE_WIDTH)
}

pub(super) fn user_home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    const VARS: [&str; 2] = ["USERPROFILE", "HOME"];
    #[cfg(not(windows))]
    const VARS: [&str; 2] = ["HOME", "USERPROFILE"];
    VARS.into_iter()
        .filter_map(std::env::var_os)
        .find(|home| !home.is_empty())
        .map(PathBuf::from)
}

impl NavoWindow {
    /// Syncs the horizontal side-panel splitter ratio to the saved pixel `side-width` for `window`.
    pub(super) fn sync_side_splitter_for_viewport(&mut self, window: &Window, cx: &mut App) {
        let viewport_w = f32::from(window.viewport_size().width);
        self.terminal_host.last_side_viewport_w = Some(viewport_w);
        let ratio = side_px_to_ratio(self.values.terminal_side_width(), viewport_w);
        self.terminal_host.side_splitter.update(cx, |state, cx| {
            if (state.ratio() - ratio).abs() > 0.005 {
                state.set_ratio(ratio);
                cx.notify();
            }
        });
    }

    /// Re-syncs the side-panel splitter ratio when the main window width changes so the docked
    /// side panel preserves its configured pixel width instead of scaling proportionally.
    pub(in crate::window_view) fn sync_terminal_side_viewport(
        &mut self,
        window: &Window,
        cx: &mut App,
    ) {
        if !self.terminal_host.is_open || self.terminal_host.placement != TerminalPlacement::Side {
            return;
        }
        let viewport_w = f32::from(window.viewport_size().width);
        if viewport_w < f32::from(SIDE_STACK_BELOW) {
            return;
        }
        if self
            .terminal_host
            .last_side_viewport_w
            .is_some_and(|prev| (prev - viewport_w).abs() <= 0.5)
        {
            return;
        }
        self.sync_side_splitter_for_viewport(window, cx);
    }

    /// Wraps the main panes body in a vertical drawer [`Splitter`], a horizontal side-panel
    /// [`Splitter`] (falling back to stacked below 760 px), or returns `body` untouched when
    /// popped out to its own window.
    pub(in crate::window_view) fn wrap_terminal_drawer(
        &self,
        body: AnyElement,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !self.terminal_host.is_open {
            return body;
        }
        let Some(drawer) = self.terminal_host.drawer.clone() else {
            return body;
        };
        match self.terminal_host.placement {
            TerminalPlacement::Window => body,
            TerminalPlacement::Drawer => self.wrap_bottom_drawer(body, drawer, cx),
            TerminalPlacement::Side => {
                if window.viewport_size().width < SIDE_STACK_BELOW {
                    self.wrap_bottom_drawer(body, drawer, cx)
                } else {
                    self.wrap_side_panel(body, drawer, cx)
                }
            }
        }
    }

    fn wrap_bottom_drawer(
        &self,
        body: AnyElement,
        drawer: Entity<crate::terminal::TerminalDrawer>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let owner = cx.weak_entity();
        let resize_label = navo_l10n::tr("terminal-drawer-resize");
        let resize_tip = navo_l10n::tr("terminal-drawer-resize-tip");
        Splitter::new(
            "terminal-drawer-split",
            &self.terminal_host.drawer_splitter,
            body,
            drawer,
        )
        .vertical()
        .min_second(MIN_DRAWER_HEIGHT)
        .aria_label(resize_label)
        .tooltip(resize_tip)
        .on_commit(move |ratio, window, cx| {
            let pct = ratio_to_drawer_pct(ratio);
            let _ = owner.update(cx, |view, cx| {
                view.persist_terminal_drawer_height(pct, window, cx);
            });
        })
        .into_any_element()
    }

    fn wrap_side_panel(
        &self,
        body: AnyElement,
        drawer: Entity<crate::terminal::TerminalDrawer>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let owner = cx.weak_entity();
        let resize_label = navo_l10n::tr("terminal-side-resize");
        let resize_tip = navo_l10n::tr("terminal-side-resize-tip");
        Splitter::new(
            "terminal-side-split",
            &self.terminal_host.side_splitter,
            body,
            drawer,
        )
        .min_second(MIN_SIDE_WIDTH)
        .aria_label(resize_label)
        .tooltip(resize_tip)
        .on_commit(move |ratio, window, cx| {
            let width_px = ratio_to_side_px(ratio, f32::from(window.viewport_size().width));
            let _ = owner.update(cx, |view, cx| {
                view.persist_terminal_side_width(width_px, window, cx);
            });
        })
        .into_any_element()
    }

    fn persist_terminal_drawer_height(
        &mut self,
        pct: u16,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.values.terminal_drawer_height() == pct {
            return;
        }
        self.change_setting(
            Change {
                field: Field::TerminalDrawerHeight,
                value: Value::Number(i64::from(pct)),
            },
            window,
            cx,
        );
    }

    fn persist_terminal_side_width(
        &mut self,
        width_px: u16,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.values.terminal_side_width() == width_px {
            return;
        }
        self.change_setting(
            Change {
                field: Field::TerminalSideWidth,
                value: Value::Number(i64::from(width_px)),
            },
            window,
            cx,
        );
    }

    /// Turns the terminal module on from its off notice and opens the drawer.
    fn turn_on_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let on = Change {
            field: Field::ModuleTerminal,
            value: Value::Flag(true),
        };
        self.change_setting(on, window, cx);
        self.show_and_focus_terminal(window, cx);
    }

    /// Renders the module-off notice overlay when `Ctrl+\`` was pressed while the module is off.
    pub(in crate::window_view) fn terminal_off_notice_layer(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.terminal_host.off_notice {
            return None;
        }
        let t = tokens::current(cx);
        let turn_on = cx.weak_entity();
        let external = cx.weak_entity();
        let dismiss = cx.weak_entity();
        let notice = TerminalOffNotice::new(
            move |window, cx| {
                let _ = turn_on.update(cx, |view, cx| view.turn_on_terminal(window, cx));
            },
            move |window, cx| {
                let _ = external.update(cx, |view, cx| {
                    view.terminal_host.off_notice = false;
                    view.open_terminal(window, cx);
                    cx.notify();
                });
            },
            move |window, cx| {
                let _ = dismiss.update(cx, |view, cx| {
                    view.terminal_host.off_notice = false;
                    view.focus_core_pane(window, cx);
                    cx.notify();
                });
            },
        );
        Some(
            div()
                .absolute()
                .bottom(t.spacing.md)
                .right(t.spacing.md)
                .child(notice)
                .into_any_element(),
        )
    }

    /// Returns the title-bar Terminal button while `[modules] terminal` is on.
    pub(in crate::window_view) fn title_terminal_button(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.values.terminal_module_on() {
            return None;
        }
        let owner = cx.weak_entity();
        let is_popped_out = self.terminal_host.placement == TerminalPlacement::Window;
        Some(
            title_bar_terminal_button(
                self.terminal_host.is_open,
                is_popped_out,
                move |window, cx| {
                    let _ = owner.update(cx, |view, cx| view.toggle_terminal_button(window, cx));
                },
                cx,
            )
            .into_any_element(),
        )
    }
}
