//! Command-block navigation, Copy output/command, ruler jump, hover tracking, wheel scrolling,
//! and calm status toast helpers for [`TerminalDrawer`].

use std::rc::Rc;
use std::time::Duration;

use gpui_kit::{ClipboardItem, Pixels, Point, ScrollDelta, ScrollEvent};
use navo_term::grid::{ExtractedText, GridMetrics};

use super::super::marks::{
    BlockStep, GutterModel, OverlayActions, OverlayModel, RulerModel, block_at_line,
    render_block_overlays, render_gutter, render_ruler, render_toast, step_current_block,
};
use super::super::session::TerminalSession;
use super::TerminalDrawer;
use crate::prelude::*;
use crate::tokens;

/// Duration a calm copy-confirmation toast stays visible before fading out.
const TOAST_DURATION: Duration = Duration::from_millis(2200);
/// Default lines scrolled per wheel notch when pixel deltas are small.
const WHEEL_LINES_PER_STEP: f32 = 3.0;

impl TerminalDrawer {
    /// Selects `block_id` as the current command block and scrolls its prompt into view.
    pub fn select_block(&mut self, block_id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if !self.prefs.prompt_marks {
            return;
        }
        let Some(active) = self.active_session() else {
            return;
        };
        let prompt_line = active
            .read(cx)
            .live_blocks()
            .find(block_id)
            .filter(|block| block.is_command())
            .map(|block| block.prompt_line);
        let Some(line) = prompt_line else {
            return;
        };
        self.current_block = Some(block_id);
        active.update(cx, |session, cx| {
            session.scroll_stable_line_into_view(line, cx)
        });
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Whether command marks apply: enabled, reported by the shell, and no full-screen app.
    pub(super) fn marks_active(&self, session: &TerminalSession, metrics: &GridMetrics) -> bool {
        self.prefs.prompt_marks && !metrics.alt_screen && session.has_prompt_marks()
    }

    /// Whether the active session takes `Ctrl+Up`/`Ctrl+Down`; otherwise they go to the shell.
    pub(super) fn takes_mark_keys(&self, cx: &App) -> bool {
        self.active_session().is_some_and(|active| {
            let session = active.read(cx);
            self.marks_active(session, &session.grid_metrics())
        })
    }

    /// Moves the current command-block selection backward (`Ctrl+Up`) or forward (`Ctrl+Down`).
    pub(crate) fn step_block(
        &mut self,
        step: BlockStep,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.takes_mark_keys(cx) {
            // Let the keystroke continue to the shell.
            cx.propagate();
            return;
        }
        let Some(active) = self.active_session() else {
            return;
        };
        let blocks = active.read(cx).live_blocks();
        let next = step_current_block(&blocks, self.current_block, step);
        self.current_block = next;
        if let Some(line) = next
            .and_then(|id| blocks.find(id))
            .map(|block| block.prompt_line)
        {
            active.update(cx, |session, cx| {
                session.scroll_stable_line_into_view(line, cx)
            });
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Copies ONLY the output rows of `block_id` (or current/latest command block) and shows a
    /// toast. The text is read off the UI thread.
    pub fn copy_block_output(&mut self, block_id: Option<u64>, cx: &mut Context<Self>) {
        let Some((active, id)) = self.resolve_block_target(block_id, cx) else {
            return;
        };
        let Some(request) = active.read(cx).output_request(id) else {
            return;
        };
        let read = cx.background_spawn(async move { request.read() });
        self.copy_task = Some(cx.spawn(async move |this, cx| {
            let output = read.await;
            let _ = this.update(cx, |drawer, cx| drawer.finish_copy_output(output, cx));
        }));
    }

    fn finish_copy_output(&mut self, output: Option<ExtractedText>, cx: &mut Context<Self>) {
        let Some(output) = output else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(output.text));
        let toast = if output.truncated {
            "terminal-toast-copied-output-truncated"
        } else {
            "terminal-toast-copied-output"
        };
        self.show_toast(navo_l10n::tr(toast), cx);
    }

    /// Copies the command text of `block_id` (or current/latest command block) and shows a toast.
    pub fn copy_block_command(&mut self, block_id: Option<u64>, cx: &mut Context<Self>) {
        let Some((active, id)) = self.resolve_block_target(block_id, cx) else {
            return;
        };
        if let Some(text) = active.read(cx).command_text(id) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.show_toast(navo_l10n::tr("terminal-toast-copied-command"), cx);
        }
    }

    /// Scrolls the active session so retained position `position` is in view.
    pub fn jump_to_line(&mut self, position: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(active) = self.active_session() else {
            return;
        };
        active.update(cx, |session, cx| {
            session.scroll_line_into_view(position, cx)
        });
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Displays a calm status toast at the bottom of the drawer, auto-dismissing after a short delay.
    pub(super) fn show_toast(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.toast = Some(message.into());
        self.toast_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TOAST_DURATION).await;
            let _ = this.update(cx, |drawer, cx| {
                drawer.toast = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn reset_block_selection(&mut self) {
        self.current_block = None;
        self.hovered_block = None;
    }

    pub(super) fn update_block_hover(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if !self.prefs.prompt_marks {
            if self.hovered_block.take().is_some() {
                cx.notify();
            }
            return;
        }
        let Some(layout) = self.grid_layout.get() else {
            return;
        };
        let ch = f32::from(layout.cell_height);
        if ch <= 0.0 {
            return;
        }
        let Some(active) = self.active_session() else {
            return;
        };
        let dy = f32::from(position.y - layout.origin.y);
        let next = if dy < 0.0 {
            None
        } else {
            let row = (dy / ch).floor() as usize;
            let session = active.read(cx);
            let blocks = session.live_blocks();
            let metrics = blocks.metrics;
            let top = metrics.history.saturating_sub(session.display_offset());
            let line = (metrics.origin + top).saturating_add(row);
            block_at_line(&blocks, line, metrics.origin + metrics.cursor_line)
        };
        if self.hovered_block != next {
            self.hovered_block = next;
            cx.notify();
        }
    }

    pub(super) fn on_grid_scroll_wheel(
        &mut self,
        event: &ScrollEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(active) = self.active_session() else {
            return;
        };
        let cell_h = self
            .grid_layout
            .get()
            .map_or(18.0, |l| f32::from(l.cell_height).max(1.0));
        let delta_lines = match event.delta {
            ScrollDelta::Lines(delta) => (delta.y * WHEEL_LINES_PER_STEP).round() as isize,
            ScrollDelta::Pixels(delta) => (f32::from(delta.y) / cell_h).round() as isize,
        };
        if delta_lines != 0 {
            active.update(cx, |session, cx| session.scroll_by(delta_lines, cx));
            cx.stop_propagation();
        }
    }

    fn resolve_block_target(
        &self,
        explicit: Option<u64>,
        cx: &App,
    ) -> Option<(Entity<TerminalSession>, u64)> {
        if !self.prefs.prompt_marks {
            return None;
        }
        let active = self.active_session()?;
        let blocks = active.read(cx).live_blocks();
        let current = self.current_block.filter(|&id| blocks.find(id).is_some());
        let target = explicit
            .or(current)
            .or_else(|| blocks.iter().rev().find(|b| b.is_command()).map(|b| b.id))?;
        Some((active, target))
    }

    pub(super) fn build_gutter(
        &self,
        model: GutterModel<'_>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let weak = cx.weak_entity();
        render_gutter(
            model,
            Rc::new(move |id, window, cx| {
                let _ = weak.update(cx, |this, cx| this.select_block(id, window, cx));
            }),
            cx,
        )
    }

    pub(super) fn build_overlays(
        &self,
        model: OverlayModel<'_>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let weak_out = cx.weak_entity();
        let weak_cmd = cx.weak_entity();
        render_block_overlays(
            model,
            OverlayActions {
                on_copy_output: Rc::new(move |id, _, cx| {
                    let _ = weak_out.update(cx, |this, cx| this.copy_block_output(Some(id), cx));
                }),
                on_copy_command: Rc::new(move |id, _, cx| {
                    let _ = weak_cmd.update(cx, |this, cx| this.copy_block_command(Some(id), cx));
                }),
            },
            cx,
        )
    }

    pub(super) fn build_ruler(&self, model: RulerModel<'_>, cx: &mut Context<Self>) -> AnyElement {
        let weak = cx.weak_entity();
        render_ruler(
            model,
            Rc::new(move |line, window, cx| {
                let _ = weak.update(cx, |this, cx| this.jump_to_line(line, window, cx));
            }),
            cx,
        )
    }

    pub(super) fn toast_layer(&self, cx: &App) -> Option<AnyElement> {
        let message = self.toast.clone()?;
        let t = tokens::current(cx);
        Some(
            div()
                .absolute()
                .bottom(t.spacing.md)
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(render_toast(message, cx))
                .into_any_element(),
        )
    }
}
