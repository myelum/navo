//! Clipboard, keyboard-input, clear, and rate-limited bell handling for [`TerminalDrawer`].

use std::time::{Duration, Instant};

use gpui_kit::{ClipboardItem, KeyDownEvent, Keystroke};
use navo_store::TerminalBell;

use super::super::input::{encode_key, encode_paste};
use super::super::session::{SessionState, TerminalSession};
use super::TerminalDrawer;
use crate::prelude::*;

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

    /// Pastes clipboard text into the active session using bracketed paste when enabled.
    pub fn paste_into_active(&mut self, cx: &mut Context<Self>) {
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
}

fn is_ctrl_c(keystroke: &Keystroke) -> bool {
    let m = keystroke.modifiers;
    keystroke.key.eq_ignore_ascii_case("c") && m.control && !m.shift && !m.alt && !m.platform
}
