//! Find-in-scrollback lifecycle, keyboard interception, and floating bar wiring for
//! [`TerminalDrawer`] (NV13i).

use std::rc::Rc;
use std::time::Duration;

use gpui_kit::component::input::InputEvent;
use gpui_kit::{Focusable, KeyDownEvent, Keystroke};

use navo_term::grid::GridMetrics;

use super::super::find::{
    FindBarActions, FindBarModel, FindResults, MAX_FIND_MATCHES, ScanTarget, render_find_bar, scan,
};
use super::super::sync_bar::SYNC_COMPACT_WIDTH;
use super::TerminalDrawer;
use crate::prelude::*;
use crate::primitives::{TextFieldState, text_field_state};
use crate::tokens;

/// Output-driven rescans start at most this often, so streaming output never stalls the UI.
const RESCAN_DELAY: Duration = Duration::from_millis(150);

impl TerminalDrawer {
    /// Ensures the find text input and its subscription are bound to `window`, recreating and
    /// seeding it with the current query after the drawer moves to a different window.
    pub(super) fn ensure_find_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextFieldState> {
        let window_id = window.window_handle().window_id();
        if self.find.input_window() == Some(window_id)
            && let Some(input) = self.find.input().cloned()
        {
            return input;
        }
        let input = text_field_state(navo_l10n::tr("terminal-find-placeholder"), window, cx);
        let seed = self.find.query().to_owned();
        if !seed.is_empty() {
            input.update(cx, |state, cx| state.set_value(seed, window, cx));
        }
        let sub = cx.subscribe_in(
            &input,
            window,
            |drawer, entity, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    let query = entity.read(cx).value().to_string();
                    drawer.on_find_query_changed(query, cx);
                }
                InputEvent::PressEnter { shift, .. } => {
                    drawer.step_find(!*shift, window, cx);
                }
                _ => {}
            },
        );
        self.find.set_input(window_id, input.clone(), sub);
        input
    }

    /// Opens (or re-focuses) the scrollback find bar (`Ctrl+Shift+F` or header search button).
    pub fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.ensure_find_input(window, cx);
        let was_open = self.find.is_open();
        self.find.open();
        if !was_open {
            self.restart_find(true, cx);
        }
        let focus = input.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Closes the scrollback find bar and restores keyboard focus to the terminal grid.
    pub fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.find.is_open() {
            return;
        }
        self.find.close();
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Steps to the next (`forward == true`) or previous scrollback match and scrolls it into view.
    pub fn step_find(&mut self, forward: bool, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.find.is_open() {
            return;
        }
        self.refresh_find(cx);
        if let Some(line) = self.find.step(forward) {
            self.show_find_line(line, cx);
        }
        cx.notify();
    }

    /// Toggles case-sensitive matching (`Alt+C`) and updates matches immediately.
    pub fn toggle_find_case(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.find.is_open() {
            return;
        }
        self.find.toggle_case();
        self.restart_find(true, cx);
        cx.notify();
    }

    /// Toggles regular-expression matching (`Alt+R`) and updates matches immediately.
    pub fn toggle_find_regex(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.find.is_open() {
            return;
        }
        self.find.toggle_regex();
        self.restart_find(true, cx);
        cx.notify();
    }

    pub(super) fn on_find_query_changed(&mut self, query: String, cx: &mut Context<Self>) {
        if self.find.set_query(query) {
            self.restart_find(true, cx);
            cx.notify();
        }
    }

    /// Drops the shown results and scans at once: new query, options or session.
    pub(super) fn restart_find(&mut self, scroll_to_match: bool, cx: &mut Context<Self>) {
        if !self.find.is_open() {
            return;
        }
        self.find.reset();
        self.start_find_scan(scroll_to_match, cx);
    }

    /// Rescans shortly after the grid changed (output or resize). A scan already on its way is
    /// left to finish, so continuous output cannot starve it.
    pub(super) fn refresh_find(&mut self, cx: &mut Context<Self>) {
        if !self.find.is_open() || self.find.is_busy() || self.find.regex().is_none() {
            return;
        }
        let Some(target) = self.find_target(cx) else {
            return;
        };
        if self.find.covers(target) {
            return;
        }
        self.find.set_throttle(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RESCAN_DELAY).await;
            let _ = this.update(cx, |drawer, cx| drawer.start_find_scan(false, cx));
        }));
    }

    fn find_target(&self, cx: &App) -> Option<ScanTarget> {
        let active = self.active_session()?;
        let session = active.read(cx);
        Some(ScanTarget {
            session_id: session.id(),
            revision: session.grid_revision(),
        })
    }

    /// Searches the active session's scrollback on a background thread.
    fn start_find_scan(&mut self, scroll_to_match: bool, cx: &mut Context<Self>) {
        let (Some(regex), Some(target), Some(active)) = (
            self.find.regex(),
            self.find_target(cx),
            self.active_session(),
        ) else {
            return;
        };
        let grid = active.read(cx).grid_handle();
        let ticket = self.find.begin_scan(target);
        let generation = ticket.generation;
        let job = cx
            .background_spawn(async move { scan(&grid, &regex, MAX_FIND_MATCHES, &ticket.cancel) });
        self.find.set_scan_task(cx.spawn(async move |this, cx| {
            let results = job.await;
            let _ = this.update(cx, |drawer, cx| {
                drawer.finish_find_scan(generation, results, scroll_to_match, cx);
            });
        }));
    }

    fn finish_find_scan(
        &mut self,
        generation: u64,
        results: Option<FindResults>,
        scroll_to_match: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.find.apply(generation, results) {
            return;
        }
        if scroll_to_match && let Some(line) = self.find.active_line() {
            self.show_find_line(line, cx);
        }
        // The grid may have moved on (output, resize) while scanning.
        self.refresh_find(cx);
        cx.notify();
    }

    fn show_find_line(&self, line: usize, cx: &mut Context<Self>) {
        if let Some(active) = self.active_session() {
            active.update(cx, |session, cx| {
                session.scroll_stable_line_into_view(line, cx)
            });
        }
    }

    /// Handles `Esc`, `F3`/`Shift+F3`, `Alt+C`, and `Alt+R` while the find bar is open so they
    /// never leak bytes (such as `0x1b`) to the shell PTY.
    pub(super) fn handle_find_key(
        &mut self,
        keystroke: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.find.is_open() {
            return false;
        }
        let m = keystroke.modifiers;
        if keystroke.key == "escape" && !m.control && !m.alt && !m.platform {
            self.close_find(window, cx);
            return true;
        }
        if keystroke.key == "f3" && !m.control && !m.alt && !m.platform {
            self.step_find(!m.shift, window, cx);
            return true;
        }
        if m.alt && !m.control && !m.platform && keystroke.key.eq_ignore_ascii_case("c") {
            self.toggle_find_case(window, cx);
            return true;
        }
        if m.alt && !m.control && !m.platform && keystroke.key.eq_ignore_ascii_case("r") {
            self.toggle_find_regex(window, cx);
            return true;
        }
        false
    }

    pub(super) fn find_bar_layer(
        &self,
        metrics: &GridMetrics,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.find.is_open() {
            return None;
        }
        let input = self.find.input()?.clone();
        let width = self
            .measured_width
            .get()
            .unwrap_or_else(|| window.viewport_size().width);
        let t = tokens::current(cx);
        let weak_case = cx.weak_entity();
        let weak_regex = cx.weak_entity();
        let weak_prev = cx.weak_entity();
        let weak_next = cx.weak_entity();
        let weak_close = cx.weak_entity();
        let weak_key = cx.weak_entity();

        let bar = render_find_bar(
            FindBarModel {
                input,
                match_case: self.find.match_case(),
                use_regex: self.find.use_regex(),
                count_text: self.find.count_text(metrics),
                error: self.find.error(),
                has_matches: !self.find.match_lines(metrics).is_empty(),
                is_compact: width < SYNC_COMPACT_WIDTH,
            },
            FindBarActions {
                on_toggle_case: Rc::new(move |window, cx| {
                    let _ = weak_case.update(cx, |this, cx| this.toggle_find_case(window, cx));
                }),
                on_toggle_regex: Rc::new(move |window, cx| {
                    let _ = weak_regex.update(cx, |this, cx| this.toggle_find_regex(window, cx));
                }),
                on_prev: Rc::new(move |window, cx| {
                    let _ = weak_prev.update(cx, |this, cx| this.step_find(false, window, cx));
                }),
                on_next: Rc::new(move |window, cx| {
                    let _ = weak_next.update(cx, |this, cx| this.step_find(true, window, cx));
                }),
                on_close: Rc::new(move |window, cx| {
                    let _ = weak_close.update(cx, |this, cx| this.close_find(window, cx));
                }),
                on_capture_key: Rc::new(move |event: &KeyDownEvent, window, cx| {
                    let handled = weak_key
                        .update(cx, |this, cx| {
                            this.handle_find_key(&event.keystroke, window, cx)
                        })
                        .unwrap_or(false);
                    if handled {
                        cx.stop_propagation();
                    }
                }),
            },
            cx,
        );
        Some(
            div()
                .absolute()
                .top(t.spacing.sm)
                .right(px(tokens::RULER) + t.spacing.sm)
                .child(bar)
                .into_any_element(),
        )
    }
}
