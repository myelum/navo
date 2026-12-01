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

/// Result of collecting selected or cursor files for a results-window file operation.
struct OpSelection {
    rows: Vec<ResultRow>,
    excluded_archives: usize,
    base: Location,
}

impl FindWindow {
    /// Plans a Copy (`F5`) or Move (`F6`) of marked files (or cursor file) into Navo's target pane.
    pub(super) fn start_op(&mut self, kind: OpKind, cx: &mut Context<Self>) {
        if self.has_open_op_dialog(cx) {
            return;
        }
        let Some(selection) = self.book().read(cx).active().map(collect_op_rows) else {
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
                let Some(target) = navo.browser.target_pane().and_then(|pane| {
                    navo.browser
                        .state()
                        .pane(pane)
                        .map(|pane| pane.active().location().clone())
                }) else {
                    return false;
                };
                let request = ResultsRequest {
                    kind,
                    rows,
                    base,
                    target,
                };
                if let Some(id) = navo.browser.prepare_from_results(request) {
                    navo.find.set_op(Some(id));
                    cx.notify();
                    return true;
                }
                false
            })
            .unwrap_or(false);
        if queued {
            self.op_active = true;
        }
        cx.notify();
    }

    /// Renders the results-window op confirm dialog over a modal scrim when active.
    pub(super) fn op_dialog_overlay(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.op_active {
            return None;
        }
        let navo = self.navo().clone();
        let find = cx.weak_entity();
        let on_close: OnOpClose = Rc::new(move |confirmed, window, cx| {
            finish_op_dialog(&navo, &find, confirmed, window, cx);
        });
        let dialog = self
            .navo()
            .update(cx, |navo, cx| {
                let op_id = navo.find.op()?;
                let pending = navo.browser.pending().filter(|p| p.id == op_id)?;
                Some(navo.op_dialog(pending, on_close, cx))
            })
            .ok()
            .flatten()?;
        Some(op_scrim(dialog, cx))
    }

    /// Cancels an open results-window op dialog and refocuses the results list.
    pub(super) fn cancel_op_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.op_active {
            return false;
        }
        let cancelled = self
            .navo()
            .update(cx, |navo, cx| {
                let Some(op_id) = navo.find.op() else {
                    return false;
                };
                if !navo.browser.pending().is_some_and(|p| p.id == op_id) {
                    return false;
                }
                navo.settle_op(false, cx);
                navo.find.set_op(None);
                true
            })
            .unwrap_or(false);
        if cancelled {
            self.op_active = false;
            self.focus(window, cx);
            cx.notify();
        }
        cancelled
    }

    pub(super) fn has_open_op_dialog(&self, cx: &App) -> bool {
        self.op_active
            && self.navo().upgrade().is_some_and(|navo| {
                let navo = navo.read(cx);
                navo.find
                    .op()
                    .is_some_and(|op_id| navo.browser.pending().is_some_and(|p| p.id == op_id))
            })
    }
}

fn finish_op_dialog(
    navo: &WeakEntity<NavoWindow>,
    find: &WeakEntity<FindWindow>,
    confirmed: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let settled = navo
        .update(cx, |navo, cx| {
            let ok = navo.settle_op(confirmed, cx);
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
        view.op_active = false;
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
    for file_id in candidates {
        let Some(file) = tab.store.file(file_id) else {
            continue;
        };
        if file.in_archive {
            excluded_archives += 1;
            continue;
        }
        let Some(location) = file_location(tab, file_id) else {
            continue;
        };
        rows.push(ResultRow {
            location,
            stamp: RowStamp {
                kind: EntryKind::File,
                size: file.size,
                modified_ms: file.modified_ms,
                identity: None,
                created_ms: None,
            },
        });
    }
    let base = if tab.roots.len() == 1 {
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
