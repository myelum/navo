//! Command-block queries and scrollback viewport navigation for [`TerminalSession`]. Blocks use
//! stable line numbers (see [`GridMetrics`]); viewport positions count from the oldest retained
//! line.

use std::ops::{Deref, Range};
use std::sync::Arc;

use gpui_kit::Context;
use navo_term::grid::{ExtractedText, Grid, GridMetrics};
use navo_term::{BlockSet, CommandBlock, PromptState};

use super::TerminalSession;

/// Most bytes "Copy output" puts on the clipboard.
const COPY_OUTPUT_CAP: usize = 4 * 1024 * 1024;

/// The blocks that still address the shown buffer, shared with the tracker without copying.
pub struct LiveBlocks {
    blocks: Arc<[CommandBlock]>,
    first: usize,
    pub metrics: GridMetrics,
}

impl Deref for LiveBlocks {
    type Target = [CommandBlock];

    fn deref(&self) -> &[CommandBlock] {
        self.blocks.get(self.first..).unwrap_or_default()
    }
}

impl LiveBlocks {
    /// None on the alternate screen or from an older numbering epoch; evicted blocks skipped.
    fn new(set: BlockSet, metrics: GridMetrics) -> Self {
        let cursor = metrics.origin + metrics.cursor_line;
        let first = if set.epoch != metrics.epoch || metrics.alt_screen {
            set.blocks.len()
        } else {
            set.blocks
                .partition_point(|block| block.visual_end_line(cursor) < metrics.origin)
        };
        Self {
            blocks: set.blocks,
            first,
            metrics,
        }
    }

    /// The block with `id`, if it is still retained.
    pub fn find(&self, id: u64) -> Option<&CommandBlock> {
        self.iter().find(|block| block.id == id)
    }
}

/// One "Copy output" read, run off the UI thread.
pub struct OutputRequest {
    grid: Arc<Grid>,
    epoch: u64,
    range: Range<usize>,
}

impl OutputRequest {
    /// `None` when the output was evicted or invalidated in the meantime.
    pub fn read(&self) -> Option<ExtractedText> {
        self.grid
            .text_in(self.epoch, self.range.clone(), COPY_OUTPUT_CAP)
    }
}

impl TerminalSession {
    /// The retained command blocks of the primary screen.
    pub fn live_blocks(&self) -> LiveBlocks {
        let set = self
            .session
            .as_ref()
            .map(navo_term::Session::blocks)
            .unwrap_or_default();
        LiveBlocks::new(set, self.grid.metrics())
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

    /// Size and line numbering of the grid.
    pub fn grid_metrics(&self) -> GridMetrics {
        self.grid.metrics()
    }

    /// Shared grid for background reads.
    pub(crate) fn grid_handle(&self) -> Arc<Grid> {
        Arc::clone(&self.grid)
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

    /// Scrolls so retained position `position` (`0` = oldest) is visible, with up to one context
    /// row above when jumping up into scrollback.
    pub fn scroll_line_into_view(&mut self, position: usize, cx: &mut Context<Self>) {
        let metrics = self.grid.metrics();
        let history = metrics.history;
        let screen = metrics.screen_lines.max(1);
        let top = history.saturating_sub(self.viewport.offset);
        if position >= top && position < top.saturating_add(screen) {
            return;
        }
        let target_top = if position < top {
            position.saturating_sub(1)
        } else {
            position.saturating_add(2).saturating_sub(screen)
        };
        self.scroll_to_offset(history.saturating_sub(target_top), cx);
    }

    /// Scrolls so the stable line `line` is visible.
    pub fn scroll_stable_line_into_view(&mut self, line: usize, cx: &mut Context<Self>) {
        let origin = self.grid.metrics().origin;
        self.scroll_line_into_view(line.saturating_sub(origin), cx);
    }

    /// What to read for ONLY the output rows (excluding prompt and command) of `block_id`.
    pub fn output_request(&self, block_id: u64) -> Option<OutputRequest> {
        let live = self.live_blocks();
        let block = live.find(block_id).filter(|block| block.is_command())?;
        let cursor = live.metrics.origin + live.metrics.cursor_line;
        Some(OutputRequest {
            grid: self.grid_handle(),
            epoch: live.metrics.epoch,
            range: block.output_range(cursor),
        })
    }

    /// The whole command of `block_id`, read from the prompt line if it was not recorded.
    pub fn command_text(&self, block_id: u64) -> Option<String> {
        let live = self.live_blocks();
        let block = live.find(block_id).filter(|block| block.is_command())?;
        if !block.command.is_empty() {
            return Some(block.command.to_string());
        }
        let col = block.command_start_col?;
        self.grid
            .logical_text_from(live.metrics.epoch, block.prompt_line, col)
    }
}
