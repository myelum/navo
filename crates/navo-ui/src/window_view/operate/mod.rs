use std::rc::Rc;
use std::time::Duration;

use gpui_kit::base::TestSupportExt;
use navo_core::{Location, OpKind, OperationPlan};
use navo_fs::CopyMode;
use navo_l10n::{t, tr};

use super::NavoWindow;
use crate::activity::ActivityId;
use crate::browser::{KeepOld, PendingOp, UndoOffer};
use crate::confirm_dialog::{Choice, ConfirmDialog, ConfirmProps, Destination, SHOWN_LINES};
use crate::format;
use crate::prelude::*;

mod conflicts;

pub(super) const JOB_LINGER: Duration = Duration::from_secs(2);

fn items(count: usize) -> String {
    format::count(u64::try_from(count).unwrap_or(u64::MAX), "item", "items")
}

fn target_text(target: Option<&Location>) -> &str {
    target.map_or("", |target| target.as_str())
}

fn oversized_retained_delete(pending: &PendingOp) -> bool {
    pending
        .retain_deletes
        .is_some_and(|policy| navo_core::retention::delete_exceeds_capacity(&pending.plan, policy))
}

fn question(pending: &PendingOp) -> (String, String) {
    let count = items(pending.sources.len());
    let target = target_text(pending.target.as_ref());
    if pending.keep_old == KeepOld::Skip {
        return (
            tr("job-retention-unknown-title"),
            tr("job-retention-unknown-label"),
        );
    }
    match pending.plan.kind {
        OpKind::Copy => (
            t!(
                "files-copy-confirm",
                items = count.as_str(),
                target = target
            ),
            tr("files-copy-label"),
        ),
        OpKind::Move => (
            t!(
                "files-move-confirm",
                items = count.as_str(),
                target = target
            ),
            tr("files-move-label"),
        ),
        OpKind::Recycle => (
            t!("files-recycle-confirm", items = count.as_str()),
            "Recycle".to_owned(),
        ),
        OpKind::Delete if oversized_retained_delete(pending) => {
            (tr("job-delete-too-large-title"), tr("cmd-files-delete"))
        }
        OpKind::Delete if pending.retain_deletes.is_some() => (
            t!("job-delete-retained-title", items = count.as_str()),
            tr("job-delete-retained-label"),
        ),
        OpKind::Delete => (
            format!("Delete {count} permanently?"),
            "Delete permanently".to_owned(),
        ),
        OpKind::Rename => (
            t!("files-rename-confirm", items = count.as_str()),
            "Rename".to_owned(),
        ),
        OpKind::Save => (
            t!("files-save-confirm", target = target),
            tr("files-save-label"),
        ),
        OpKind::Link => (
            t!(
                "files-link-confirm",
                items = count.as_str(),
                target = target
            ),
            tr("files-link-label"),
        ),
    }
}

/// The short heading and target of a plain copy or move question. Other questions keep their
/// full title.
fn destination_of(pending: &PendingOp) -> Option<Destination> {
    if pending.undo.is_some() || pending.keep_old == KeepOld::Skip {
        return None;
    }
    let (one, many) = match pending.plan.kind {
        OpKind::Copy => ("job-sheet-copy-one", "job-sheet-copy-many"),
        OpKind::Move => ("job-sheet-move-one", "job-sheet-move-many"),
        _ => return None,
    };
    let target = pending.target.as_ref()?;
    let heading = match pending.sources.as_slice() {
        [only] => {
            let name = only.name()?.to_text();
            t!(one, name = name.as_str())
        }
        sources => {
            let counted = items(sources.len());
            t!(many, items = counted.as_str())
        }
    };
    Some(Destination {
        heading: heading.into(),
        label: tr("job-sheet-to").into(),
        path: target.as_str().to_owned().into(),
    })
}

fn capacity_warning(pending: &PendingOp) -> String {
    if navo_core::retention::delete_exceeds_limit(&pending.plan) {
        return t!(
            "job-delete-too-large-help",
            limit = navo_core::retention::MAX_NODES.to_string()
        );
    }
    let limit = pending
        .retain_deletes
        .map_or(0, |policy| policy.max_volume_bytes());
    t!("job-delete-over-capacity-help", limit = format::size(limit))
}

pub(super) fn confirm_props(pending: &PendingOp) -> ConfirmProps {
    let (title, label) = question(pending);
    let protected = pending.is_protected();
    let props = ConfirmProps {
        title: title.into(),
        // Only the lines the dialog shows are built; a selection can hold thousands.
        lines: pending
            .sources
            .iter()
            .take(SHOWN_LINES)
            .map(|source| {
                navo_fs::archive::shown_path(source)
                    .unwrap_or_else(|| source.as_str().to_owned())
                    .into()
            })
            .collect(),
        more: u64::try_from(pending.sources.len().saturating_sub(SHOWN_LINES)).unwrap_or(u64::MAX),
        summary: with_skipped(
            conflicts::below(
                match pending.retain_deletes {
                    _ if pending.keep_old == KeepOld::Skip => format!(
                        "{} · {}",
                        summary(&pending.plan, protected),
                        tr("job-retention-unknown-help")
                    ),
                    _ if oversized_retained_delete(pending) => capacity_warning(pending),
                    Some(policy) if pending.plan.kind == OpKind::Delete => format!(
                        "{} · {}",
                        summary(&pending.plan, protected),
                        t!("job-delete-retained-help", days = policy.days())
                    ),
                    None if pending.cannot_retain.is_some()
                        && pending.plan.kind == OpKind::Delete =>
                    {
                        format!(
                            "{} · {}",
                            summary(&pending.plan, protected),
                            tr(no_keep_key(pending.cannot_retain))
                        )
                    }
                    _ => summary(&pending.plan, protected),
                },
                pending,
            ),
            pending,
        )
        .into(),
        confirm_label: label.into(),
        danger: pending.plan.kind == OpKind::Delete
            || protected
            || pending.keep_old == KeepOld::Skip,
        typed: protected.then(|| "DELETE".into()),
        mode: None,
        choice: pending.structure.as_ref().map(|structure| Choice {
            label: tr("files-keep-structure").into(),
            on: structure.keep,
        }),
    };
    match &pending.undo {
        Some(offer) => super::undo::ask_props(props, offer),
        None => props,
    }
}

/// Appends a localized skipped-unsafe-entries preview line when a streamed operation refused items.
fn with_skipped(mut summary: String, pending: &PendingOp) -> String {
    let Some(refused) = pending
        .stream
        .as_ref()
        .map(|stream| stream.refused.as_slice())
        .filter(|refused| !refused.is_empty())
    else {
        return summary;
    };
    let count = u64::try_from(refused.len()).unwrap_or(u64::MAX);
    let mut names: Vec<String> = refused
        .iter()
        .take(3)
        .map(|item| format!("{} ({})", item.name, item.reason))
        .collect();
    if refused.len() > 3 {
        names.push("…".to_owned());
    }
    let line = t!(
        "archive-extract-skipped-preview",
        count = count,
        names = names.join(", ")
    );
    summary.push('\n');
    summary.push_str(&line);
    summary
}

pub(super) fn mode_label(kind: OpKind, mode: CopyMode) -> Option<SharedString> {
    matches!(kind, OpKind::Copy | OpKind::Move).then(|| mode.label().into())
}

fn summary(plan: &OperationPlan, protected: bool) -> String {
    let totals = &plan.totals;
    let mut parts = Vec::new();
    if protected {
        parts.push("This is a protected location".to_owned());
    }
    parts.push(format!(
        "{}, {}",
        format::count(totals.files, "file", "files"),
        format::count(totals.folders, "folder", "folders")
    ));
    parts.push(format::size(totals.bytes));
    parts.join(" · ")
}

/// Callback invoked when a file-operation confirm dialog confirms (`true`) or cancels (`false`).
pub(crate) type OnOpClose = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// Wraps a confirm dialog in the full-window modal scrim.
pub(crate) fn op_scrim(dialog: ConfirmDialog, cx: &App) -> AnyElement {
    div()
        .id("scrim")
        .test_support()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(crate::tokens::current(cx).surfaces.scrim)
        .occlude()
        .child(dialog)
        .into_any_element()
}

impl NavoWindow {
    /// Returns the pending operation owned by Navo's main window, ignoring any op owned by Find.
    pub(super) fn own_pending_op(&self) -> Option<&PendingOp> {
        self.browser
            .pending()
            .filter(|pending| Some(pending.id) != self.find.op())
    }

    /// Builds the confirm dialog for `pending`, routing confirm and cancel through `on_close`.
    pub(crate) fn op_dialog(
        &self,
        pending: &PendingOp,
        on_close: OnOpClose,
        cx: &mut Context<Self>,
    ) -> ConfirmDialog {
        let mut props = confirm_props(pending);
        props.mode = mode_label(pending.plan.kind, self.browser.copy_mode());
        let on_confirm = Rc::clone(&on_close);
        let on_cancel = on_close;
        let toggle = cx.weak_entity();
        let dialog = ConfirmDialog::new(("confirm", pending.id), props)
            .on_confirm(move |window, cx| on_confirm(true, window, cx))
            .on_cancel(move |window, cx| on_cancel(false, window, cx))
            .on_toggle(move |_, cx| {
                let _ = toggle.update(cx, |view, cx| {
                    view.browser.toggle_structure();
                    cx.notify();
                });
            });
        let dialog = match destination_of(pending) {
            Some(destination) => dialog.destination(destination),
            None => dialog,
        };
        let dialog = self.conflict_row(dialog, pending, cx);
        self.verify_switch(dialog, pending.id, cx)
    }

    pub(super) fn dialog(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pending = self.own_pending_op()?;
        let navo = cx.weak_entity();
        let on_close: OnOpClose = Rc::new(move |confirmed, window, cx| {
            let _ = navo.update(cx, |view, cx| view.close_dialog(confirmed, window, cx));
        });
        let dialog = self.op_dialog(pending, on_close, cx);
        Some(op_scrim(dialog, cx))
    }

    /// Adds the "Verify after copy" switch to `dialog` when the pending plan `id` may verify; it
    /// shows the resolved choice and a flip goes to the browser.
    fn verify_switch(&self, dialog: ConfirmDialog, id: u64, cx: &Context<Self>) -> ConfirmDialog {
        if !self.browser.can_verify() {
            return dialog;
        }
        let view = cx.weak_entity();
        let on = self.browser.verifies(id).is_some();
        let label = tr("job-verify-switch").into();
        dialog.switch(Choice { label, on }, move |_, cx| {
            let _ = view.update(cx, |view, cx| {
                view.browser.toggle_verify();
                cx.notify();
            });
        })
    }

    /// Confirms or dismisses the pending file operation without changing pane focus.
    /// Returns `false` if confirmation was ignored because a replan is still running.
    pub(crate) fn settle_op(&mut self, confirmed: bool, cx: &mut Context<Self>) -> bool {
        if confirmed && self.browser.pending().is_some_and(PendingOp::is_planning) {
            return false;
        }
        if confirmed {
            let undone = self.browser.pending().and_then(|op| op.undo.as_ref());
            let undone = undone.map(UndoOffer::items);
            self.browser.confirm();
            if let Some(items) = undone {
                self.job_ui.activity.retire_batch(items);
            }
            self.jobs_woke(cx);
        } else {
            self.browser.dismiss();
        }
        cx.notify();
        true
    }

    fn close_dialog(&mut self, confirmed: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.settle_op(confirmed, cx) {
            self.focus_core_pane(window, cx);
        }
    }

    pub(super) fn linger_ended(&mut self, cx: &mut Context<Self>) {
        let ended = self.browser.take_ended();
        if ended.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(JOB_LINGER).await;
            let _ = this.update(cx, |view, cx| view.forget_jobs(&ended, cx));
        })
        .detach();
    }

    fn forget_jobs(&mut self, ids: &[u64], cx: &mut Context<Self>) {
        if self.browser.forget_jobs(ids) {
            self.jobs_changed();
            self.refresh_activity(cx);
        }
    }

    pub(super) fn dismiss_job(&mut self, id: u64, cx: &mut Context<Self>) {
        self.job_ui.activity.dismiss(ActivityId::Job(id));
        if self.browser.dismiss_job(id) {
            self.jobs_changed();
        }
        self.refresh_activity(cx);
    }

    pub(super) fn pause_job(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.browser.pause_job(id) {
            self.refresh_activity(cx);
        }
    }

    pub(super) fn resume_job(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.browser.resume_job(id) {
            self.refresh_activity(cx);
        }
    }

    pub(super) fn cancel_job(&mut self, id: u64, cx: &mut Context<Self>) {
        self.browser.cancel_job(id);
        self.refresh_activity(cx);
    }
}

#[cfg(test)]
mod conflict_tests;
#[cfg(test)]
mod overwrite_tests;
#[cfg(test)]
mod switch_tests;
#[cfg(test)]
mod tests;

/// The confirm-dialog line for a delete that keeps no copy, by reason.
fn no_keep_key(reason: Option<crate::browser::NoKeep>) -> &'static str {
    match reason {
        Some(crate::browser::NoKeep::LowSpace) => "delete-low-space",
        _ => "delete-cannot-retain",
    }
}
