//! Space file marks and F3 viewer-at-line hand-off from the floating find-results window.

use navo_core::Location;

use super::FindWindow;
use super::reveal::{archive_location, file_location, row_file_id};
use crate::find_results::book::FindTab;
use crate::find_results::rows::Row;
use crate::prelude::*;
use crate::window_view::viewer::HitSpot;

impl FindWindow {
    /// Toggles the mark on the cursor's file (a line or `More` row marks its parent file) and
    /// advances the cursor down one row. Folder rows and empty lists are safe no-ops.
    pub(super) fn toggle_mark_and_advance(&mut self, cx: &mut Context<Self>) {
        if self.op_in_progress(cx) {
            return;
        }
        let is_marked = self.book().update(cx, |book, cx| {
            let Some(tab) = book.active_mut() else {
                return false;
            };
            let Some(file_id) = tab.cursor.and_then(row_file_id) else {
                return false;
            };
            if !tab.marks.remove(&file_id) {
                tab.marks.insert(file_id);
            }
            cx.notify();
            true
        });
        if is_marked {
            self.move_cursor(1, cx);
        }
    }

    /// Activates Navo and shows the cursor's file in Navo's viewer: at the hit line on
    /// `Row::Line` rows unless the active search tab is a `hex:` query, and at its member for a
    /// hit inside an archive.
    pub(super) fn view_cursor(&mut self, cx: &mut Context<Self>) {
        if self.op_in_progress(cx) {
            return;
        }
        let Some((location, spot)) = self.book().read(cx).active().and_then(cursor_view_target)
        else {
            return;
        };
        let navo = self.navo().clone();
        let _ = cx.update_window(self.navo_window(), |_, window, cx| {
            let _ = navo.update(cx, |navo, cx| {
                window.activate_window();
                navo.view_hit(location, spot, window, cx);
                cx.notify();
            });
        });
    }
}

fn cursor_view_target(tab: &FindTab) -> Option<(Location, HitSpot)> {
    let cursor = tab.cursor?;
    let file_id = row_file_id(cursor)?;
    if let Some(member) = tab.store.file(file_id)?.member {
        let spot = HitSpot::Member(member.to_owned());
        return Some((archive_location(tab, file_id)?, spot));
    }
    let line = match cursor {
        Row::Line { file, nth } if tab.query.hex.is_none() => tab
            .store
            .file(file)?
            .lines()
            .nth(usize::from(nth))
            .map(|hit| hit.line),
        _ => None,
    };
    let spot = line.map_or(HitSpot::File, HitSpot::Line);
    Some((file_location(tab, file_id)?, spot))
}
