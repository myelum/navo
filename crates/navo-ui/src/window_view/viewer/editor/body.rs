//! The F3 text editor as a viewer body: its keys, menus, View parts and tools, and saving.

use std::any::Any;

use gpui_kit::component::input::{Copy, Cut, Paste, SelectAll};
use gpui_kit::{AnyView, FocusHandle, Focusable};
use navo_core::encoding::TextEncoding;

use super::{EditorView, SplitChoice};
use crate::prelude::*;
use crate::settings::Values;
use crate::window_view::viewer::body::{
    BodyAct, BodyKeys, Carried, Host, Key, MenuEntry, ViewerBody,
};
use crate::window_view::viewer::keys::ShowOutline;
use crate::window_view::viewer::language::shown_name;
use crate::window_view::viewer::menu::marking_entries;
use crate::window_view::viewer::parts::{MARKDOWN_TEXT, PartSet, TEXT};
use crate::window_view::viewer::search::bar::{FIND_KEYS, GO_TO_KEYS, LIST_KEYS, MARK_KEYS};
use crate::window_view::viewer::status_line::{DocState, EditorFacts, Facts, Status};
use crate::window_view::viewer::syntax::Highlight;
use crate::window_view::viewer::{CopyPathLine, FindSelection, OpenGoTo, ShowHex, ToggleFollow};
use crate::window_view::viewer::{FileStamp, FileText, SaveAs};

pub(in crate::window_view::viewer) struct EditorFile {
    pub file: FileText,
    pub highlight: Highlight,
    pub split: Option<SplitChoice>,
}

/// The editor view, and the file's stamp when it was read: a later stamp means it was saved.
pub(in crate::window_view::viewer) struct EditorBody(pub Entity<EditorView>, Option<FileStamp>);

impl EditorBody {
    pub(in crate::window_view::viewer) fn new(
        file: EditorFile,
        host: Host,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let loaded = file.file.stamp;
        Self(cx.new(|cx| EditorView::new(file, host, window, cx)), loaded)
    }

    /// The editor state the body draws.
    pub(in crate::window_view::viewer) fn editor(
        &self,
        cx: &App,
    ) -> Entity<gpui_kit::component::input::EditorState> {
        self.0.read(cx).editor.clone()
    }

    pub(in crate::window_view::viewer) fn has_preview_focus(
        &self,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.0.read(cx).is_preview_focused(window, cx)
    }

    #[cfg(test)]
    pub(in crate::window_view::viewer) fn find_text(&self, cx: &App) -> Option<String> {
        self.0.read(cx).typed(cx)
    }

    #[cfg(test)]
    pub(in crate::window_view::viewer) fn preview_renders(&self, cx: &App) -> usize {
        self.0
            .read(cx)
            .split
            .as_ref()
            .map_or(0, |split| split.renders)
    }

    #[cfg(test)]
    pub(in crate::window_view::viewer) fn preview_text(&self, cx: &App) -> Option<String> {
        let split = self.0.read(cx).split.as_ref()?;
        Some(split.view().read(cx).rendered())
    }

    #[cfg(test)]
    pub(in crate::window_view::viewer) fn focused_side(
        &self,
        window: &Window,
        cx: &App,
    ) -> Option<&'static str> {
        let view = self.0.read(cx);
        if view.is_preview_focused(window, cx) {
            Some("preview")
        } else if self.focus_handle(cx).is_focused(window) {
            Some("source")
        } else {
            None
        }
    }
}

impl EditorView {
    /// Where the text stands against the file, `loaded` being the stamp it was read with.
    fn doc_state(&self, loaded: Option<FileStamp>) -> DocState {
        if !self.editing {
            DocState::ReadOnly {
                can_edit: self.can_edit,
            }
        } else if self.dirty {
            DocState::Unsaved
        } else if self.stamp != loaded {
            DocState::Saved(self.stamp.map(|stamp| stamp.modified_ms))
        } else {
            DocState::Editing
        }
    }
}

impl ViewerBody for EditorBody {
    fn view(&self) -> AnyView {
        self.0.clone().into()
    }

    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.0.read(cx).editor.read(cx).focus_handle(cx)
    }

    fn keys(&self, cx: &App) -> BodyKeys {
        let view = self.0.read(cx);
        if view.marking.find_all.is_some() {
            return BodyKeys::Modal(LIST_KEYS.to_vec());
        }
        if view.go_to.is_some() {
            return BodyKeys::Modal(GO_TO_KEYS.to_vec());
        }
        if view.find.bar.is_some() {
            return BodyKeys::Modal(FIND_KEYS.to_vec());
        }
        let mut keys: Vec<Key> = vec![("Ctrl+F", "Find"), ("F3", "Next")];
        if view.editing {
            keys.extend([("Ctrl+H", "Replace"), ("Ctrl+S", "Save")]);
        }
        if view.editing && view.has_split() {
            keys.push(("Ctrl+Shift+V", "Preview"));
        }
        if view.is_split() {
            keys.push(("F6", "Focus preview"));
        }
        if view.editing {
            keys.extend(MARK_KEYS);
        } else {
            keys.extend(&MARK_KEYS[1..]);
            keys.push(("Alt+F", "Follow"));
        }
        BodyKeys::Normal(keys)
    }

    fn find_again(&self, backward: bool, window: &mut Window, cx: &mut App) {
        self.0
            .update(cx, |view, cx| view.find_again(backward, window, cx));
    }

    fn act(&self, act: BodyAct, _: &mut Window, cx: &mut App) {
        self.0.update(cx, |view, cx| view.act(act, cx));
    }

    fn go_to_line(&self, line: u64, window: &mut Window, cx: &mut App) {
        self.0
            .update(cx, |view, cx| view.go_to_line(line, window, cx));
    }

    fn carry(&self, cx: &App) -> Option<Carried> {
        let view = self.0.read(cx);
        Some(Carried {
            marks: view.marking.marks.set.clone(),
            bookmarks: view
                .persists
                .then(|| view.marking.carried_bookmarks())
                .flatten(),
        })
    }

    fn menu(&self, _: bool, cx: &mut App) -> Vec<MenuEntry> {
        let editing = self.0.read(cx).editing;
        let mut entries = Vec::new();
        if editing {
            entries.push(MenuEntry::Run("Cut".into(), Box::new(Cut), false));
        }
        entries.push(MenuEntry::Run("Copy".into(), Box::new(Copy), false));
        if editing {
            entries.push(MenuEntry::Run("Paste".into(), Box::new(Paste), false));
        }
        entries.push(MenuEntry::Run(
            "Select all".into(),
            Box::new(SelectAll),
            false,
        ));
        entries.push(MenuEntry::Break);
        entries.push(MenuEntry::Run(
            "Find selection".into(),
            Box::new(FindSelection),
            false,
        ));
        entries.push(MenuEntry::Run(
            "Copy path:line".into(),
            Box::new(CopyPathLine),
            false,
        ));
        entries.push(MenuEntry::Break);
        entries.extend(marking_entries());
        entries.push(MenuEntry::Break);
        entries.push(MenuEntry::Run(
            "Go to line".into(),
            Box::new(OpenGoTo),
            false,
        ));
        if !editing {
            entries.push(MenuEntry::Run(
                "Follow".into(),
                Box::new(ToggleFollow),
                false,
            ));
        }
        entries.push(MenuEntry::Run(
            "Open as Hex".into(),
            Box::new(ShowHex),
            false,
        ));
        entries
    }

    fn parts(&self, cx: &App) -> Option<&'static PartSet> {
        Some(if self.0.read(cx).has_split() {
            &MARKDOWN_TEXT
        } else {
            &TEXT
        })
    }

    fn encoding(&self, cx: &App) -> Option<TextEncoding> {
        Some(self.0.read(cx).encoding)
    }

    /// The View menu's "Outline…" entry, so the mouse reaches Ctrl+Shift+O too.
    fn view_tools(&self, _: &App) -> Vec<MenuEntry> {
        vec![MenuEntry::Run(
            navo_l10n::tr("viewer-outline-menu").into(),
            Box::new(ShowOutline),
            false,
        )]
    }

    fn save_as(&self, cx: &App) -> Option<SaveAs> {
        let view = self.0.read(cx);
        view.editing.then_some(view.save_as)
    }

    fn set_save_as(&self, plan: SaveAs, cx: &mut App) {
        self.0.update(cx, |view, cx| view.set_save_as(plan, cx));
    }

    fn language(&self, cx: &App) -> Option<SharedString> {
        let state = self.0.read(cx).editor.read(cx);
        Some(state.language_name().to_string().into())
    }

    fn status(&self, cx: &App) -> Option<Status> {
        let view = self.0.read(cx);
        let state = view.editor.read(cx);
        let position = view.cursor_position(cx);
        let (crlf, mixed) = view.save_as.endings_for(view.crlf, view.ends.clone());
        let line_ends = match mixed {
            Some(_) => "viewer-status-mixed",
            None if crlf => "viewer-status-crlf",
            None => "viewer-status-lf",
        };
        let facts = EditorFacts {
            problems: view.lint.counts(),
            position,
            line_ends: navo_l10n::tr(line_ends).into(),
            encoding: view.encoding,
            language: shown_name(&state.language_name()),
        };
        Some(Status {
            state: view.doc_state(self.1),
            facts: Facts::Editor(facts),
        })
    }

    fn show_parts(&self, values: &Values, cx: &mut App) {
        self.0.update(cx, |view, cx| view.show_parts(values, cx));
    }

    fn soft_wrap(&self, cx: &App) -> Option<bool> {
        let view = self.0.read(cx);
        (view.editing && view.can_wrap).then_some(view.soft_wrap)
    }

    fn show_soft_wrap(&self, on: bool, cx: &mut App) {
        self.0.update(cx, |view, cx| {
            view.soft_wrap = on;
            cx.notify();
        });
    }

    fn menu_anchor(&self, cx: &App) -> Option<Point<Pixels>> {
        let state = self.0.read(cx).editor.read(cx);
        let cursor = state.cursor();
        let bounds = state.range_to_bounds(&(cursor..cursor))?;
        Some(bounds.bottom_left())
    }

    fn set_note(&self, note: SharedString, cx: &mut App) {
        self.0.update(cx, |view, cx| {
            view.set_note(note);
            cx.notify();
        });
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn is_editing(&self, cx: &App) -> bool {
        self.0.read(cx).editing
    }

    fn can_start_editing(&self, cx: &App) -> bool {
        let view = self.0.read(cx);
        view.can_edit && !view.editing
    }

    fn start_editing(&self, cx: &mut App) -> bool {
        self.0.update(cx, |view, cx| view.start_editing(cx))
    }

    fn is_dirty(&self, cx: &App) -> bool {
        self.0.read(cx).dirty
    }

    fn revision(&self, cx: &App) -> u64 {
        self.0.read(cx).revision
    }

    fn save(&self, cx: &mut App) {
        self.0.update(cx, |view, cx| view.save(cx));
    }

    fn discard_draft(&self, cx: &mut App) {
        self.0.update(cx, |view, cx| view.delete_draft(cx));
    }

    fn repeat_overwrite_warning(&self, cx: &mut App) -> bool {
        self.0
            .update(cx, |view, cx| view.repeat_overwrite_warning(cx))
    }
}
