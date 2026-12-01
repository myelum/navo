//! Command-block navigation, Copy output/command, ruler jump, hover tracking, wheel scrolling,
//! and calm status toast helpers for [`TerminalDrawer`].

use std::rc::Rc;
use std::time::Duration;

use gpui_kit::{ClipboardItem, Pixels, Point, ScrollDelta, ScrollEvent};

use super::super::marks::{
    BlockStep, GutterModel, OverlayActions, OverlayModel, RulerModel, block_at_line,
    render_block_overlays, render_gutter, render_ruler, render_toast, step_current_block,
};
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
            .blocks()
            .into_iter()
            .find(|b| b.id == block_id && b.is_command())
            .map(|b| b.prompt_line);
        let Some(line) = prompt_line else {
            return;
        };
        self.current_block = Some(block_id);
        active.update(cx, |session, cx| session.scroll_line_into_view(line, cx));
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Moves the current command-block selection backward (`Ctrl+Up`) or forward (`Ctrl+Down`).
    pub(crate) fn step_block(
        &mut self,
        step: BlockStep,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.prefs.prompt_marks {
            return;
        }
        let Some(active) = self.active_session() else {
            return;
        };
        let blocks = active.read(cx).blocks();
        let next = step_current_block(&blocks, self.current_block, step);
        self.current_block = next;
        if let Some(id) = next
            && let Some(line) = blocks.iter().find(|b| b.id == id).map(|b| b.prompt_line)
        {
            active.update(cx, |session, cx| session.scroll_line_into_view(line, cx));
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Copies ONLY the output rows of `block_id` (or current/latest command block) and shows a toast.
    pub fn copy_block_output(&mut self, block_id: Option<u64>, cx: &mut Context<Self>) {
        let Some((active, id)) = self.resolve_block_target(block_id, cx) else {
            return;
        };
        if let Some(text) = active.read(cx).command_output_text(id) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.show_toast(navo_l10n::tr("terminal-toast-copied-output"), cx);
        }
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

    /// Scrolls the active session so absolute scrollback line `abs_line` is in view.
    pub fn jump_to_line(&mut self, abs_line: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(active) = self.active_session() else {
            return;
        };
        active.update(cx, |session, cx| {
            session.scroll_line_into_view(abs_line, cx)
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
            let top_abs = session
                .history_len()
                .saturating_sub(session.display_offset());
            let abs_line = top_abs.saturating_add(row);
            let blocks = session.blocks();
            block_at_line(&blocks, abs_line, session.cursor_line())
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
    ) -> Option<(Entity<super::super::TerminalSession>, u64)> {
        if !self.prefs.prompt_marks {
            return None;
        }
        let active = self.active_session()?;
        let blocks = active.read(cx).blocks();
        let target = explicit
            .or(self.current_block)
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
