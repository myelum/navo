//! Context-menu press-prefetch consumer (disabled) and target snapshot helper.

use navo_core::PaneId;

use super::NavoWindow;
use super::targets::{self, Targets};

impl NavoWindow {
    pub(in crate::window_view) fn prefetch_shell_menu(
        &mut self,
        _pane: PaneId,
        _adds_cursor: bool,
        _extended: bool,
    ) {
    }

    pub(in crate::window_view) fn drop_prefetch(&mut self) {}

    pub(in crate::window_view) fn menu_targets(&self, pane: PaneId) -> Option<Targets> {
        let tab = self.browser.state().pane(pane)?.active();
        let found = targets::targets(tab, &self.browser.rows(tab.id()));
        (!found.items.is_empty()).then_some(found)
    }
}
