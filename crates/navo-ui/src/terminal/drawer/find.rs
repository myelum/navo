//! Find-in-scrollback lifecycle, keyboard interception, and floating bar wiring for
//! [`TerminalDrawer`] (NV13i).

use std::rc::Rc;

use gpui_kit::component::input::InputEvent;
use gpui_kit::{Focusable, KeyDownEvent, Keystroke};

use super::super::find::{FindBarActions, FindBarModel, render_find_bar};
use super::super::sync_bar::SYNC_COMPACT_WIDTH;
use super::TerminalDrawer;
use crate::prelude::*;
use crate::primitives::text_field_state;
use crate::tokens;

impl TerminalDrawer {
    /// Opens (or re-focuses) the scrollback find bar (`Ctrl+Shift+F` or header search button).
    pub fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.input().is_none() {
            let input = text_field_state(navo_l10n::tr("terminal-find-placeholder"), window, cx);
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
            self.find.set_input(input, sub);
        }
        self.find.open();
        self.sync_find_for_active(true, cx);
        if let Some(input) = self.find.input().cloned() {
            let focus = input.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        }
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
        self.sync_find_for_active(false, cx);
        if let Some(line) = self.find.step(forward)
            && let Some(active) = self.active_session()
        {
            active.update(cx, |session, cx| session.scroll_line_into_view(line, cx));
        }
        cx.notify();
    }

    /// Toggles case-sensitive matching (`Alt+C`) and updates matches immediately.
    pub fn toggle_find_case(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.find.is_open() {
            return;
        }
        self.find.toggle_case();
        self.sync_find_for_active(true, cx);
        cx.notify();
    }

    /// Toggles regular-expression matching (`Alt+R`) and updates matches immediately.
    pub fn toggle_find_regex(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.find.is_open() {
            return;
        }
        self.find.toggle_regex();
        self.sync_find_for_active(true, cx);
        cx.notify();
    }

    pub(super) fn on_find_query_changed(&mut self, query: String, cx: &mut Context<Self>) {
        if self.find.set_query(query) {
            self.sync_find_for_active(true, cx);
            cx.notify();
        }
    }

    /// Refreshes cached scrollback matches for the active session when its revision or query changed.
    pub(super) fn sync_find_for_active(&mut self, scroll_to_match: bool, cx: &mut Context<Self>) {
        if !self.find.is_open() {
            return;
        }
        let Some(active) = self.active_session() else {
            return;
        };
        let target_line = self.find.sync(active.read(cx));
        if scroll_to_match && let Some(line) = target_line {
            active.update(cx, |session, cx| session.scroll_line_into_view(line, cx));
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
                count_text: self.find.count_text(),
                error: self.find.error(),
                has_matches: !self.find.match_lines().is_empty(),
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
