//! F5 Copy and F6 Move confirm dialog modal to the floating find-results window.

use std::rc::Rc;

use gpui_kit::WeakEntity;
use navo_core::{EntryKind, Location, OpKind};
use navo_l10n::t;

use super::super::NavoWindow;
use super::FindWindow;
use super::reveal::{file_location, row_file_id};
use crate::browser::{ResultRow, ResultsRequest, RowStamp};
use crate::find_results::book::FindTab;
use crate::prelude::*;
use crate::window_view::operate::{OnOpClose, op_scrim};

/// The copy or move this window asked for: its plan id and the search tab its rows came from.
#[derive(Clone, Copy, Debug)]
pub(super) struct OpTicket {
    pub(super) id: u64,
    pub(super) tab: u64,
}

/// Result of collecting selected or cursor files for a results-window file operation.
struct OpSelection {
    rows: Vec<ResultRow>,
    excluded_archives: usize,
    base: Location,
}

impl FindWindow {
    /// Plans a Copy (`F5`) or Move (`F6`) of marked files (or cursor file) into Navo's target
    /// pane. Ignored while an earlier one is still planning or waits for its answer.
    pub(super) fn start_op(&mut self, kind: OpKind, cx: &mut Context<Self>) {
        if self.op_in_progress(cx) {
            return;
        }
        let active = self.book().read(cx).active();
        let Some((tab, selection)) = active.map(|tab| (tab.id, collect_op_rows(tab))) else {
            return;
        };
        self.op_notice = (selection.excluded_archives > 0).then(|| {
            t!(
                "find-op-archive-excluded",
                count = selection.excluded_archives
            )
            .into()
        });
        if selection.rows.is_empty() {
            cx.notify();
            return;
        }
        let OpSelection { rows, base, .. } = selection;
        let queued = self
            .navo()
            .update(cx, |navo, cx| {
                let pane = navo.browser.target_pane()?;
                let pane = navo.browser.state().pane(pane)?;
                let target = pane.active().location().clone();
                let request = ResultsRequest {
                    kind,
                    rows,
                    base,
                    target,
                };
                let id = navo.browser.prepare_from_results(request)?;
                navo.find.set_op(Some(id));
                cx.notify();
                Some(id)
            })
            .ok()
            .flatten();
        if let Some(id) = queued {
            self.op = Some(OpTicket { id, tab });
        }
        cx.notify();
    }

    /// Renders the results-window op confirm dialog over a modal scrim when active.
    pub(super) fn op_dialog_overlay(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = self.op?.id;
        let navo = self.navo().clone();
        let find = cx.weak_entity();
        let on_close: OnOpClose = Rc::new(move |confirmed, window, cx| {
            finish_op_dialog(&navo, &find, (id, confirmed), window, cx);
        });
        let dialog = self
            .navo()
            .update(cx, |navo, cx| {
                let is_ours = navo.find.op() == Some(id);
                let pending = navo.browser.pending();
                let pending = pending.filter(|pending| is_ours && pending.id == id)?;
                Some(navo.op_dialog(pending, on_close, cx))
            })
            .ok()
            .flatten()?;
        Some(op_scrim(dialog, cx))
    }

    /// Cancels this window's copy or move, still planning or open, and refocuses the results.
    pub(super) fn cancel_op_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(ticket) = self.op else {
            return false;
        };
        let cancelled = self
            .navo()
            .update(cx, |navo, cx| {
                if navo.find.op() != Some(ticket.id) {
                    return false;
                }
                navo.dismiss_find_op();
                cx.notify();
                true
            })
            .unwrap_or(false);
        if cancelled {
            self.op = None;
            self.focus(window, cx);
            cx.notify();
        }
        cancelled
    }

    /// True while this window's copy or move is planning or waits for its answer.
    pub(super) fn op_in_progress(&self, cx: &App) -> bool {
        self.navo()
            .upgrade()
            .is_some_and(|navo| navo.read(cx).find.op().is_some())
    }

    /// Clears the marks of the search tab `tab`.
    fn clear_marks(&self, tab: u64, cx: &mut Context<Self>) {
        self.book().update(cx, |book, cx| {
            if let Some(tab) = book.tab_mut(tab) {
                tab.marks.clear();
                cx.notify();
            }
        });
    }
}

/// Answers the dialog that was drawn for plan `id`; a dialog that is no longer current does
/// nothing.
fn finish_op_dialog(
    navo: &WeakEntity<NavoWindow>,
    find: &WeakEntity<FindWindow>,
    (id, confirmed): (u64, bool),
    window: &mut Window,
    cx: &mut App,
) {
    let settled = navo
        .update(cx, |navo, cx| {
            let is_current =
                navo.find.op() == Some(id) && navo.browser.pending().is_some_and(|p| p.id == id);
            let ok = is_current && navo.settle_op(confirmed, cx);
            if ok {
                navo.find.set_op(None);
            }
            ok
        })
        .unwrap_or(true);
    if !settled {
        return;
    }
    let _ = find.update(cx, |view, cx| {
        if let Some(ticket) = view.op.take_if(|ticket| ticket.id == id)
            && confirmed
        {
            view.clear_marks(ticket.tab, cx);
        }
        view.focus(window, cx);
        cx.notify();
    });
}

fn collect_op_rows(tab: &FindTab) -> OpSelection {
    let candidates: Vec<u32> = if tab.marks.is_empty() {
        tab.cursor.and_then(row_file_id).into_iter().collect()
    } else {
        tab.marks.iter().copied().collect()
    };
    let mut rows = Vec::with_capacity(candidates.len());
    let mut excluded_archives = 0usize;
    let mut shared_root: Option<Option<u32>> = None;
    for file_id in candidates {
        let Some(file) = tab.store.file(file_id) else {
            continue;
        };
        if file.member.is_some() {
            excluded_archives += 1;
            continue;
        }
        let Some(location) = file_location(tab, file_id) else {
            continue;
        };
        if let Some(folder) = tab.store.folder(file.folder_id) {
            shared_root = match shared_root {
                None => Some(Some(folder.root)),
                Some(Some(existing)) if existing == folder.root => Some(Some(existing)),
                Some(_) => Some(None),
            };
        }
        rows.push(ResultRow {
            location,
            stamp: RowStamp {
                kind: EntryKind::File,
                size: file.size,
                modified_ms: file.modified_ms,
                identity: file.identity,
                created_ms: file.created_ms,
            },
        });
    }
    let base = if let Some(Some(root)) = shared_root {
        tab.root_location(root).clone()
    } else if tab.roots.len() == 1 {
        tab.roots[0].clone()
    } else {
        tab.base.clone()
    };
    OpSelection {
        rows,
        excluded_archives,
        base,
    }
}
