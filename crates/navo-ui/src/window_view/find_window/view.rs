//! Root view for the floating find-results window.

use std::collections::BTreeSet;

use gpui_kit::base::TestSupportExt;
use gpui_kit::{Div, FocusHandle, Stateful, Subscription, Task, WeakEntity};
use navo_core::OpKind;

use super::super::NavoWindow;
use super::keep::{KeepNotice, KeepPopover};
use super::keys;
use super::list::ListState;
use super::op_dialog::OpTicket;
use super::query_row::QueryEdit;
use super::reveal::{self, PaneSides};
use crate::browser::JobStatus;
use crate::find_results::book::FindBook;
use crate::prelude::*;
use crate::tokens;

/// Key context for the floating find-results window.
const FIND_RESULTS_CONTEXT: &str = "FindResults";

/// Root content view for the floating find-results window.
///
/// Both `NavoWindow` and `FindWindow` are opened via `gpui_kit::open_window`, which wraps the
/// view in `gpui_kit::base::Root`, so `navo_window` is stored as `AnyWindowHandle`.
pub(in crate::window_view) struct FindWindow {
    navo: WeakEntity<NavoWindow>,
    navo_window: AnyWindowHandle,
    book: Entity<FindBook>,
    focus: FocusHandle,
    pinned: bool,
    pub(super) edit: Option<QueryEdit>,
    pub(super) keep: Option<KeepPopover>,
    pub(super) keep_notice: Option<KeepNotice>,
    pub(super) keep_task: Option<Task<()>>,
    pub(super) keep_gen: u64,
    pub(super) show_skipped: BTreeSet<u64>,
    pub(super) pane_tab_notice: Option<SharedString>,
    pub(super) op_notice: Option<SharedString>,
    pub(super) pane_sides: PaneSides,
    pub(super) list: ListState,
    /// This window's copy or move while it plans or asks; background shortcuts are off then.
    pub(super) op: Option<OpTicket>,
    /// Set when the dialog vanished on its own, so the next frame takes focus back.
    refocus: bool,
    last_active_tab: Option<(u64, String)>,
    _book_watch: Subscription,
    _navo_watch: Option<Subscription>,
}

impl FindWindow {
    /// Builds the find-results window view and subscribes to changes in `book` and `navo`.
    pub(super) fn new(
        navo: WeakEntity<NavoWindow>,
        navo_window: AnyWindowHandle,
        book: Entity<FindBook>,
        pinned: bool,
        pane_sides: PaneSides,
        cx: &mut Context<Self>,
    ) -> Self {
        let last_active_tab = book.read(cx).active().map(|tab| (tab.id, tab.text.clone()));
        let _book_watch = cx.observe(&book, |view, book, cx| {
            let book_ref = book.read(cx);
            let active = book_ref.active().map(|tab| (tab.id, tab.text.as_str()));
            let tab_changed =
                view.last_active_tab.as_ref().map(|(id, _)| *id) != active.map(|(id, _)| id);
            let query_changed = view
                .last_active_tab
                .as_ref()
                .map(|(id, text)| (*id, text.as_str()))
                != active;
            if view
                .edit
                .as_ref()
                .is_some_and(|edit| Some(edit.tab_id()) != active.map(|(id, _)| id))
            {
                view.edit = None;
            }
            if tab_changed {
                view.keep = None;
                view.cancel_keep_task();
            }
            if query_changed {
                view.pane_tab_notice = None;
                view.op_notice = None;
                view.keep_notice = None;
                view.last_active_tab = active.map(|(id, text)| (id, text.to_owned()));
            }
            view.show_skipped
                .retain(|id| book_ref.tabs().iter().any(|tab| tab.id == *id));
            view.list.prune_tabs(book_ref);
            view.ensure_poll(cx);
            cx.notify();
        });
        let _navo_watch = navo.upgrade().map(|entity| {
            cx.observe(&entity, |view, navo, cx| {
                view.sync_from_navo(&navo, cx);
            })
        });
        let mut this = Self {
            navo,
            navo_window,
            book,
            focus: cx.focus_handle(),
            pinned,
            edit: None,
            keep: None,
            keep_notice: None,
            keep_task: None,
            keep_gen: 0,
            show_skipped: BTreeSet::new(),
            pane_tab_notice: None,
            op_notice: None,
            pane_sides,
            list: ListState::default(),
            op: None,
            refocus: false,
            last_active_tab,
            _book_watch,
            _navo_watch,
        };
        this.ensure_poll(cx);
        this
    }

    /// Updates the mirrored active/target pane labels and schedules a repaint.
    pub(super) fn set_pane_sides(&mut self, pane_sides: PaneSides, cx: &mut Context<Self>) {
        if self.pane_sides != pane_sides {
            self.pane_sides = pane_sides;
            cx.notify();
        }
    }

    fn sync_from_navo(&mut self, navo: &Entity<NavoWindow>, cx: &mut Context<Self>) {
        let navo = navo.read(cx);
        let sides = reveal::pane_sides(navo);
        let ended = self.op.filter(|op| navo.find.op() != Some(op.id));
        let refusal = ended.and_then(|op| plan_refusal(navo, op.id));
        let sides_changed = self.pane_sides != sides;
        if sides_changed {
            self.pane_sides = sides;
        }
        if ended.is_some() {
            self.op = None;
            self.refocus = true;
        }
        if refusal.is_some() {
            self.op_notice = refusal;
        }
        if sides_changed || ended.is_some() || self.op.is_some() {
            cx.notify();
        }
    }

    /// Moves keyboard focus inside the results window to its main focus handle.
    pub(super) fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
    }

    /// Returns the weak handle to the owning `NavoWindow`.
    pub(super) fn navo(&self) -> &WeakEntity<NavoWindow> {
        &self.navo
    }

    /// Returns the owning `NavoWindow`'s window handle.
    pub(super) fn navo_window(&self) -> AnyWindowHandle {
        self.navo_window
    }

    /// Returns the shared find-results book entity.
    pub(super) fn book(&self) -> &Entity<FindBook> {
        &self.book
    }

    /// Returns whether this window is currently pinned above other windows.
    pub(super) fn is_pinned(&self) -> bool {
        self.pinned
    }

    /// Updates the mirrored pin state and schedules a repaint.
    pub(super) fn set_pinned(&mut self, pinned: bool, cx: &mut Context<Self>) {
        self.pinned = pinned;
        cx.notify();
    }

    /// Activates the owning Navo window and focuses its active pane, ignoring a gone owner.
    fn return_to_navo(&self, cx: &mut Context<Self>) {
        let navo = self.navo.clone();
        let _ = cx.update_window(self.navo_window, |_, window, cx| {
            window.activate_window();
            let _ = navo.update(cx, |navo, cx| navo.focus_core_pane(window, cx));
        });
    }

    fn back_to_navo(&mut self, _: &keys::BackToNavo, _: &mut Window, cx: &mut Context<Self>) {
        self.return_to_navo(cx);
    }

    fn edit_query(&mut self, _: &keys::EditQuery, window: &mut Window, cx: &mut Context<Self>) {
        self.start_edit(window, cx);
    }

    fn run_again(&mut self, _: &keys::RunAgain, window: &mut Window, cx: &mut Context<Self>) {
        if !self.commit_edit(window, cx) {
            self.run_active(cx);
        }
    }

    fn on_toggle_case(&mut self, _: &keys::ToggleCase, _: &mut Window, cx: &mut Context<Self>) {
        self.toggle_case(cx);
    }

    fn on_toggle_regex(&mut self, _: &keys::ToggleRegex, _: &mut Window, cx: &mut Context<Self>) {
        self.toggle_regex(cx);
    }

    fn on_toggle_groups(&mut self, _: &keys::ToggleGroups, _: &mut Window, cx: &mut Context<Self>) {
        self.toggle_groups(cx);
    }

    fn on_toggle_lines(&mut self, _: &keys::ToggleLines, _: &mut Window, cx: &mut Context<Self>) {
        self.toggle_lines(cx);
    }

    fn on_keep(&mut self, _: &keys::Keep, window: &mut Window, cx: &mut Context<Self>) {
        self.trigger_keep(window, cx);
    }

    fn on_up(&mut self, _: &keys::Up, _: &mut Window, cx: &mut Context<Self>) {
        self.move_cursor(-1, cx);
    }

    fn on_down(&mut self, _: &keys::Down, _: &mut Window, cx: &mut Context<Self>) {
        self.move_cursor(1, cx);
    }

    fn on_page_up(&mut self, _: &keys::PageUp, _: &mut Window, cx: &mut Context<Self>) {
        self.move_cursor_page(false, cx);
    }

    fn on_page_down(&mut self, _: &keys::PageDown, _: &mut Window, cx: &mut Context<Self>) {
        self.move_cursor_page(true, cx);
    }

    fn on_first(&mut self, _: &keys::First, _: &mut Window, cx: &mut Context<Self>) {
        self.move_cursor_end(false, cx);
    }

    fn on_last(&mut self, _: &keys::Last, _: &mut Window, cx: &mut Context<Self>) {
        self.move_cursor_end(true, cx);
    }

    fn on_reveal(&mut self, _: &keys::Reveal, _: &mut Window, cx: &mut Context<Self>) {
        self.reveal_cursor(false, cx);
    }

    fn on_reveal_and_leave(
        &mut self,
        _: &keys::RevealAndLeave,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reveal_cursor(true, cx);
    }

    fn on_swap_target(&mut self, _: &keys::SwapTarget, _: &mut Window, cx: &mut Context<Self>) {
        self.swap_target(cx);
    }

    fn on_open_as_pane_tab(
        &mut self,
        _: &keys::OpenAsPaneTab,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_as_pane_tab(cx);
    }

    fn on_copy(&mut self, _: &keys::Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.leave_to_editor(cx) {
            self.start_op(OpKind::Copy, cx);
        }
    }

    fn on_move(&mut self, _: &keys::Move, _: &mut Window, cx: &mut Context<Self>) {
        if !self.leave_to_editor(cx) {
            self.start_op(OpKind::Move, cx);
        }
    }

    fn on_mark(&mut self, _: &keys::Mark, _: &mut Window, cx: &mut Context<Self>) {
        if !self.leave_to_editor(cx) {
            self.toggle_mark_and_advance(cx);
        }
    }

    fn on_view(&mut self, _: &keys::View, _: &mut Window, cx: &mut Context<Self>) {
        if !self.leave_to_editor(cx) {
            self.view_cursor(cx);
        }
    }

    fn on_next_tab(&mut self, _: &keys::NextTab, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_edit(window, cx);
        self.book().update(cx, |book, cx| {
            book.next();
            cx.notify();
        });
    }

    fn on_previous_tab(
        &mut self,
        _: &keys::PreviousTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_edit(window, cx);
        self.book().update(cx, |book, cx| {
            book.previous();
            cx.notify();
        });
    }

    fn on_new_tab(&mut self, _: &keys::NewTab, window: &mut Window, cx: &mut Context<Self>) {
        let base = self
            .navo()
            .read_with(cx, |view, _| {
                view.browser.state().active_tab().base_or_location().clone()
            })
            .ok()
            .or_else(|| self.book().read(cx).active().map(|tab| tab.base.clone()));
        let Some(base) = base else {
            return;
        };
        self.book().update(cx, |book, cx| {
            book.add("", base);
            cx.notify();
        });
        self.start_edit(window, cx);
    }

    fn on_close_tab(&mut self, _: &keys::CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.book().read(cx).active().map(|tab| tab.id) else {
            return;
        };
        let emptied = self.book().update(cx, |book, cx| {
            if !book.close(id) {
                return false;
            }
            cx.notify();
            book.is_empty()
        });
        if emptied {
            self.edit = None;
            let navo_window = self.navo_window();
            let _ = self
                .navo()
                .update(cx, |view, cx| view.hide_find(navo_window, cx));
        } else {
            self.cancel_edit(window, cx);
        }
    }

    /// While the query is being edited, lets the key go on to the text field; true then.
    fn leave_to_editor(&self, cx: &mut Context<Self>) -> bool {
        let is_editing = self.edit.is_some();
        if is_editing {
            cx.propagate();
        }
        is_editing
    }

    fn stop(&mut self, _: &keys::Stop, window: &mut Window, cx: &mut Context<Self>) {
        if self.cancel_op_dialog(window, cx) {
            return;
        }
        if self.cancel_edit(window, cx) {
            return;
        }
        if self.dismiss_keep(window, cx) {
            return;
        }
        if self.pane_tab_notice.take().is_some()
            || self.op_notice.take().is_some()
            || self.keep_notice.take().is_some()
        {
            cx.notify();
            return;
        }
        if !self.stop_active(cx) {
            self.return_to_navo(cx);
        }
    }
}

/// The shortcuts that act on the results behind the confirm dialog. They are left unregistered
/// while the dialog is up; only Esc stays.
fn background_actions(root: Stateful<Div>, cx: &mut Context<FindWindow>) -> Stateful<Div> {
    root.on_action(cx.listener(FindWindow::back_to_navo))
        .on_action(cx.listener(FindWindow::edit_query))
        .on_action(cx.listener(FindWindow::run_again))
        .on_action(cx.listener(FindWindow::on_toggle_case))
        .on_action(cx.listener(FindWindow::on_toggle_regex))
        .on_action(cx.listener(FindWindow::on_toggle_groups))
        .on_action(cx.listener(FindWindow::on_toggle_lines))
        .on_action(cx.listener(FindWindow::on_keep))
        .on_action(cx.listener(FindWindow::on_up))
        .on_action(cx.listener(FindWindow::on_down))
        .on_action(cx.listener(FindWindow::on_page_up))
        .on_action(cx.listener(FindWindow::on_page_down))
        .on_action(cx.listener(FindWindow::on_first))
        .on_action(cx.listener(FindWindow::on_last))
        .on_action(cx.listener(FindWindow::on_reveal))
        .on_action(cx.listener(FindWindow::on_reveal_and_leave))
        .on_action(cx.listener(FindWindow::on_swap_target))
        .on_action(cx.listener(FindWindow::on_open_as_pane_tab))
        .on_action(cx.listener(FindWindow::on_copy))
        .on_action(cx.listener(FindWindow::on_move))
        .on_action(cx.listener(FindWindow::on_mark))
        .on_action(cx.listener(FindWindow::on_view))
        .on_action(cx.listener(FindWindow::on_next_tab))
        .on_action(cx.listener(FindWindow::on_previous_tab))
        .on_action(cx.listener(FindWindow::on_new_tab))
        .on_action(cx.listener(FindWindow::on_close_tab))
}

/// The refusal text of the failed plan `id`, when it failed.
fn plan_refusal(navo: &NavoWindow, id: u64) -> Option<SharedString> {
    navo.browser
        .jobs()
        .iter()
        .find_map(|job| match &job.status {
            JobStatus::Failed(message) if job.id == id => Some(message.clone().into()),
            _ => None,
        })
}

impl Render for FindWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.refocus) && self.edit.is_none() && self.keep.is_none() {
            self.focus(window, cx);
        }
        let theme = tokens::current(cx).clone();
        let is_modal = self.op.is_some() || self.keep.is_some();
        div()
            .id("find-window")
            .key_context(FIND_RESULTS_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::stop))
            .when(!is_modal, |root| background_actions(root, cx))
            .test_support()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.colors.background)
            .text_color(theme.colors.text)
            .font_family(theme.typography.ui_font.clone())
            .text_size(theme.typography.body)
            .child(self.title_bar(cx))
            .child(self.query_row(window, cx))
            .child(self.progress_track(&theme, cx))
            .child(self.summary_row(&theme, cx))
            .child(self.state_notices(cx))
            .child(self.results_body(window, cx))
            .child(self.footer(&theme, cx))
            .children(self.keep_popover_overlay(cx))
            .children(self.op_dialog_overlay(cx))
    }
}
