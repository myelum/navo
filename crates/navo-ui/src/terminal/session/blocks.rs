//! Command-block queries and scrollback viewport navigation for [`TerminalSession`].

use gpui_kit::Context;
use navo_term::{CommandBlock, PromptState};

use super::TerminalSession;

impl TerminalSession {
    /// Tracked OSC 133 command blocks anchored to absolute grid lines (`0` = oldest retained line).
    pub fn blocks(&self) -> Vec<CommandBlock> {
        self.session
            .as_ref()
            .map(navo_term::Session::blocks)
            .unwrap_or_default()
    }

    /// Whether trusted OSC 133 shell integration has emitted at least one prompt mark.
    pub fn has_prompt_marks(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|session| !matches!(session.prompt(), PromptState::Unknown))
    }

    /// Monotonic grid content revision (bumped on output, resize, or clear).
    pub fn grid_revision(&self) -> u64 {
        self.grid.revision()
    }

    /// Scrollback history lines currently held above the visible screen.
    pub fn history_len(&self) -> usize {
        self.grid.history_len()
    }

    /// Total retained lines (`history_len + screen_lines`).
    pub fn total_lines(&self) -> usize {
        self.grid.total_lines()
    }

    /// Visible screen line count.
    pub fn screen_lines(&self) -> usize {
        self.grid.screen_lines()
    }

    /// Current absolute cursor line (`history_len + cursor_row`).
    pub fn cursor_line(&self) -> usize {
        self.grid.cursor_line()
    }

    /// Current viewport offset above the bottom, in lines (`0` = pinned to live bottom).
    pub fn display_offset(&self) -> usize {
        self.viewport.offset
    }

    /// Scrolls the viewport to `offset` lines above the bottom (clamped to retained history).
    pub fn scroll_to_offset(&mut self, offset: usize, cx: &mut Context<Self>) {
        let clamped = offset.min(self.grid.history_len());
        if self.viewport.offset == clamped {
            return;
        }
        self.viewport.offset = clamped;
        self.refresh_snapshot();
        cx.notify();
    }

    /// Adjusts viewport scroll offset by `delta_lines` (positive scrolls up into history).
    pub fn scroll_by(&mut self, delta_lines: isize, cx: &mut Context<Self>) {
        let next = if delta_lines >= 0 {
            self.viewport
                .offset
                .saturating_add(delta_lines.unsigned_abs())
        } else {
            self.viewport
                .offset
                .saturating_sub(delta_lines.unsigned_abs())
        };
        self.scroll_to_offset(next, cx);
    }

    /// Scrolls the viewport so absolute grid line `abs_line` is visible (with up to 1 context row
    /// above when jumping up into scrollback).
    pub fn scroll_line_into_view(&mut self, abs_line: usize, cx: &mut Context<Self>) {
        let history = self.grid.history_len();
        let screen = self.grid.screen_lines().max(1);
        let top_abs = history.saturating_sub(self.viewport.offset);
        let bottom_abs = top_abs.saturating_add(screen);
        if abs_line >= top_abs && abs_line < bottom_abs {
            return;
        }
        let target_top = if abs_line < top_abs {
            abs_line.saturating_sub(1)
        } else {
            abs_line.saturating_add(2).saturating_sub(screen)
        };
        let target_offset = history.saturating_sub(target_top);
        self.scroll_to_offset(target_offset, cx);
    }

    /// Visits every retained line (`0..total_lines`) in ascending order without per-line allocation.
    pub fn for_each_line(&self, visit: impl FnMut(usize, &str, &[usize])) {
        self.grid.for_each_line(visit);
    }

    /// Extracts ONLY the output rows (excluding the prompt and command line) of `block_id`.
    pub fn command_output_text(&self, block_id: u64) -> Option<String> {
        let block = self.blocks().into_iter().find(|b| b.id == block_id)?;
        if !block.is_command() {
            return None;
        }
        let range = block.output_range(self.grid.cursor_line());
        Some(self.grid.lines_text(range))
    }

    /// Returns the command text of `block_id` (falling back to `133;B` prompt-line slice if needed).
    pub fn command_text(&self, block_id: u64) -> Option<String> {
        let block = self.blocks().into_iter().find(|b| b.id == block_id)?;
        if !block.is_command() {
            return None;
        }
        if !block.command.is_empty() {
            return Some(block.command);
        }
        block
            .command_start_col
            .and_then(|col| self.grid.line_text_from_col(block.prompt_line, col))
    }
}
