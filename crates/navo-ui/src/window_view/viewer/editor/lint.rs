//! Lint problems in the F3 editor (E5): JSON, TOML, YAML, XML and CSV text is linted off the UI
//! thread after a 200 ms pause, shown as widget diagnostics, reached with F8 and counted.

use std::time::Duration;

use gpui_kit::base::TestSupportExt;
use gpui_kit::base::input::{Diagnostic as Marked, DiagnosticSeverity, Position};
use gpui_kit::{Role, Stateful, Task};
use navo_core::Location;
use navo_l10n::t;
use navo_structured::lint::{Diagnostic, LintKind, Severity, lint};

use super::EditorView;
use crate::prelude::*;
use crate::tokens::Theme;
use crate::window_view::viewer::keys::{NextProblem, PreviousProblem};
use crate::window_view::viewer::kinds::extension;

/// Quiet time after the last edit before the text is linted again.
const LINT_AFTER: Duration = Duration::from_millis(200);

/// The lint state of one editor: the file's lint kind, cached marks from built-in lint and
/// opt-in LSP, their combined counts and the pending lint run.
#[derive(Default)]
pub(super) struct Lint {
    kind: Option<LintKind>,
    lint_marks: Vec<Marked>,
    lsp_marks: Vec<Marked>,
    errors: usize,
    warnings: usize,
    task: Option<Task<()>>,
}

impl Lint {
    /// The (errors, warnings) of the last lint run.
    pub(super) fn counts(&self) -> (usize, usize) {
        (self.errors, self.warnings)
    }

    /// The structured lint kind of the open file, if any.
    pub(super) fn kind(&self) -> Option<LintKind> {
        self.kind
    }

    /// The lint state for the file at `location`; no kind (and no linting) for other extensions.
    pub(super) fn for_location(location: &Location) -> Self {
        let name = location
            .as_str()
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or_default();
        let kind = match extension(name).as_deref() {
            Some("json") => Some(LintKind::Json),
            Some("toml") => Some(LintKind::Toml),
            Some("yaml" | "yml") => Some(LintKind::Yaml),
            Some("xml") => Some(LintKind::Xml),
            Some("csv") => Some(LintKind::Csv),
            _ => None,
        };
        Self {
            kind,
            ..Self::default()
        }
    }
}

#[cfg(test)]
thread_local! {
    /// Test probe: bytes of text this thread has walked while mapping offsets to positions.
    pub(in crate::window_view::viewer) static SCANNED: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

/// The 0-based line and character column of every byte offset in `offsets` over `text`, in the
/// input order, as the editor widget counts them (lines end at `\n`; each offset is clamped to the
/// text and moved back to a char boundary). One sorted walk: O(N + D log D) for D offsets.
pub(in crate::window_view::viewer) fn positions(text: &str, offsets: &[usize]) -> Vec<Position> {
    let mut order: Vec<usize> = (0..offsets.len()).collect();
    order.sort_unstable_by_key(|index| offsets[*index]);
    let mut found = vec![Position::default(); offsets.len()];
    let (mut walked, mut line, mut column) = (0, 0usize, 0usize);
    for index in order {
        let mut offset = offsets[index].min(text.len());
        while !text.is_char_boundary(offset) {
            offset -= 1;
        }
        for char in text[walked..offset].chars() {
            if char == '\n' {
                line += 1;
                column = 0;
            } else {
                column += 1;
            }
        }
        #[cfg(test)]
        SCANNED.with(|count| count.set(count.get() + offset - walked));
        walked = offset;
        found[index] = Position::new(
            u32::try_from(line).unwrap_or(u32::MAX),
            u32::try_from(column).unwrap_or(u32::MAX),
        );
    }
    found
}

/// Converts lint problems over `text` into widget diagnostics.
fn marked(text: &str, found: Vec<Diagnostic>) -> Vec<Marked> {
    let offsets: Vec<usize> = found
        .iter()
        .flat_map(|problem| [problem.range.start, problem.range.end])
        .collect();
    let points = positions(text, &offsets);
    found
        .into_iter()
        .zip(points.as_chunks::<2>().0)
        .map(|(problem, [start, end])| {
            let severity = match problem.severity {
                Severity::Error => DiagnosticSeverity::Error,
                Severity::Warning => DiagnosticSeverity::Warning,
            };
            Marked::new(*start..*end, problem.message).with_severity(severity)
        })
        .collect()
}

/// Counts `(errors, warnings)` across all active editor diagnostics.
fn count_marks(lint_marks: &[Marked], lsp_marks: &[Marked]) -> (usize, usize) {
    let mut errors = 0usize;
    let mut warnings = 0usize;
    for mark in lint_marks.iter().chain(lsp_marks.iter()) {
        match mark.severity {
            DiagnosticSeverity::Error => errors += 1,
            DiagnosticSeverity::Warning => warnings += 1,
            DiagnosticSeverity::Info | DiagnosticSeverity::Hint => {}
        }
    }
    (errors, warnings)
}

impl EditorView {
    /// Lints the text after `delay` on the background executor; a newer call cancels this run.
    /// Does nothing for files without a lint kind.
    pub(super) fn lint_later(&mut self, delay: Duration, cx: &mut Context<Self>) {
        let Some(kind) = self.lint.kind else {
            return;
        };
        self.lint.task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let Ok((text, revision)) = this.update(cx, |view, cx| {
                (view.editor.read(cx).text().clone(), view.revision)
            }) else {
                return;
            };
            let found = cx
                .background_spawn(async move {
                    let text = text.to_string();
                    let found = lint(kind, &text);
                    marked(&text, found)
                })
                .await;
            let _ = this.update(cx, |view, cx| view.show_lint(revision, found, cx));
        }));
    }

    /// Lints again after the quiet time; called on every text change.
    pub(super) fn lint_edited(&mut self, cx: &mut Context<Self>) {
        self.lint_later(LINT_AFTER, cx);
    }

    /// Replaces the opt-in LSP diagnostics and refreshes the widget's diagnostic set.
    pub(super) fn set_lsp_diagnostics(&mut self, marks: Vec<Marked>, cx: &mut Context<Self>) {
        self.lint.lsp_marks = marks;
        self.apply_diagnostics(cx);
    }

    /// Writes a lint result into the widget unless the text changed since `revision` (stale run).
    fn show_lint(&mut self, revision: u64, marks: Vec<Marked>, cx: &mut Context<Self>) {
        if revision != self.revision {
            return;
        }
        self.lint.lint_marks = marks;
        self.apply_diagnostics(cx);
    }

    /// Publishes the combined built-in lint and opt-in LSP diagnostics to the editor widget.
    fn apply_diagnostics(&mut self, cx: &mut Context<Self>) {
        (self.lint.errors, self.lint.warnings) =
            count_marks(&self.lint.lint_marks, &self.lint.lsp_marks);
        let combined: Vec<Marked> = self
            .lint
            .lint_marks
            .iter()
            .chain(self.lint.lsp_marks.iter())
            .cloned()
            .collect();
        self.editor.update(cx, |state, cx| {
            let text = state.text().clone();
            if let Some(set) = state.diagnostics_mut() {
                set.reset(&text);
                set.extend(combined);
            }
            cx.notify();
        });
        cx.notify();
    }

    /// Moves the cursor to the start of the next (or previous) diagnostic, wrapping at the ends.
    fn jump_to_problem(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.update(cx, |state, cx| {
            let cursor = state.cursor();
            let starts: Vec<(usize, Position)> = state
                .diagnostics()
                .map(|set| {
                    set.iter()
                        .map(|entry| (entry.range.start, entry.diagnostic.range.start))
                        .collect()
                })
                .unwrap_or_default();
            let target = if forward {
                starts
                    .iter()
                    .find(|(at, _)| *at > cursor)
                    .or(starts.first())
            } else {
                starts
                    .iter()
                    .rev()
                    .find(|(at, _)| *at < cursor)
                    .or(starts.last())
            };
            if let Some((_, start)) = target {
                state.set_cursor_position(*start, window, cx);
            }
        });
    }

    /// Adds the F8 / Shift+F8 problem jumps to the editor root.
    pub(super) fn lint_keys(root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        root.on_action(cx.listener(|view, _: &NextProblem, window, cx| {
            view.jump_to_problem(true, window, cx);
        }))
        .on_action(cx.listener(|view, _: &PreviousProblem, window, cx| {
            view.jump_to_problem(false, window, cx);
        }))
    }

    /// The "1 error · 2 warnings" row of the status line or preview header; `None` for (0, 0).
    pub(in crate::window_view::viewer) fn problem_count(
        t: &Theme,
        (errors, warnings): (usize, usize),
    ) -> Option<AnyElement> {
        let mut parts = Vec::new();
        if errors > 0 {
            parts.push((t!("viewer-lint-errors", count = errors), t.colors.mark));
        }
        if warnings > 0 {
            parts.push((t!("viewer-lint-warnings", count = warnings), t.colors.warn));
        }
        if parts.is_empty() {
            return None;
        }
        let label: Vec<&str> = parts.iter().map(|(text, _)| text.as_str()).collect();
        let mut row = div()
            .id("lint-count")
            .flex()
            .flex_none()
            .gap(t.spacing.xs)
            .role(Role::Status)
            .aria_label(label.join(" · "))
            .test_support()
            .text_size(t.typography.small);
        for (index, (text, colour)) in parts.into_iter().enumerate() {
            if index > 0 {
                row = row.child(div().text_color(t.colors.muted).child("·"));
            }
            row = row.child(div().text_color(colour).child(text));
        }
        Some(row.into_any_element())
    }
}
