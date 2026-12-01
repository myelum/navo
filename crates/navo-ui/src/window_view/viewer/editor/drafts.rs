//! Crash-safe editor drafts in the F3 editor (E7b): debounced background autosave via
//! `FileHooks`, deletion on clean save or explicit discard, and a calm restore banner on reopen.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use gpui_kit::base::TestSupportExt;
use gpui_kit::base::input::Rope;
use gpui_kit::{Focusable, Role, Stateful, Task};
use navo_core::Location;
use navo_store::{
    DRAFT_DEBOUNCE_DELAY, DraftFileStamp, DraftRecord, DraftSaveOutcome, MAX_DRAFT_BYTES,
};

use super::EditorView;
use crate::prelude::*;
use crate::primitives::{Button, ButtonVariant};
use crate::tokens::Theme;
use crate::window_view::viewer::keys::{DiscardDraft, RestoreDraft};
use crate::window_view::viewer::{FileHooks, FileStamp};

/// A crash draft loaded for the open file, waiting for the user to restore or discard it.
pub(super) struct PendingDraft {
    text: String,
    disk_changed: bool,
}

/// Per-editor draft persistence state: pending restore banner and background tasks.
#[derive(Default)]
pub(super) struct EditorDrafts {
    pending: Option<PendingDraft>,
    loading: Option<Task<()>>,
    autosave: Option<Task<()>>,
    has_saved_draft: bool,
    generation: Arc<AtomicU64>,
}

struct AutosaveJob {
    hooks: FileHooks,
    location: Location,
    rope: Rope,
    stamp: Option<FileStamp>,
    generation: Arc<AtomicU64>,
    expected_generation: u64,
}

fn stamp_differs(draft: Option<DraftFileStamp>, current: Option<FileStamp>) -> bool {
    let (Some(draft), Some(current)) = (draft, current) else {
        return false;
    };
    let draft_ms = draft
        .modified_unix_secs
        .saturating_mul(1_000)
        .saturating_add(i64::from(draft.modified_subsec_nanos / 1_000_000));
    draft.size != current.len || draft_ms != current.modified_ms
}

impl EditorView {
    /// Checks in the background for an existing crash draft when the editor opens a file.
    pub(super) fn load_draft_on_open(&mut self, cx: &mut Context<Self>) {
        if self.host.is_preview || !self.can_edit {
            return;
        }
        let hooks = self.host.hooks.clone();
        let location = self.host.location.clone();
        let (sender, receiver) = futures::channel::oneshot::channel();
        cx.background_spawn(async move {
            let _ = sender.send((hooks.load_draft)(&location));
        })
        .detach();
        self.drafts.loading = Some(cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(record))) = receiver.await else {
                return;
            };
            let _ = this.update(cx, |view, cx| view.draft_loaded(record, cx));
        }));
    }

    fn draft_loaded(&mut self, record: DraftRecord, cx: &mut Context<Self>) {
        self.drafts.loading = None;
        if self.revision != 0 || self.edited {
            return;
        }
        let Ok(text) = String::from_utf8(record.content) else {
            return;
        };
        if text == self.editor.read(cx).value().as_str() {
            self.delete_draft(cx);
            return;
        }
        let disk_changed = stamp_differs(record.file_stamp, self.stamp);
        self.drafts.has_saved_draft = true;
        self.drafts.pending = Some(PendingDraft { text, disk_changed });
        cx.notify();
    }

    /// Schedules a debounced background draft save after an edit.
    pub(super) fn draft_edited(&mut self, cx: &mut Context<Self>) {
        if self.host.is_preview {
            return;
        }
        self.drafts.pending = None;
        let revision = self.revision;
        let expected_generation = self.drafts.generation.load(Ordering::SeqCst);
        self.drafts.autosave = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DRAFT_DEBOUNCE_DELAY).await;
            let Ok(Some(job)) = this.update(cx, |view, cx| {
                view.autosave_job(revision, expected_generation, cx)
            }) else {
                return;
            };
            let outcome = cx.background_spawn(async move { run_autosave(job) }).await;
            let saved = matches!(outcome, Some(Ok(DraftSaveOutcome::Saved { .. })));
            let _ = this.update(cx, |view, _cx| {
                view.record_autosave(expected_generation, saved);
            });
        }));
    }

    fn record_autosave(&mut self, expected_generation: u64, saved: bool) {
        if self.drafts.generation.load(Ordering::SeqCst) == expected_generation {
            self.drafts.has_saved_draft |= saved;
        }
    }

    fn autosave_job(
        &self,
        revision: u64,
        expected_generation: u64,
        cx: &App,
    ) -> Option<AutosaveJob> {
        if !self.dirty
            || !self.edited
            || self.revision != revision
            || self.drafts.generation.load(Ordering::SeqCst) != expected_generation
        {
            return None;
        }
        Some(AutosaveJob {
            hooks: self.host.hooks.clone(),
            location: self.host.location.clone(),
            rope: self.editor.read(cx).text().clone(),
            stamp: self.stamp,
            generation: Arc::clone(&self.drafts.generation),
            expected_generation,
        })
    }

    /// Cancels any pending autosave and deletes the file's draft in the background.
    pub(super) fn delete_draft(&mut self, cx: &mut Context<Self>) {
        self.drafts.generation.fetch_add(1, Ordering::SeqCst);
        self.drafts.autosave = None;
        self.drafts.pending = None;
        self.drafts.has_saved_draft = false;
        if self.host.is_preview {
            return;
        }
        let hooks = self.host.hooks.clone();
        let location = self.host.location.clone();
        cx.background_spawn(async move {
            (hooks.delete_draft)(&location);
        })
        .detach();
    }

    /// Restores the pending crash draft into the editor and switches to edit mode.
    pub(super) fn restore_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pending) = self.drafts.pending.take() else {
            return;
        };
        if !self.start_editing(cx) {
            return;
        }
        let restored = pending.text;
        self.editor.update(cx, |state, cx| {
            let len = state.text().len();
            state.set_selected_range(0..len, cx);
            state.replace(restored, window, cx);
            state.set_selected_range(0..0, cx);
        });
        let focus = self.editor.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Dismisses the pending crash draft banner and deletes the stored draft.
    pub(super) fn discard_pending_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.drafts.pending.is_none() {
            return;
        }
        self.delete_draft(cx);
        let focus = self.editor.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Wires the keyboard shortcuts for restoring or discarding a pending draft.
    pub(super) fn draft_keys(root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        root.on_action(cx.listener(|view, _: &RestoreDraft, window, cx| {
            view.restore_draft(window, cx);
        }))
        .on_action(cx.listener(|view, _: &DiscardDraft, window, cx| {
            view.discard_pending_draft(window, cx);
        }))
    }

    /// Calm banner shown below the header when a crash draft is available for this file.
    pub(super) fn draft_banner(&self, t: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pending = self.drafts.pending.as_ref()?;
        let copy = if pending.disk_changed {
            navo_l10n::tr("viewer-draft-found-changed")
        } else {
            navo_l10n::tr("viewer-draft-found")
        };
        let restore = Button::new(
            "editor-draft-restore",
            navo_l10n::tr("viewer-draft-restore"),
        )
        .variant(ButtonVariant::Primary)
        .tooltip(navo_l10n::tr("viewer-draft-restore-tooltip"))
        .on_click(cx.listener(|view, _, window, cx| view.restore_draft(window, cx)));
        let discard = Button::new(
            "editor-draft-discard",
            navo_l10n::tr("viewer-draft-discard"),
        )
        .variant(ButtonVariant::Ghost)
        .tooltip(navo_l10n::tr("viewer-draft-discard-tooltip"))
        .on_click(cx.listener(|view, _, window, cx| view.discard_pending_draft(window, cx)));
        Some(
            div()
                .id("editor-draft-banner")
                .role(Role::Status)
                .aria_label(copy.clone())
                .test_support()
                .flex()
                .flex_none()
                .items_center()
                .gap(t.spacing.md)
                .px(t.spacing.xl)
                .py(t.spacing.xs)
                .border_b_1()
                .border_color(t.colors.line)
                .bg(t.colors.rail)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(t.typography.small)
                        .text_color(t.colors.text)
                        .child(copy),
                )
                .child(restore)
                .child(discard)
                .into_any_element(),
        )
    }
}

fn run_autosave(job: AutosaveJob) -> Option<Result<DraftSaveOutcome, String>> {
    if job.generation.load(Ordering::SeqCst) != job.expected_generation {
        return None;
    }
    if job.rope.len() > MAX_DRAFT_BYTES {
        (job.hooks.delete_draft)(&job.location);
        return Some(Ok(DraftSaveOutcome::SkippedTooLarge {
            size: job.rope.len(),
            limit: MAX_DRAFT_BYTES,
        }));
    }
    let text = job.rope.to_string();
    if job.generation.load(Ordering::SeqCst) != job.expected_generation {
        return None;
    }
    let outcome = (job.hooks.save_draft)(&job.location, text.as_bytes(), job.stamp);
    if job.generation.load(Ordering::SeqCst) != job.expected_generation {
        (job.hooks.delete_draft)(&job.location);
        return None;
    }
    Some(outcome)
}
