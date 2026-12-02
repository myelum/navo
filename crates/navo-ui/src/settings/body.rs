//! Builder methods for the settings sheet body passed to the renderer.

use std::rc::Rc;

use gpui_kit::{FocusHandle, ScrollHandle};

use super::{
    DiagnosticRow, Filter, GitPage, IndexProgress, Moved, RollbackState, SearchPage, SettingsBody,
    SheetEvent, Values,
};
use crate::prelude::*;
use crate::window_view::UpdateView;

impl SettingsBody {
    pub fn new(values: Values, row: usize) -> Self {
        let automotive_restart_needed = values.is_changed(super::Field::ModuleAutomotive);
        Self {
            filter: Filter::default().hiding(values.hidden_row()),
            values,
            row: super::clamped_row(row),
            error: None,
            notice: None,
            editor: None,
            is_editing: false,
            shortcuts: None,
            find: None,
            find_focus: None,
            handles: None,
            upgrade: Vec::new(),
            page: SearchPage::default(),
            git: GitPage::default(),
            index: IndexProgress::default(),
            diagnostics: Vec::new(),
            diagnostics_open: false,
            selected_diagnostic: None,
            version: SharedString::default(),
            update: UpdateView::Hidden,
            restart_offered: false,
            rollback: RollbackState::default(),
            focus: None,
            scroll: None,
            viewport_width: None,
            on_event: None,
            summon_key_taken: false,
            clipboard_key_taken: false,
            automotive_restart_needed,
            confirming_terminal_off: false,
        }
    }

    /// Shows the `"Restart Navo to apply"` note under the automotive module row.
    #[must_use]
    pub fn automotive_restart_needed(mut self, needed: bool) -> Self {
        self.automotive_restart_needed = needed;
        self
    }

    /// Shows the inline confirmation under the Terminal module row before killing live sessions.
    #[must_use]
    pub fn confirming_terminal_off(mut self, confirming: bool) -> Self {
        self.confirming_terminal_off = confirming;
        self
    }

    #[must_use]
    pub fn summon_key_taken(mut self, taken: bool) -> Self {
        self.summon_key_taken = taken;
        self
    }

    #[must_use]
    pub fn clipboard_key_taken(mut self, taken: bool) -> Self {
        self.clipboard_key_taken = taken;
        self
    }

    #[must_use]
    pub fn error(mut self, message: Option<SharedString>) -> Self {
        self.error = message;
        self
    }

    /// Sets the error line and the neutral notice line; a deferred outcome uses the latter.
    #[must_use]
    pub fn messages(mut self, error: Option<SharedString>, notice: Option<SharedString>) -> Self {
        self.error = error;
        self.notice = notice;
        self
    }

    #[must_use]
    pub fn editor(mut self, editor: Option<AnyElement>) -> Self {
        self.editor = editor;
        self
    }

    /// Marks whether a Settings value editor (typed or recorded-key) is currently open.
    #[must_use]
    pub fn editing(mut self, is_editing: bool) -> Self {
        self.is_editing = is_editing;
        self
    }

    #[must_use]
    pub fn shortcuts(mut self, page: Option<AnyElement>) -> Self {
        self.shortcuts = page;
        self
    }

    #[must_use]
    pub fn filter(mut self, filter: Filter) -> Self {
        self.filter = filter.hiding(self.values.hidden_row());
        self
    }

    #[must_use]
    pub fn find(mut self, bar: Option<AnyElement>) -> Self {
        self.find = bar;
        self
    }

    /// Focus handle of the Find input so Tab/Shift+Tab ordering starts from Find.
    #[must_use]
    pub fn find_focus(mut self, focus: Option<FocusHandle>) -> Self {
        self.find_focus = focus;
        self
    }

    #[must_use]
    pub fn upgrade(mut self, items: Vec<Moved>) -> Self {
        self.upgrade = items;
        self
    }

    #[must_use]
    pub fn search_page(mut self, page: SearchPage) -> Self {
        self.page = page;
        self
    }

    #[must_use]
    pub fn git_page(mut self, page: GitPage) -> Self {
        self.git = page;
        self
    }

    #[must_use]
    pub fn index_progress(mut self, progress: IndexProgress) -> Self {
        self.index = progress;
        self
    }

    #[must_use]
    pub fn diagnostics(mut self, rows: Vec<DiagnosticRow>) -> Self {
        self.diagnostics = rows;
        self
    }

    #[must_use]
    pub fn diagnostics_open(mut self, is_open: bool) -> Self {
        self.diagnostics_open = is_open;
        self
    }

    #[must_use]
    pub fn selected_diagnostic(mut self, selected: Option<usize>) -> Self {
        self.selected_diagnostic = selected;
        self
    }

    #[must_use]
    pub fn version(mut self, version: SharedString) -> Self {
        self.version = version;
        self
    }

    /// The update state; `restart_offered` shows the Restart button beside a ready update.
    #[must_use]
    pub fn update(mut self, update: UpdateView, restart_offered: bool) -> Self {
        self.update = update;
        self.restart_offered = restart_offered;
        self
    }

    /// Sets the skipped-version status and previous-version rollback state for the Updates card.
    #[must_use]
    pub fn rollback(mut self, rollback: RollbackState) -> Self {
        self.rollback = rollback;
        self
    }

    #[must_use]
    pub fn track_focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }

    #[must_use]
    pub fn track_scroll(mut self, scroll: &ScrollHandle) -> Self {
        self.scroll = Some(scroll.clone());
        self
    }

    /// Overrides the viewport width used for responsive layout breakpoints (used by gallery frames).
    #[must_use]
    pub fn viewport_width(mut self, width: Pixels) -> Self {
        self.viewport_width = Some(width);
        self
    }

    #[must_use]
    pub fn on_event(
        mut self,
        handler: impl Fn(&SheetEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_event = Some(Rc::new(handler));
        self
    }
}
