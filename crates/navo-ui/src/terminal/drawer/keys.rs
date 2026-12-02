//! Keyboard routing and resize-debounce helpers for [`TerminalDrawer`].

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::{KeyDownEvent, Keystroke};
use navo_term::Size;

use super::super::input::{is_toggle_shortcut, is_window_close_shortcut};
use super::super::session::{SessionState, TerminalSession};
use super::{RESIZE_DEBOUNCE, TerminalDrawer};
use crate::prelude::*;

impl TerminalDrawer {
    pub(super) fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let marks_keys = is_block_shortcut(&event.keystroke) && self.takes_mark_keys(cx);
        if marks_keys
            || is_session_shortcut(&event.keystroke)
            || is_toggle_shortcut(&event.keystroke)
            || is_window_close_shortcut(&event.keystroke)
        {
            return;
        }
        if self.handle_find_key(&event.keystroke, window, cx) {
            cx.stop_propagation();
            return;
        }
        if self.find.is_input_focused(window, cx) {
            return;
        }
        let Some(active) = self.active_session() else {
            return;
        };
        match active.read(cx).state() {
            SessionState::MissingShell(_) => {
                if is_plain_enter(&event.keystroke) {
                    self.start_fallback_active(window, cx);
                    cx.stop_propagation();
                }
            }
            SessionState::Exited(_) => {
                if is_plain_enter(&event.keystroke) {
                    self.restart_active(window, cx);
                    cx.stop_propagation();
                }
            }
            SessionState::Running => self.handle_running_key(&active, event, cx),
        }
    }

    pub(super) fn sync_measured_size(&mut self, cx: &mut Context<Self>) {
        let dims = self.measured_dims.get();
        if dims.0 == 0 || dims.1 == 0 || dims == self.pending_dims {
            return;
        }
        self.pending_dims = dims;
        let Some(session) = self.active_session() else {
            return;
        };
        self.resize_task = Some(cx.spawn(async move |_, cx| {
            cx.background_executor().timer(RESIZE_DEBOUNCE).await;
            session.update(cx, |session, cx| apply_resize(session, dims, cx));
        }));
    }
}

pub(super) fn current_size(measured: &Rc<Cell<(u16, u16)>>) -> Size {
    let (cols, rows) = measured.get();
    Size {
        cols: if cols == 0 { 80 } else { cols },
        rows: if rows == 0 { 24 } else { rows },
    }
}

pub(super) fn apply_resize(
    session: &mut TerminalSession,
    dims: (u16, u16),
    cx: &mut Context<TerminalSession>,
) {
    if session.resize(dims.0, dims.1).is_ok() {
        cx.notify();
    }
}

fn is_plain_enter(keystroke: &Keystroke) -> bool {
    let m = keystroke.modifiers;
    keystroke.key == "enter" && !m.control && !m.alt && !m.shift && !m.platform
}

/// `Ctrl+Up`/`Ctrl+Down`, which belong to the shell unless command marks apply.
fn is_block_shortcut(keystroke: &Keystroke) -> bool {
    let m = keystroke.modifiers;
    m.control
        && !m.alt
        && !m.shift
        && !m.platform
        && matches!(keystroke.key.as_str(), "up" | "down")
}

fn is_session_shortcut(keystroke: &Keystroke) -> bool {
    let m = keystroke.modifiers;
    if !m.control || m.alt || m.platform {
        return false;
    }
    if keystroke.key == "tab" {
        return true;
    }
    m.shift
        && (keystroke.key.eq_ignore_ascii_case("t")
            || keystroke.key.eq_ignore_ascii_case("w")
            || keystroke.key.eq_ignore_ascii_case("h")
            || keystroke.key.eq_ignore_ascii_case("c")
            || keystroke.key.eq_ignore_ascii_case("v")
            || keystroke.key.eq_ignore_ascii_case("o")
            || keystroke.key.eq_ignore_ascii_case("f")
            || keystroke.key.eq_ignore_ascii_case("m")
            || keystroke.key == "space"
            || keystroke.key == "enter")
}
