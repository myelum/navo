//! Diff gutter against the saved file on disk in the F3 editor (E7d): debounced background diff
//! via `sidewise-engine`'s line diff engine, painted through the widget's gutter decoration strip
//! using theme diff tokens and cached by `(marks generation, theme mode, high contrast)` so
//! repeated frames never recompute diffs or rebuild decorations.

use std::ops::Range;
use std::time::Duration;

use gpui_kit::Task;
use gpui_kit::base::input::{GutterDecoration, GutterDecorationCollection, Rope};
use sidewise_engine::text::side::LineSet;
use sidewise_engine::text::{Line, LineEnding, Options, diff_lines};

use super::EditorView;
use crate::prelude::*;
use crate::tokens::{self, Mode, Theme};

/// Quiet time after the last edit before re-diffing the buffer against the saved baseline.
pub(in crate::window_view::viewer) const DIFF_AFTER: Duration = Duration::from_millis(120);

/// Largest per-side byte size diffed for the editor gutter (matches `EDIT_LIMIT`).
const MAX_DIFF_SIDE_BYTES: usize = 16 * 1024 * 1024;

/// Kind of change marked in the F3 editor gutter against the saved file on disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::window_view::viewer) enum DiffMarkKind {
    /// One or more lines inserted relative to the saved baseline.
    Added,
    /// One or more existing lines modified relative to the saved baseline.
    Modified,
    /// One or more lines deleted at a line boundary relative to the saved baseline.
    Deleted,
}

/// One diff gutter mark in current-buffer UTF-8 byte coordinates.
///
/// `Added` and `Modified` carry a non-empty byte range spanning the changed lines.
/// `Deleted` carries an empty boundary range `at..at` where lines were removed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::window_view::viewer) struct DiffMark {
    pub kind: DiffMarkKind,
    pub range: Range<usize>,
    /// 0-based line index in the current buffer where the mark starts or the deletion sits.
    pub line: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct AppliedKey {
    marks_gen: u64,
    mode: Mode,
    is_contrast: bool,
}

/// Per-editor diff gutter state: saved baseline `Rope`, cached marks, widget collection, and
/// debounced background diff task.
pub(super) struct EditorDiff {
    baseline: Rope,
    baseline_rev: u64,
    text_rev: u64,
    marks: Vec<DiffMark>,
    marks_gen: u64,
    applied_key: Option<AppliedKey>,
    collection: Option<GutterDecorationCollection>,
    task: Option<Task<()>>,
    #[cfg(test)]
    computes: usize,
    #[cfg(test)]
    syncs: usize,
}

impl EditorDiff {
    /// Creates clean diff gutter state anchored to the initial saved `baseline` on disk.
    pub(super) fn new(baseline: Rope) -> Self {
        Self {
            baseline,
            baseline_rev: 0,
            text_rev: 0,
            marks: Vec::new(),
            marks_gen: 0,
            applied_key: None,
            collection: None,
            task: None,
            #[cfg(test)]
            computes: 0,
            #[cfg(test)]
            syncs: 0,
        }
    }

    /// Monotonic counter of buffer text edits, independent of pending save-as conversions.
    pub(super) fn text_rev(&self) -> u64 {
        self.text_rev
    }
}

/// Splits UTF-8 `text` into Sidewise `Line` records plus exact byte-offset starts (`lines.len() + 1`).
fn split_buffer_lines(text: &str) -> (Vec<Line>, Vec<u64>) {
    let mut lines = Vec::new();
    let mut starts = vec![0_u64];
    let mut offset = 0_u64;
    for segment in text.split_inclusive('\n') {
        let (body, ending) = match segment.strip_suffix('\n') {
            Some(rest) => match rest.strip_suffix('\r') {
                Some(body) => (body, LineEnding::CrLf),
                None => (rest, LineEnding::Lf),
            },
            None => (segment, LineEnding::None),
        };
        lines.push(Line {
            text: body.to_owned(),
            ending,
            bom: false,
        });
        offset = offset.saturating_add(u64::try_from(segment.len()).unwrap_or(u64::MAX));
        starts.push(offset);
    }
    (lines, starts)
}

/// Computes diff gutter marks for `current` against `saved` using Sidewise's line diff engine.
///
/// Returns an empty list when the buffers match, exceed `MAX_DIFF_SIDE_BYTES`, or hit the engine's
/// token cap fallback.
pub(in crate::window_view::viewer) fn compute_diff_marks(
    saved: &str,
    current: &str,
) -> Vec<DiffMark> {
    if saved == current || saved.len() > MAX_DIFF_SIDE_BYTES || current.len() > MAX_DIFF_SIDE_BYTES
    {
        return Vec::new();
    }
    let (left_lines, left_starts) = split_buffer_lines(saved);
    let (right_lines, right_starts) = split_buffer_lines(current);
    let left = LineSet {
        lines: &left_lines,
        starts: &left_starts,
        bom: false,
        bytes: None,
    };
    let right = LineSet {
        lines: &right_lines,
        starts: &right_starts,
        bom: false,
        bytes: None,
    };
    let alignment = diff_lines(left, right, &Options::default());
    if alignment.display_equal || alignment.fallback.is_some() {
        return Vec::new();
    }
    let len = current.len();
    let mut marks = Vec::with_capacity(alignment.hunks.len());
    for hunk in alignment.hunks {
        let start = usize::try_from(hunk.right_bytes.start)
            .unwrap_or(len)
            .min(len);
        let end = usize::try_from(hunk.right_bytes.end)
            .unwrap_or(len)
            .min(len);
        let line = hunk.right_lines.start;
        let mark = match (hunk.left_lines.is_empty(), hunk.right_lines.is_empty()) {
            (true, false) => DiffMark {
                kind: DiffMarkKind::Added,
                range: start..end,
                line,
            },
            (false, true) => DiffMark {
                kind: DiffMarkKind::Deleted,
                range: start..start,
                line,
            },
            (false, false) => DiffMark {
                kind: DiffMarkKind::Modified,
                range: start..end,
                line,
            },
            (true, true) => continue,
        };
        marks.push(mark);
    }
    marks
}

/// Computes diff gutter marks from two O(1)-cloned `Rope` snapshots off the UI thread.
fn compute_diff_marks_rope(saved: &Rope, current: &Rope) -> Vec<DiffMark> {
    if saved.len() > MAX_DIFF_SIDE_BYTES || current.len() > MAX_DIFF_SIDE_BYTES {
        return Vec::new();
    }
    let saved_text = saved.to_string();
    let current_text = current.to_string();
    compute_diff_marks(&saved_text, &current_text)
}

/// Theme token colour for one diff gutter indicator kind.
pub(in crate::window_view::viewer) fn gutter_color(kind: DiffMarkKind, t: &Theme) -> Hsla {
    match kind {
        DiffMarkKind::Added => t.diff.add.mark,
        DiffMarkKind::Modified => t.diff.change.mark,
        DiffMarkKind::Deleted => t.diff.delete.mark,
    }
}

fn gutter_decoration(mark: &DiffMark, t: &Theme) -> GutterDecoration {
    let color = gutter_color(mark.kind, t);
    GutterDecoration::new(mark.range.clone())
        .with_color(color)
        .with_folded_color(color)
}

impl EditorView {
    /// Reserves the widget's gutter decoration strip once edit mode begins so text never shifts
    /// horizontally as marks appear or clear.
    pub(super) fn ensure_diff_gutter(&mut self, cx: &mut Context<Self>) {
        if self.diff.collection.is_some() {
            return;
        }
        let collection = self.editor.update(cx, |state, cx| {
            state.create_gutter_decorations_collection(Vec::new(), cx)
        });
        self.diff.collection = Some(collection);
        self.diff.applied_key = None;
    }

    /// Schedules a debounced background diff against the saved baseline; a newer edit cancels
    /// any pending run.
    pub(super) fn diff_edited(&mut self, cx: &mut Context<Self>) {
        self.diff.text_rev += 1;
        self.diff_later(DIFF_AFTER, cx);
    }

    /// Runs the saved-file diff off the UI thread after `delay`, guarded by text and baseline
    /// revisions so stale results are dropped cleanly.
    fn diff_later(&mut self, delay: Duration, cx: &mut Context<Self>) {
        self.diff.task = Some(cx.spawn(async move |this, cx| {
            if !delay.is_zero() {
                cx.background_executor().timer(delay).await;
            }
            let Ok((baseline, current, text_rev, baseline_rev)) = this.update(cx, |view, cx| {
                (
                    view.diff.baseline.clone(),
                    view.editor.read(cx).text().clone(),
                    view.diff.text_rev,
                    view.diff.baseline_rev,
                )
            }) else {
                return;
            };
            let marks = cx
                .background_spawn(async move { compute_diff_marks_rope(&baseline, &current) })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.apply_diff_result(text_rev, baseline_rev, marks, cx);
            });
        }));
    }

    fn apply_diff_result(
        &mut self,
        text_rev: u64,
        baseline_rev: u64,
        marks: Vec<DiffMark>,
        cx: &mut Context<Self>,
    ) {
        if text_rev != self.diff.text_rev || baseline_rev != self.diff.baseline_rev {
            return;
        }
        self.diff.task = None;
        #[cfg(test)]
        {
            self.diff.computes += 1;
        }
        if self.diff.marks != marks {
            self.diff.marks = marks;
            self.diff.marks_gen += 1;
            self.diff.applied_key = None;
        }
        let theme = tokens::current(cx).clone();
        self.sync_diff_gutter(&theme, cx);
        cx.notify();
    }

    /// Updates the saved baseline after a clean `Ctrl+S` write. Clears gutter marks immediately
    /// when no text edits happened during the save, or re-diffs newer edits against the new baseline.
    pub(super) fn diff_saved(
        &mut self,
        saved_baseline: Rope,
        saved_text_rev: u64,
        cx: &mut Context<Self>,
    ) {
        self.diff.baseline = saved_baseline;
        self.diff.baseline_rev += 1;
        self.diff.task = None;
        if self.diff.text_rev == saved_text_rev {
            if !self.diff.marks.is_empty() {
                self.diff.marks.clear();
                self.diff.marks_gen += 1;
                self.diff.applied_key = None;
            }
            let theme = tokens::current(cx).clone();
            self.sync_diff_gutter(&theme, cx);
        } else {
            self.diff_later(Duration::ZERO, cx);
        }
    }

    /// Pushes cached diff marks into the widget's gutter decoration collection only when either
    /// the computed marks or the active theme mode changed.
    pub(super) fn sync_diff_gutter(&mut self, t: &Theme, cx: &mut Context<Self>) {
        if !self.diff.marks.is_empty() && self.diff.collection.is_none() {
            self.ensure_diff_gutter(cx);
        }
        let Some(collection) = self.diff.collection.clone() else {
            return;
        };
        let key = AppliedKey {
            marks_gen: self.diff.marks_gen,
            mode: t.mode,
            is_contrast: t.is_contrast,
        };
        if self.diff.applied_key == Some(key) {
            return;
        }
        self.diff.applied_key = Some(key);
        let decorations: Vec<GutterDecoration> = self
            .diff
            .marks
            .iter()
            .map(|mark| gutter_decoration(mark, t))
            .collect();
        collection.set(decorations, cx);
        #[cfg(test)]
        {
            self.diff.syncs += 1;
        }
    }

    #[cfg(test)]
    pub(in crate::window_view::viewer) fn diff_marks(&self) -> &[DiffMark] {
        &self.diff.marks
    }

    #[cfg(test)]
    pub(in crate::window_view::viewer) fn diff_gutter_ranges(&self, cx: &App) -> Vec<Range<usize>> {
        self.diff
            .collection
            .as_ref()
            .map_or_else(Vec::new, |collection| collection.get_ranges(cx))
    }

    #[cfg(test)]
    pub(in crate::window_view::viewer) fn diff_computes(&self) -> usize {
        self.diff.computes
    }

    #[cfg(test)]
    pub(in crate::window_view::viewer) fn diff_syncs(&self) -> usize {
        self.diff.syncs
    }
}
