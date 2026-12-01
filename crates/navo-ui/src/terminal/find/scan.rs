//! The scrollback search itself: runs off the UI thread over bounded batches of logical lines,
//! stops at the match cap and gives up as soon as it is cancelled.

use std::ops::ControlFlow;
use std::sync::atomic::{AtomicBool, Ordering};

use navo_term::grid::{CellSpan, Grid, LogicalLine};
use regex::Regex;

/// Upper bound on retained match spans so pathological regexes (`"."`) never exhaust memory.
pub(crate) const MAX_FIND_MATCHES: usize = 50_000;

/// What one scan found, in stable line numbers of `epoch`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FindResults {
    pub epoch: u64,
    /// Ascending and non-overlapping.
    pub matches: Vec<CellSpan>,
    /// Starting lines of the matches, without repeats.
    pub match_lines: Vec<usize>,
    /// More matches exist than are kept.
    pub truncated: bool,
}

/// Adds the matches of `line`, breaking at the first one past `cap`.
fn scan_line(
    regex: &Regex,
    line: &LogicalLine,
    cap: usize,
    results: &mut FindResults,
) -> ControlFlow<()> {
    for span in regex
        .find_iter(&line.text)
        .filter_map(|hit| line.span(hit.range()))
    {
        if results.matches.len() >= cap {
            results.truncated = true;
            return ControlFlow::Break(());
        }
        if results.match_lines.last() != Some(&span.start_line) {
            results.match_lines.push(span.start_line);
        }
        results.matches.push(span);
    }
    ControlFlow::Continue(())
}

/// Searches what `grid` retains now. `None` when cancelled, on the alternate screen, or when the
/// line numbering changed underneath.
pub(crate) fn scan(
    grid: &Grid,
    regex: &Regex,
    cap: usize,
    cancel: &AtomicBool,
) -> Option<FindResults> {
    let start = grid.metrics();
    if start.alt_screen {
        return None;
    }
    // Output arriving during the scan belongs to the next one.
    let end = start.origin + start.total_lines();
    let mut results = FindResults {
        epoch: start.epoch,
        ..FindResults::default()
    };
    let mut next = Some(start.origin);
    while let Some(from) = next.filter(|&from| from < end) {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let batch = grid.logical_lines(from);
        if batch.epoch != results.epoch {
            return None;
        }
        let flow = batch
            .lines
            .iter()
            .try_for_each(|line| scan_line(regex, line, cap, &mut results));
        if flow.is_break() {
            break;
        }
        next = batch.next;
    }
    (!grid.metrics().alt_screen).then_some(results)
}
