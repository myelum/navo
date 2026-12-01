//! Space file marks and F3 viewer-at-line hand-off from the floating find-results window.

use navo_core::Location;

use super::FindWindow;
use super::reveal::{file_location, row_file_id};
use crate::find_results::book::FindTab;
use crate::find_results::rows::Row;
use crate::prelude::*;

impl FindWindow {
    /// Toggles the mark on the cursor's file (a line or `More` row marks its parent file) and
    /// advances the cursor down one row. Folder rows and empty lists are safe no-ops.
    pub(super) fn toggle_mark_and_advance(&mut self, cx: &mut Context<Self>) {
        if self.has_open_op_dialog(cx) {
            return;
        }
        self.book().update(cx, |book, cx| {
            let Some(tab) = book.active_mut() else {
                return;
            };
            let Some(file_id) = tab.cursor.and_then(row_file_id) else {
                return;
            };
            if !tab.marks.remove(&file_id) {
                tab.marks.insert(file_id);
            }
            if let Some(current) = tab.cursor_index() {
                let last = tab.rows.len().saturating_sub(1);
                let next = current.saturating_add(1).min(last);
                tab.cursor = tab.rows.get(next).copied();
                tab.scroll.keep_visible(next, &tab.rows, &tab.store);
            }
            cx.notify();
        });
    }

    /// Activates Navo and opens the cursor's file in Navo's viewer, jumping to the hit line on
    /// `Row::Line` rows unless the active search tab is a `hex:` query.
    pub(super) fn view_cursor(&mut self, cx: &mut Context<Self>) {
        if self.has_open_op_dialog(cx) {
            return;
        }
        let Some((location, line)) = self.book().read(cx).active().and_then(cursor_view_target)
        else {
            return;
        };
        let navo = self.navo().clone();
        let _ = cx.update_window(self.navo_window(), |_, window, cx| {
            let _ = navo.update(cx, |navo, cx| {
                window.activate_window();
                navo.view_location(location, window, cx);
                navo.open_viewer_at_line(line, None);
                cx.notify();
            });
        });
    }
}

fn cursor_view_target(tab: &FindTab) -> Option<(Location, Option<u64>)> {
    let cursor = tab.cursor?;
    let file_id = row_file_id(cursor)?;
    let location = file_location(tab, file_id)?;
    let line = if tab.query.hex.is_some() {
        None
    } else if let Row::Line { file, nth } = cursor {
        tab.store
            .file(file)?
            .lines()
            .nth(usize::from(nth))
            .map(|hit| hit.line)
    } else {
        None
    };
    Some((location, line))
}
