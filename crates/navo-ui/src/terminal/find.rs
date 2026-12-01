//! Scrollback find state: the compiled query, the latest results of the background scan, the
//! active match and its projection onto the viewport (NV13i).

mod bar;
mod scan;
#[cfg(test)]
mod tests;

use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui_kit::{Focusable, Subscription, Task, WindowId};
use navo_term::grid::{CellSpan, GridMetrics};
use regex::{Regex, RegexBuilder};

use super::grid::GridFindHighlight;
use crate::prelude::*;
use crate::primitives::TextFieldState;

pub(crate) use bar::{FindBarActions, FindBarModel, render_find_bar};
pub(crate) use scan::{FindResults, MAX_FIND_MATCHES, scan};

/// Compiled regex DFA size cap (2 MiB) to keep regex compilation strictly bounded.
const REGEX_SIZE_LIMIT: usize = 2 * 1024 * 1024;
/// Longest query that is compiled at all.
const MAX_QUERY_BYTES: usize = 1024;

/// Which grid content the latest started scan covers.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct ScanTarget {
    pub session_id: u64,
    pub revision: u64,
}

/// Ticket of one scan: its results count only while `generation` is still current.
pub(crate) struct ScanTicket {
    pub generation: u64,
    pub cancel: Arc<AtomicBool>,
}

/// Find controller owned by [`super::TerminalDrawer`].
#[derive(Default)]
pub(crate) struct FindState {
    open: bool,
    input: Option<Entity<TextFieldState>>,
    input_window: Option<WindowId>,
    _input_sub: Option<Subscription>,
    query: String,
    match_case: bool,
    use_regex: bool,
    regex: Option<Regex>,
    error: Option<SharedString>,
    /// `None` until a scan of the current query finishes.
    results: Option<FindResults>,
    active: Option<usize>,
    generation: u64,
    target: Option<ScanTarget>,
    cancel: Option<Arc<AtomicBool>>,
    scan_task: Option<Task<()>>,
    /// Pending delayed rescan after output.
    throttle_task: Option<Task<()>>,
}

impl FindState {
    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    pub(crate) fn input(&self) -> Option<&Entity<TextFieldState>> {
        self.input.as_ref()
    }

    pub(crate) fn input_window(&self) -> Option<WindowId> {
        self.input_window
    }

    pub(crate) fn query(&self) -> &str {
        &self.query
    }

    pub(crate) fn set_input(
        &mut self,
        window_id: WindowId,
        input: Entity<TextFieldState>,
        sub: Subscription,
    ) {
        self.input = Some(input);
        self.input_window = Some(window_id);
        self._input_sub = Some(sub);
    }

    /// Drops the window-bound text input and subscription while keeping open/query/results state.
    pub(crate) fn clear_input(&mut self) {
        self.input = None;
        self.input_window = None;
        self._input_sub = None;
    }

    pub(crate) fn is_input_focused(&self, window: &Window, cx: &App) -> bool {
        self.open
            && self
                .input
                .as_ref()
                .is_some_and(|input| input.read(cx).focus_handle(cx).is_focused(window))
    }

    pub(crate) fn open(&mut self) {
        self.open = true;
    }

    pub(crate) fn close(&mut self) {
        self.open = false;
        self.reset();
    }

    /// Cancels any scan and drops results; the query itself stays.
    pub(crate) fn reset(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.generation = self.generation.wrapping_add(1);
        self.scan_task = None;
        self.throttle_task = None;
        self.target = None;
        self.results = None;
        self.active = None;
    }

    pub(crate) fn set_query(&mut self, query: String) -> bool {
        if self.query == query {
            return false;
        }
        self.query = query;
        self.compile();
        true
    }

    pub(crate) fn toggle_case(&mut self) {
        self.match_case = !self.match_case;
        self.compile();
    }

    pub(crate) fn toggle_regex(&mut self) {
        self.use_regex = !self.use_regex;
        self.compile();
    }

    /// Compiles the query once per change.
    fn compile(&mut self) {
        self.regex = None;
        self.error = None;
        if self.query.is_empty() {
            return;
        }
        if self.query.len() > MAX_QUERY_BYTES {
            self.error = Some(navo_l10n::tr("terminal-find-query-too-long").into());
            return;
        }
        let pattern = if self.use_regex {
            self.query.clone()
        } else {
            regex::escape(&self.query)
        };
        match RegexBuilder::new(&pattern)
            .case_insensitive(!self.match_case)
            .size_limit(REGEX_SIZE_LIMIT)
            .build()
        {
            Ok(regex) => self.regex = Some(regex),
            Err(_) => self.error = Some(navo_l10n::tr("terminal-find-regex-error").into()),
        }
    }

    /// The compiled query, if it is non-empty and valid.
    pub(crate) fn regex(&self) -> Option<Regex> {
        self.regex.clone()
    }

    pub(crate) fn match_case(&self) -> bool {
        self.match_case
    }

    pub(crate) fn use_regex(&self) -> bool {
        self.use_regex
    }

    /// Whether a scan or a delayed rescan is already on its way.
    pub(crate) fn is_busy(&self) -> bool {
        self.scan_task.is_some() || self.throttle_task.is_some()
    }

    pub(crate) fn covers(&self, target: ScanTarget) -> bool {
        self.target == Some(target)
    }

    pub(crate) fn set_throttle(&mut self, task: Task<()>) {
        self.throttle_task = Some(task);
    }

    /// Starts a new scan generation for `target`, cancelling the previous one.
    pub(crate) fn begin_scan(&mut self, target: ScanTarget) -> ScanTicket {
        if let Some(cancel) = self.cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.generation = self.generation.wrapping_add(1);
        self.target = Some(target);
        self.throttle_task = None;
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Some(Arc::clone(&cancel));
        ScanTicket {
            generation: self.generation,
            cancel,
        }
    }

    pub(crate) fn set_scan_task(&mut self, task: Task<()>) {
        self.scan_task = Some(task);
    }

    /// Takes the results of scan `generation`; stale ones are discarded and return `false`.
    /// The active match stays on the same text where it still exists.
    pub(crate) fn apply(&mut self, generation: u64, results: Option<FindResults>) -> bool {
        if !self.open || generation != self.generation {
            return false;
        }
        self.scan_task = None;
        // A scan that gave up keeps its target: only a newer grid revision is worth a retry.
        let Some(results) = results else {
            return true;
        };
        let previous = self.active_match().filter(|_| {
            self.results
                .as_ref()
                .is_some_and(|old| old.epoch == results.epoch)
        });
        let at = previous.map_or(0, |old| {
            results
                .matches
                .partition_point(|m| (m.start_line, m.start_col) < (old.start_line, old.start_col))
        });
        self.active = results
            .matches
            .len()
            .checked_sub(1)
            .map(|last| at.min(last));
        self.results = Some(results);
        true
    }

    fn active_match(&self) -> Option<CellSpan> {
        self.results.as_ref()?.matches.get(self.active?).copied()
    }

    /// Stable line of the active match.
    pub(crate) fn active_line(&self) -> Option<usize> {
        self.active_match().map(|m| m.start_line)
    }

    /// Results that still address the shown buffer.
    fn shown(&self, metrics: &GridMetrics) -> Option<&FindResults> {
        self.results
            .as_ref()
            .filter(|results| self.open && !metrics.alt_screen && results.epoch == metrics.epoch)
    }

    /// Stable lines holding a match, for the overview ruler.
    pub(crate) fn match_lines(&self, metrics: &GridMetrics) -> &[usize] {
        self.shown(metrics)
            .map_or(&[], |results| results.match_lines.as_slice())
    }

    pub(crate) fn error(&self) -> Option<SharedString> {
        self.open.then(|| self.error.clone()).flatten()
    }

    /// The localized match counter (`"1 of 2"`, `"No matches"`), or `None` while there is
    /// nothing to count.
    pub(crate) fn count_text(&self, metrics: &GridMetrics) -> Option<SharedString> {
        if self.query.is_empty() || self.error.is_some() {
            return None;
        }
        let results = self.shown(metrics)?;
        if results.matches.is_empty() {
            return Some(navo_l10n::tr("terminal-find-no-matches").into());
        }
        let current = self.active.unwrap_or(0).saturating_add(1);
        if results.truncated {
            return Some(navo_l10n::t!("terminal-find-count-capped", current = current).into());
        }
        let total = results.matches.len();
        Some(navo_l10n::t!("terminal-find-count", current = current, total = total).into())
    }

    /// Steps to the next (`forward == true`) or previous match, wrapping around; returns its
    /// stable line.
    pub(crate) fn step(&mut self, forward: bool) -> Option<usize> {
        let len = self.results.as_ref().map_or(0, |r| r.matches.len());
        if len == 0 {
            self.active = None;
            return None;
        }
        self.active = Some(match self.active {
            None if forward => 0,
            None => len - 1,
            Some(i) if forward => (i + 1) % len,
            Some(i) => (i + len - 1) % len,
        });
        self.active_line()
    }

    /// Highlights for the visible rows only (`O(log M + visible)`); a match over several rows
    /// yields one per row.
    pub(crate) fn visible_highlights(
        &self,
        metrics: &GridMetrics,
        display_offset: usize,
        screen_lines: usize,
    ) -> Vec<GridFindHighlight> {
        let Some(results) = self.shown(metrics) else {
            return Vec::new();
        };
        let top = metrics.origin + metrics.history.saturating_sub(display_offset);
        let bottom = top.saturating_add(screen_lines);
        let first = results.matches.partition_point(|m| m.end_line < top);
        let mut out = Vec::new();
        for (index, m) in results.matches.iter().enumerate().skip(first) {
            if m.start_line >= bottom {
                break;
            }
            let current = self.active == Some(index);
            push_rows(m, top..bottom, (metrics.columns, current), &mut out);
        }
        out
    }
}

/// One highlight per visible row (`lines`, stable) that match `m` covers.
fn push_rows(
    m: &CellSpan,
    lines: Range<usize>,
    (columns, current): (usize, bool),
    out: &mut Vec<GridFindHighlight>,
) {
    let covered = m.start_line.max(lines.start)..lines.end.min(m.end_line.saturating_add(1));
    out.extend(covered.filter_map(|line| {
        Some(GridFindHighlight {
            row: u16::try_from(line - lines.start).ok()?,
            start_col: if line == m.start_line { m.start_col } else { 0 },
            end_col: if line == m.end_line {
                m.end_col
            } else {
                columns
            },
            current,
        })
    }));
}
