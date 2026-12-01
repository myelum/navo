//! Clipboard, keyboard-input, clear, and rate-limited bell handling for [`TerminalDrawer`].

use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::component::input::Paste as InputPaste;
use gpui_kit::{
    ClipboardItem, KeyDownEvent, Keystroke, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent,
};
use navo_store::TerminalBell;
use navo_term::grid::SelectionMode;

use super::super::context_menu::{ContextMenuActions, ContextMenuModel, render_context_menu};
use super::super::input::{encode_key, encode_paste};
use super::super::selection::{click_selection_mode, pixel_to_cell};
use super::super::session::{SessionState, TerminalSession};
use super::TerminalDrawer;
use crate::prelude::*;
use crate::primitives::popup_menu;

/// Minimum interval between consecutive sound-mode terminal bells (coalesces BEL floods).
const BELL_SOUND_COOLDOWN: Duration = Duration::from_millis(300);

impl TerminalDrawer {
    /// Copies the active session's selected text to the clipboard without sending bytes to PTY.
    pub fn copy_selection(&mut self, cx: &mut Context<Self>) {
        let Some(active) = self.active_session() else {
            return;
        };
        if let Some(text) = active.read(cx).selected_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// Pastes clipboard text into the active session using bracketed paste when enabled. While
    /// the find field has focus the text goes there and nothing reaches the shell.
    pub fn paste_into_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.is_input_focused(window, cx) {
            window.dispatch_action(Box::new(InputPaste), cx);
            return;
        }
        let Some(active) = self.active_session() else {
            return;
        };
        if matches!(active.read(cx).state(), SessionState::Running) {
            self.paste_clipboard(&active, cx);
        }
    }

    /// Selects all non-empty scrollback and screen content in the active session.
    pub fn select_all_active(&mut self, cx: &mut Context<Self>) {
        let Some(active) = self.active_session() else {
            return;
        };
        active.update(cx, |session, cx| session.select_all(cx));
        cx.notify();
    }

    /// Clears the active session's visible screen, scrollback history, and selection.
    pub fn clear_active(&mut self, cx: &mut Context<Self>) {
        let Some(active) = self.active_session() else {
            return;
        };
        self.reset_block_selection();
        active.update(cx, |session, cx| session.clear_screen(cx));
        self.restart_find(false, cx);
        cx.notify();
    }

    pub(super) fn on_session_update(&mut self, session_id: u64, cx: &mut Context<Self>) {
        let Some(idx) = self
            .sessions
            .iter()
            .position(|entry| entry.entity.read(cx).id() == session_id)
        else {
            cx.notify();
            return;
        };
        let rang = self.sessions[idx]
            .entity
            .update(cx, |session, _| session.take_bell_rang());
        if rang {
            match self.prefs.bell {
                TerminalBell::Off => {}
                TerminalBell::Tab if idx != self.active => {
                    self.sessions[idx]
                        .entity
                        .update(cx, |session, cx| session.set_bell_marked(true, cx));
                }
                TerminalBell::Tab => {}
                TerminalBell::Sound => self.ring_bell_sound(idx, cx),
            }
        }
        if idx == self.active {
            self.refresh_find(cx);
        }
        cx.notify();
    }

    fn ring_bell_sound(&mut self, idx: usize, cx: &mut Context<Self>) {
        let now = Instant::now();
        if self
            .last_bell_sound
            .is_some_and(|last| now.duration_since(last) < BELL_SOUND_COOLDOWN)
        {
            return;
        }
        self.last_bell_sound = Some(now);
        if !(self.on_bell_sound)() && idx != self.active {
            // Sound suppressed (e.g., Windows SoundSentry enabled): fall back to static tab mark.
            self.sessions[idx]
                .entity
                .update(cx, |session, cx| session.set_bell_marked(true, cx));
        }
    }

    pub(super) fn handle_running_key(
        &self,
        active: &Entity<TerminalSession>,
        event: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) {
        if is_ctrl_c(&event.keystroke)
            && self.prefs.ctrl_c_copies
            && let Some(text) = active.read(cx).selected_text()
        {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            active.update(cx, |session, cx| {
                session.clear_selection(cx);
            });
            cx.stop_propagation();
            return;
        }
        let modes = active.read(cx).modes();
        let Some(bytes) = encode_key(&event.keystroke, modes) else {
            return;
        };
        active.update(cx, |session, cx| {
            session.clear_selection(cx);
            if session.send_bytes(&bytes).is_ok() {
                cx.notify();
            }
        });
        cx.stop_propagation();
    }

    fn paste_clipboard(&self, active: &Entity<TerminalSession>, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        let modes = active.read(cx).modes();
        let bytes = encode_paste(&text, modes);
        active.update(cx, |session, cx| {
            session.clear_selection(cx);
            if session.send_bytes(&bytes).is_ok() {
                cx.notify();
            }
        });
    }

    pub(super) fn on_grid_left_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _ = popup_menu::dismiss(&self.context_menu, cx);
        window.focus(&self.focus, cx);
        let Some(layout) = self.grid_layout.get() else {
            return;
        };
        let Some(active) = self.active_session() else {
            return;
        };
        let cell = pixel_to_cell(event.position, layout);
        let mode = click_selection_mode(event.click_count);
        self.selecting = true;
        self.selection_mode = mode;
        self.dragged = false;
        active.update(cx, |session, cx| session.start_selection(cell, mode, cx));
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn on_grid_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.selecting || event.pressed_button != Some(MouseButton::Left) {
            self.update_block_hover(event.position, cx);
            return;
        }
        let Some(layout) = self.grid_layout.get() else {
            return;
        };
        let Some(active) = self.active_session() else {
            return;
        };
        self.dragged = true;
        let cell = pixel_to_cell(event.position, layout);
        let changed = active.update(cx, |session, cx| session.update_selection(cell, cx));
        if changed {
            cx.notify();
        }
    }

    pub(super) fn on_grid_left_up(
        &mut self,
        _: &MouseUpEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.selecting {
            return;
        }
        self.selecting = false;
        let Some(active) = self.active_session() else {
            return;
        };
        active.update(cx, |session, _| session.end_selection());
        if !self.dragged && self.selection_mode == SelectionMode::Simple {
            active.update(cx, |session, cx| {
                session.clear_selection(cx);
            });
            return;
        }
        if self.prefs.copy_on_select
            && let Some(text) = active.read(cx).selected_text()
        {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    pub(super) fn on_grid_right_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selecting = false;
        if let Some(active) = self.active_session() {
            active.update(cx, |session, _| session.end_selection());
        }
        window.focus(&self.focus, cx);
        self.context_menu_pos = event.position;
        popup_menu::open(&self.context_menu, window, cx);
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn context_menu_layer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.context_menu.read(cx).is_open {
            return None;
        }
        let has_selection = self
            .active_session()
            .is_some_and(|session| session.read(cx).has_selection());
        let weak_copy = cx.weak_entity();
        let weak_paste = cx.weak_entity();
        let weak_all = cx.weak_entity();
        let weak_clear = cx.weak_entity();
        let model = ContextMenuModel {
            menu: self.context_menu.clone(),
            position: self.context_menu_pos,
            has_selection,
        };
        let actions = ContextMenuActions {
            on_copy: Rc::new(move |_, cx| {
                let _ = weak_copy.update(cx, |this, cx| this.copy_selection(cx));
            }),
            on_paste: Rc::new(move |window, cx| {
                let _ = weak_paste.update(cx, |this, cx| this.paste_into_active(window, cx));
            }),
            on_select_all: Rc::new(move |_, cx| {
                let _ = weak_all.update(cx, |this, cx| this.select_all_active(cx));
            }),
            on_clear: Rc::new(move |_, cx| {
                let _ = weak_clear.update(cx, |this, cx| this.clear_active(cx));
            }),
        };
        Some(render_context_menu(model, actions, cx))
    }
}

fn is_ctrl_c(keystroke: &Keystroke) -> bool {
    let m = keystroke.modifiers;
    keystroke.key.eq_ignore_ascii_case("c") && m.control && !m.shift && !m.alt && !m.platform
}
