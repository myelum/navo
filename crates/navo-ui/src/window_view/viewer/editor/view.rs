use gpui_kit::base::TestSupportExt;
use gpui_kit::component::input::{Editor, MovePageDown};
use gpui_kit::{Role, Stateful};

use super::find::FilterAction;
use super::overlay::{OverlayLook, overlay};
use super::{EditorNote, EditorView};
use crate::format;
use crate::prelude::*;
use crate::tokens::{self, Theme};
use crate::window_view::viewer::EDITOR_CONTEXT;
use crate::window_view::viewer::encoding::encoding_button;
use crate::window_view::viewer::keys::{
    BookmarkMatchingLines, CopyMatchingLines, DuplicateLine, KeepMatchingLines, MoveLineDown,
    MoveLineUp, RemoveMatchingLines, SelectAllOccurrences, SelectNextOccurrence, ToggleLineComment,
};
use crate::window_view::viewer::language::language_control;
use crate::window_view::viewer::search::GO_TO_CONTEXT;
use crate::window_view::viewer::search::bar::{BarLook, bar_row};
use crate::window_view::viewer::search::find_all::{
    close_find_all, find_all_panel, go_to_found, move_in_find_all,
};
use crate::window_view::viewer::search::overview::StripLook;
use crate::window_view::viewer::view_menu::view_button;
use crate::window_view::viewer::{
    Back, CopyPathLine, FindAll, FindSelection, ListClose, ListDown, ListGo, ListUp, MatchCase,
    NewerSearch, OlderSearch, OpenFind, OpenGoTo, OpenReplace, PageDown, ReplaceAll, ToggleRegex,
};

impl EditorView {
    fn go_to_bar(&self, t: &Theme) -> Option<AnyElement> {
        let bar = self.go_to.as_ref()?;
        let look = BarLook {
            id: "editor-go-to",
            input_id: "editor-go-to-input",
            error_id: "editor-go-to-error",
            label: "Go to line",
            input: &bar.input,
            is_find: false,
            match_case: None,
            count: None,
            error: bar.error.clone(),
        };
        let row = bar_row(t, look, |_, _, _| {});
        Some(
            div()
                .key_context(GO_TO_CONTEXT)
                .child(row)
                .into_any_element(),
        )
    }

    fn bar(&self, t: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some(go_to) = self.go_to_bar(t) {
            return Some(go_to);
        }
        let bar = self.find.bar.as_ref()?;
        let look = BarLook {
            id: "editor-bar",
            input_id: "editor-input",
            error_id: "editor-bar-error",
            label: "Find",
            input: &bar.input,
            is_find: true,
            match_case: Some(self.find.match_case),
            count: self.count_text(),
            error: bar.error.clone(),
        };
        let row = bar_row(t, look, cx.listener(|view, _, _, cx| view.toggle_case(cx)));
        let bar = div()
            .flex()
            .min_w_0()
            .items_center()
            .gap(t.spacing.md)
            .child(row)
            .child(self.regex_button(cx))
            .children(self.filter_menu(t, cx))
            .children(self.replace_row(t, cx));
        Some(bar.into_any_element())
    }

    fn message(&self, window: &Window, cx: &App) -> Option<SharedString> {
        if self.is_overwrite_armed() {
            return Some(super::save::CHANGED_WARNING.into());
        }
        let note = match &self.note {
            Some(EditorNote::Text(text)) => Some(text.clone()),
            _ => None,
        };
        if self.is_preview_focused(window, cx) {
            return self.preview_status(cx).or(note);
        }
        note.or_else(|| self.preview_status(cx))
    }

    fn header(&self, t: &Theme, window: &Window, cx: &mut Context<Self>) -> Div {
        let count = self.count_text().filter(|_| self.find.bar.is_none());
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(t.spacing.md)
            .px(t.spacing.xl)
            .h(t.spacing.path_height)
            .border_b_1()
            .border_color(t.colors.line)
            .bg(t.colors.rail)
            .child(self.header_facts(t, window))
            .when_some(self.message(window, cx), |d, note| {
                d.child(status(t, "viewer-message", note))
            })
            .when_some(count, |d, count| d.child(status(t, "find-count", count)))
            .children(
                self.host
                    .is_preview
                    .then(|| Self::problem_count(t, self.lint.counts()))
                    .flatten(),
            )
            .children(self.bar(t, cx))
            .child(view_button())
    }

    /// The title and size. The preview has no status line, so it also shows the mode, encoding,
    /// Syntax button and unsaved mark. Clipped when the header is crowded.
    fn header_facts(&self, t: &Theme, window: &Window) -> Div {
        let is_preview = self.host.is_preview;
        let mode = if self.editing {
            "Editing"
        } else {
            "Text · read-only"
        };
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .items_center()
            .gap(t.spacing.md)
            .child(
                div()
                    .id("viewer-title")
                    .test_support()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.host.title.clone()),
            )
            .child(
                div()
                    .flex()
                    .gap(t.spacing.md)
                    .text_color(t.colors.muted)
                    .text_size(t.typography.small)
                    .children(is_preview.then_some(mode))
                    .children(self.stamp.map(|stamp| format::size(stamp.len))),
            )
            .when(is_preview, |d| {
                let is_bar_open = self.find.bar.is_some() || self.go_to.is_some();
                d.child(encoding_button(self.encoding))
                    .children(language_control(true, is_bar_open, window))
                    .when(self.dirty, |d| {
                        d.child(div().text_color(t.colors.mark).child("●"))
                    })
            })
    }

    fn find_keys(root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        root.on_action(cx.listener(|view, _: &OpenFind, window, cx| view.open_find(window, cx)))
            .on_action(cx.listener(|view, _: &Back, window, cx| view.back(window, cx)))
            .on_action(cx.listener(|view, _: &MatchCase, _, cx| view.toggle_case(cx)))
            .on_action(cx.listener(|view, _: &ToggleRegex, _, cx| view.toggle_regex(cx)))
            .on_action(cx.listener(|view, _: &OpenReplace, window, cx| {
                view.open_replace(window, cx);
            }))
            .on_action(cx.listener(|view, _: &ReplaceAll, window, cx| {
                view.replace_all_matches(window, cx);
            }))
            .on_action(cx.listener(|view, _: &OlderSearch, window, cx| {
                view.recall(true, window, cx);
            }))
            .on_action(cx.listener(|view, _: &NewerSearch, window, cx| {
                view.recall(false, window, cx);
            }))
            .on_action(cx.listener(|view, _: &FindAll, window, cx| {
                view.find_all_in_bar(window, cx);
            }))
            .on_action(cx.listener(|view, _: &FindSelection, window, cx| {
                view.find_selection(window, cx);
            }))
            .on_action(cx.listener(|view, _: &OpenGoTo, window, cx| view.open_go_to(window, cx)))
            .on_action(cx.listener(|view, _: &CopyPathLine, _, cx| view.copy_path_line(cx)))
            .on_action(|_: &PageDown, window, cx| {
                window.dispatch_action(Box::new(MovePageDown), cx);
            })
    }

    /// Wires the four Filter Lines commands (Ctrl+K) to the view.
    fn filter_keys(root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        root.on_action(cx.listener(|view, _: &KeepMatchingLines, window, cx| {
            view.filter_lines(FilterAction::Keep, window, cx);
        }))
        .on_action(cx.listener(|view, _: &RemoveMatchingLines, window, cx| {
            view.filter_lines(FilterAction::Remove, window, cx);
        }))
        .on_action(cx.listener(|view, _: &CopyMatchingLines, window, cx| {
            view.filter_lines(FilterAction::Copy, window, cx);
        }))
        .on_action(cx.listener(|view, _: &BookmarkMatchingLines, window, cx| {
            view.filter_lines(FilterAction::Bookmark, window, cx);
        }))
    }

    /// Wires multi-cursor occurrence selection and line editing operations to the editor.
    fn edit_keys(root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        root.on_action(cx.listener(|view, _: &SelectNextOccurrence, _, cx| {
            view.select_next_occurrence(cx);
        }))
        .on_action(cx.listener(|view, _: &SelectAllOccurrences, _, cx| {
            view.select_all_occurrences(cx);
        }))
        .on_action(cx.listener(|view, _: &MoveLineUp, window, cx| {
            view.move_lines(true, window, cx);
        }))
        .on_action(cx.listener(|view, _: &MoveLineDown, window, cx| {
            view.move_lines(false, window, cx);
        }))
        .on_action(cx.listener(|view, _: &DuplicateLine, window, cx| {
            view.duplicate_lines(window, cx);
        }))
        .on_action(cx.listener(|view, _: &ToggleLineComment, window, cx| {
            view.toggle_line_comment(window, cx);
        }))
    }

    fn list_keys(root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        root.on_action(cx.listener(|view, _: &ListUp, _, cx| move_in_find_all(view, false, cx)))
            .on_action(cx.listener(|view, _: &ListDown, _, cx| move_in_find_all(view, true, cx)))
            .on_action(cx.listener(|view, _: &ListGo, window, cx| go_to_found(view, window, cx)))
            .on_action(cx.listener(|view, _: &ListClose, window, cx| {
                close_find_all(view, window, cx);
            }))
    }

    fn text_area(&self, t: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let bookmarks: Vec<u64> = self.marking.bookmarks.iter().collect();
        let line_ends = self.marking.line_ends && !self.editing;
        let look = OverlayLook::new(t, bookmarks, line_ends);
        let this = cx.entity().downgrade();
        let theme = t.clone();
        let strip_look = StripLook {
            t,
            shown: self.marking.ticks(),
            entity: cx.entity_id(),
        };
        let strip = self.overview.element(&strip_look, move |y, _, cx| {
            let _ = this.update(cx, |view, cx| view.overview_click(y, &theme, cx));
        });
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            // gpui-component 0.9.1's `Editor::render` delegates to `Input::from_state`, which
            // unconditionally sets `value_exposed = true` (no public opt-out on `Editor`), so
            // `gpui-base` clones `self.text.to_string()` per frame when a11y/test-support is
            // active. Large read-only F3 views avoid this boundary by staying in `PagedView`.
            .child(Editor::new(&self.editor).h_full().readonly(!self.editing))
            .child(overlay(self.editor.clone(), look))
            .child(strip)
    }
}

fn status(t: &Theme, id: &'static str, text: SharedString) -> impl IntoElement {
    div()
        .id(id)
        .flex_none()
        .role(Role::Status)
        .aria_label(text.clone())
        .test_support()
        .text_color(t.colors.muted)
        .text_size(t.typography.small)
        .child(text)
}

impl EditorView {
    fn body_row(&self, t: &Theme, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let text = self.text_area(t, cx).into_any_element();
        match self.split_pane(t, window, cx) {
            Some(pane) => div()
                .flex()
                .flex_1()
                .min_h_0()
                .child(text)
                .child(pane)
                .into_any_element(),
            None => text,
        }
    }
}

impl Render for EditorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens::current(cx).clone();
        self.sync_line_numbers(window, cx);
        self.sync_soft_wrap(window, cx);
        self.sync_decorations(&t, cx);
        self.sync_diff_gutter(&t, cx);
        self.update_overview(&t, cx);
        self.marking.sync_find_all();
        let rows = self.found_rows(cx);
        let panel = find_all_panel(&t, &self.marking, rows);
        let root = div().id("editor-view").key_context(EDITOR_CONTEXT);
        let root = Self::lint_keys(Self::find_keys(root, cx), cx);
        let root = Self::edit_keys(Self::filter_keys(root, cx), cx);
        let root = Self::transform_keys(Self::draft_keys(root, cx), cx);
        Self::preview_keys(Self::list_keys(root, cx), cx)
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .size_full()
            .child(self.header(&t, window, cx))
            .children(self.draft_banner(&t, cx))
            .child(self.body_row(&t, window, cx))
            .children(panel)
    }
}
