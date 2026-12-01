//! OSC 133 command block tracking anchored to stable grid lines (evicted count plus position).
//! Tracks idle prompts, running commands, exit status, duration, and output line spans without
//! rescanning the scrollback. Blocks of an older numbering epoch or behind the retained origin
//! are dropped.

use std::collections::VecDeque;
use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::Anchor;

/// Bounded ring of tracked command blocks per session.
const MAX_BLOCKS: usize = 1_024;

/// Lifecycle state of one OSC 133 command block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandBlockState {
    /// Waiting at an idle prompt with no executed command yet.
    IdlePrompt,
    /// A command is currently executing.
    Running,
    /// The shell reported exit code `0`.
    Ok,
    /// The command completed with a non-zero exit code.
    Failed(i32),
    /// The command ended but the shell reported no exit code.
    Unknown,
}

/// One command block anchored to stable grid lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandBlock {
    /// Stable monotonic identifier within this session (`1, 2, 3, ...`).
    pub id: u64,
    /// First stable grid line of the block (where the prompt appeared).
    pub prompt_line: usize,
    /// Optional column where `133;B` marked the start of the command input on `prompt_line`.
    pub command_start_col: Option<usize>,
    /// First stable grid line of the command's output (excluding the prompt/command line).
    pub output_start_line: Option<usize>,
    /// Exclusive upper bound of the block's stable grid lines.
    pub end_line: usize,
    /// The whole command (from `133;C` or what was typed); empty when not fully known.
    pub command: Arc<str>,
    /// Current lifecycle state.
    pub state: CommandBlockState,
    /// Elapsed wall-clock duration once the command finishes.
    pub duration: Option<Duration>,
}

impl CommandBlock {
    /// Returns whether this block represents an executed or running command (not an idle prompt).
    #[must_use]
    pub fn is_command(&self) -> bool {
        !matches!(self.state, CommandBlockState::IdlePrompt)
    }

    /// Exclusive stable line range containing ONLY this command's output rows (excluding the
    /// prompt and command line). Returns an empty range for idle prompts or zero-output commands.
    #[must_use]
    pub fn output_range(&self, cursor_line: usize) -> Range<usize> {
        if !self.is_command() {
            return 0..0;
        }
        let start = self
            .output_start_line
            .unwrap_or_else(|| self.prompt_line.saturating_add(1));
        let end = match self.state {
            CommandBlockState::Running => self.end_line.max(cursor_line.saturating_add(1)),
            _ => self.end_line,
        };
        start..end.max(start)
    }

    /// Inclusive visual end line of the entire block (prompt + output) given `cursor_line`.
    #[must_use]
    pub fn visual_end_line(&self, cursor_line: usize) -> usize {
        let exclusive = match self.state {
            CommandBlockState::IdlePrompt => self.prompt_line.saturating_add(1),
            CommandBlockState::Running => self
                .end_line
                .max(cursor_line.saturating_add(1))
                .max(self.prompt_line.saturating_add(1)),
            CommandBlockState::Ok | CommandBlockState::Failed(_) | CommandBlockState::Unknown => {
                self.end_line.max(self.prompt_line.saturating_add(1))
            }
        };
        exclusive.saturating_sub(1).max(self.prompt_line)
    }
}

/// The tracked blocks of one numbering epoch, shared without copying.
#[derive(Clone, Debug, Default)]
pub struct BlockSet {
    /// Lines mean nothing once the grid reports a different epoch.
    pub epoch: u64,
    /// Ascending by prompt line.
    pub blocks: Arc<[CommandBlock]>,
}

struct TrackedBlock {
    block: CommandBlock,
    started_at: Option<Instant>,
}

/// Incremental tracker maintaining a bounded ring of [`CommandBlock`]s as OSC 133 marks arrive.
pub(super) struct BlockTracker {
    blocks: VecDeque<TrackedBlock>,
    next_id: u64,
    epoch: u64,
    snapshot: Option<Arc<[CommandBlock]>>,
}

impl Default for BlockTracker {
    fn default() -> Self {
        Self {
            blocks: VecDeque::new(),
            next_id: 1,
            epoch: 0,
            snapshot: None,
        }
    }
}

impl BlockTracker {
    /// Follows the grid's numbering: a new epoch drops every block, evicted ones are pruned.
    /// Returns `None` for the alternate screen, whose lines are never tracked.
    fn observe(&mut self, anchor: Option<Anchor>) -> Option<Anchor> {
        let anchor = anchor.filter(|anchor| !anchor.alt_screen)?;
        if anchor.epoch != self.epoch {
            self.clear();
            self.epoch = anchor.epoch;
        }
        while self.blocks.front().is_some_and(|entry| {
            entry.block.state != CommandBlockState::Running && entry.block.end_line <= anchor.origin
        }) {
            self.blocks.pop_front();
            self.snapshot = None;
        }
        Some(anchor)
    }

    /// The newest block, marked as about to change.
    fn back_mut(&mut self) -> Option<&mut TrackedBlock> {
        self.snapshot = None;
        self.blocks.back_mut()
    }

    pub(super) fn on_prompt_start(&mut self, anchor: Option<Anchor>, at: Instant) {
        let Some(line) = self.observe(anchor).map(|anchor| anchor.line) else {
            return;
        };
        if let Some(last) = self.back_mut() {
            match last.block.state {
                // No `133;D` arrived, so the outcome is not known.
                CommandBlockState::Running => {
                    last.finish(line, CommandBlockState::Unknown, at);
                }
                CommandBlockState::IdlePrompt if last.block.prompt_line == line => return,
                _ => {}
            }
        }
        // A prompt drawn at or above older ones overwrote them.
        while self
            .blocks
            .back()
            .is_some_and(|entry| entry.block.prompt_line >= line)
        {
            self.blocks.pop_back();
        }
        self.push_block(line, line.saturating_add(1), CommandBlockState::IdlePrompt);
    }

    pub(super) fn on_command_start(&mut self, anchor: Option<Anchor>) {
        let Some(anchor) = self.observe(anchor) else {
            return;
        };
        if let Some(last) = self.back_mut()
            && last.block.state == CommandBlockState::IdlePrompt
            && last.block.prompt_line == anchor.line
        {
            last.block.command_start_col = Some(anchor.col);
        }
    }

    /// The user submitted a non-empty line; `command` is empty when it could not be followed.
    pub(super) fn on_user_enter(&mut self, command: &str, anchor: Option<Anchor>, at: Instant) {
        let anchor = self.observe(anchor);
        if let Some(last) = self.back_mut()
            && last.block.state == CommandBlockState::IdlePrompt
        {
            // Output starts below the whole (possibly wrapped) command line.
            let below_prompt = last.block.prompt_line.saturating_add(1);
            let out_start = anchor.map_or(below_prompt, |anchor| {
                anchor.logical_end.saturating_add(1).max(below_prompt)
            });
            last.block.command = Arc::from(command);
            last.block.output_start_line = Some(out_start);
            last.block.end_line = out_start;
            last.block.state = CommandBlockState::Running;
            last.started_at = Some(at);
        }
    }

    pub(super) fn on_command_executed(
        &mut self,
        command: Option<&str>,
        fallback: &str,
        anchor: Option<Anchor>,
        at: Instant,
    ) {
        let line = self.observe(anchor).map(|anchor| anchor.line);
        let command = command.filter(|command| !command.is_empty());
        if let Some(last) = self.back_mut()
            && matches!(
                last.block.state,
                CommandBlockState::IdlePrompt | CommandBlockState::Running
            )
        {
            let below_prompt = last.block.prompt_line.saturating_add(1);
            // `133;C` is the authoritative start of the output.
            let out_start = match line {
                Some(line) if line > last.block.prompt_line => line,
                _ => last.block.output_start_line.unwrap_or(below_prompt),
            };
            last.block.output_start_line = Some(out_start);
            last.block.end_line = out_start;
            if let Some(command) = command {
                last.block.command = Arc::from(command);
            } else if last.block.command.is_empty() {
                last.block.command = Arc::from(fallback);
            }
            last.block.state = CommandBlockState::Running;
            last.started_at.get_or_insert(at);
            return;
        }
        if let Some(line) = line {
            self.push_block(line, line, CommandBlockState::Running);
            if let Some(last) = self.back_mut() {
                last.block.output_start_line = Some(line);
                last.block.command = Arc::from(command.unwrap_or(fallback));
                last.started_at = Some(at);
            }
        }
    }

    pub(super) fn on_command_finished(
        &mut self,
        exit_code: Option<i32>,
        anchor: Option<Anchor>,
        at: Instant,
    ) {
        let anchor = self.observe(anchor);
        let Some(last) = self.back_mut() else {
            return;
        };
        // A status with nothing running (empty Enter, aborted prompt) belongs to no command.
        if last.block.state != CommandBlockState::Running {
            return;
        }
        let end = anchor.map_or(0, |anchor| {
            anchor.line.saturating_add(usize::from(anchor.col > 0))
        });
        let state = match exit_code {
            Some(0) => CommandBlockState::Ok,
            Some(code) => CommandBlockState::Failed(code),
            None => CommandBlockState::Unknown,
        };
        last.finish(end, state, at);
    }

    pub(super) fn clear(&mut self) {
        self.blocks.clear();
        self.snapshot = None;
    }

    pub(super) fn snapshot(&mut self) -> BlockSet {
        let blocks = self.snapshot.get_or_insert_with(|| {
            self.blocks
                .iter()
                .map(|entry| entry.block.clone())
                .collect()
        });
        BlockSet {
            epoch: self.epoch,
            blocks: Arc::clone(blocks),
        }
    }

    fn push_block(&mut self, prompt_line: usize, end_line: usize, state: CommandBlockState) {
        if self.blocks.len() >= MAX_BLOCKS {
            self.blocks.pop_front();
        }
        self.blocks.push_back(TrackedBlock {
            block: CommandBlock {
                id: self.next_id,
                prompt_line,
                command_start_col: None,
                output_start_line: None,
                end_line,
                command: Arc::from(""),
                state,
                duration: None,
            },
            started_at: None,
        });
        self.next_id = self.next_id.saturating_add(1);
        self.snapshot = None;
    }
}

impl TrackedBlock {
    /// Closes a running block at the exclusive line `end`.
    fn finish(&mut self, end: usize, state: CommandBlockState, at: Instant) {
        let out_start = self
            .block
            .output_start_line
            .unwrap_or_else(|| self.block.prompt_line.saturating_add(1));
        self.block.output_start_line = Some(out_start);
        self.block.end_line = end.max(out_start);
        self.block.state = state;
        self.block.duration = self
            .started_at
            .map(|started| at.saturating_duration_since(started));
    }
}
