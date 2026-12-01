//! OSC 133 command block tracking anchored to absolute grid lines (`0` = oldest retained line).
//! Tracks idle prompts, running commands, exit status, duration, and output line spans in O(1)
//! per mark without rescanning the scrollback ring.

use std::collections::VecDeque;
use std::ops::Range;
use std::time::{Duration, Instant};

/// Bounded ring of tracked command blocks per session.
const MAX_BLOCKS: usize = 1_024;

/// Lifecycle state of one OSC 133 command block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandBlockState {
    /// Waiting at an idle prompt with no executed command yet.
    IdlePrompt,
    /// A command is currently executing.
    Running,
    /// The command completed with exit code `0` (or no non-zero status reported).
    Ok,
    /// The command completed with a non-zero exit code.
    Failed(i32),
}

/// One command block anchored to absolute grid lines (`history_size + row`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandBlock {
    /// Stable monotonic identifier within this session (`1, 2, 3, ...`).
    pub id: u64,
    /// First absolute grid line of the block (where the prompt appeared).
    pub prompt_line: usize,
    /// Optional column where `133;B` marked the start of the command input on `prompt_line`.
    pub command_start_col: Option<usize>,
    /// First absolute grid line of the command's output (excluding the prompt/command line).
    pub output_start_line: Option<usize>,
    /// Exclusive upper bound of the block's absolute grid lines.
    pub end_line: usize,
    /// Recorded command text (from `133;C` or typed preview), if available.
    pub command: String,
    /// Current lifecycle state (`IdlePrompt`, `Running`, `Ok`, or `Failed(code)`).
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

    /// Exclusive absolute line range containing ONLY this command's output rows (excluding the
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
            CommandBlockState::Ok | CommandBlockState::Failed(_) => {
                self.end_line.max(self.prompt_line.saturating_add(1))
            }
        };
        exclusive.saturating_sub(1).max(self.prompt_line)
    }
}

struct TrackedBlock {
    block: CommandBlock,
    started_at: Option<Instant>,
}

/// Incremental tracker maintaining a bounded ring of [`CommandBlock`]s as OSC 133 marks arrive.
pub(super) struct BlockTracker {
    blocks: VecDeque<TrackedBlock>,
    next_id: u64,
}

impl Default for BlockTracker {
    fn default() -> Self {
        Self {
            blocks: VecDeque::new(),
            next_id: 1,
        }
    }
}

impl BlockTracker {
    pub(super) fn on_prompt_start(&mut self, pos: Option<(usize, usize)>, at: Instant) {
        let Some((line, _)) = pos else {
            return;
        };
        if let Some(last) = self.blocks.back_mut() {
            match last.block.state {
                CommandBlockState::Running => {
                    let out_start = last
                        .block
                        .output_start_line
                        .unwrap_or_else(|| last.block.prompt_line.saturating_add(1));
                    last.block.output_start_line = Some(out_start);
                    last.block.end_line = line.max(out_start);
                    last.block.state = CommandBlockState::Ok;
                    last.block.duration = last.started_at.map(|s| at.saturating_duration_since(s));
                }
                CommandBlockState::IdlePrompt if last.block.prompt_line == line => {
                    return;
                }
                CommandBlockState::IdlePrompt
                | CommandBlockState::Ok
                | CommandBlockState::Failed(_) => {}
            }
        }
        let id = self.alloc_id();
        self.push_block(
            CommandBlock {
                id,
                prompt_line: line,
                command_start_col: None,
                output_start_line: None,
                end_line: line.saturating_add(1),
                command: String::new(),
                state: CommandBlockState::IdlePrompt,
                duration: None,
            },
            None,
        );
    }

    pub(super) fn on_command_start(&mut self, pos: Option<(usize, usize)>) {
        let Some((line, col)) = pos else {
            return;
        };
        if let Some(last) = self.blocks.back_mut()
            && last.block.state == CommandBlockState::IdlePrompt
            && last.block.prompt_line == line
        {
            last.block.command_start_col = Some(col);
        }
    }

    pub(super) fn on_user_enter(&mut self, command: &str, at: Instant) {
        if let Some(last) = self.blocks.back_mut()
            && last.block.state == CommandBlockState::IdlePrompt
        {
            let out_start = last.block.prompt_line.saturating_add(1);
            last.block.command = command.to_owned();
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
        pos: Option<(usize, usize)>,
        at: Instant,
    ) {
        let line = pos.map(|(line, _)| line);
        if let Some(last) = self.blocks.back_mut()
            && matches!(
                last.block.state,
                CommandBlockState::IdlePrompt | CommandBlockState::Running
            )
        {
            let out_start = match line {
                Some(l) if l > last.block.prompt_line => l,
                _ => last.block.prompt_line.saturating_add(1),
            };
            last.block.output_start_line = Some(out_start);
            last.block.end_line = last.block.end_line.max(out_start);
            if let Some(cmd) = command.filter(|c| !c.is_empty()) {
                last.block.command = cmd.to_owned();
            } else if last.block.command.is_empty() && !fallback.is_empty() {
                last.block.command = fallback.to_owned();
            }
            last.block.state = CommandBlockState::Running;
            last.started_at.get_or_insert(at);
            return;
        }
        if let Some(l) = line {
            let cmd = command
                .filter(|c| !c.is_empty())
                .unwrap_or(fallback)
                .to_owned();
            let id = self.alloc_id();
            self.push_block(
                CommandBlock {
                    id,
                    prompt_line: l,
                    command_start_col: None,
                    output_start_line: Some(l),
                    end_line: l,
                    command: cmd,
                    state: CommandBlockState::Running,
                    duration: None,
                },
                Some(at),
            );
        }
    }

    pub(super) fn on_command_finished(
        &mut self,
        exit_code: Option<i32>,
        pos: Option<(usize, usize)>,
        at: Instant,
    ) {
        let Some(last) = self.blocks.back_mut() else {
            return;
        };
        if !matches!(
            last.block.state,
            CommandBlockState::IdlePrompt | CommandBlockState::Running
        ) {
            return;
        }
        let out_start = last
            .block
            .output_start_line
            .unwrap_or_else(|| last.block.prompt_line.saturating_add(1));
        last.block.output_start_line = Some(out_start);
        let end = match pos {
            Some((line, col)) => {
                if col > 0 {
                    line.saturating_add(1)
                } else {
                    line
                }
            }
            None => out_start,
        };
        last.block.end_line = end.max(out_start);
        last.block.state = match exit_code {
            Some(code) if code != 0 => CommandBlockState::Failed(code),
            _ => CommandBlockState::Ok,
        };
        last.block.duration = last.started_at.map(|s| at.saturating_duration_since(s));
    }

    pub(super) fn clear(&mut self) {
        self.blocks.clear();
    }

    pub(super) fn snapshot(&self) -> Vec<CommandBlock> {
        self.blocks
            .iter()
            .map(|entry| entry.block.clone())
            .collect()
    }

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        id
    }

    fn push_block(&mut self, block: CommandBlock, started_at: Option<Instant>) {
        if self.blocks.len() >= MAX_BLOCKS {
            self.blocks.pop_front();
        }
        self.blocks.push_back(TrackedBlock { block, started_at });
    }
}
