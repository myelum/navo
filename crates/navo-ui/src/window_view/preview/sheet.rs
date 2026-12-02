use gpui_kit::Role;
use gpui_kit::base::TestSupportExt;

use super::Shown;
use super::file::FilePreview;
use super::header::{title_of, title_view};
use super::nest::breadcrumb;
use super::stats::StatsLook;
use super::summary::{Picks, Sections, summary};
use super::view::view_button;
use crate::commands::active;
use crate::prelude::*;
use crate::side_sheet::{SheetFrame, SideSheet, on_resize_keys};
use crate::tokens::{self, Theme};
use crate::window_view::NavoWindow;
use crate::window_view::viewer::CONTEXT as VIEWER;

const WIDE_SHEET: f32 = 760.;

#[derive(Clone, Copy)]
struct BodyLook {
    frame: SheetFrame,
    is_browsing: bool,
}
const ROW_STATS: f32 = 720.;
const SUMMARY_SHARE: f32 = 0.42;

fn note(t: &Theme, id: &'static str, text: SharedString) -> impl IntoElement + use<> {
    div()
        .id(id)
        .role(Role::Status)
        .aria_label(text.clone())
        .test_support()
        .p(t.spacing.xxl)
        .text_color(t.colors.muted)
        .child(text)
}

fn file_body(t: &Theme, file: &FilePreview) -> AnyElement {
    if let Some(body) = &file.body {
        return div()
            .id("preview-body")
            .key_context(VIEWER)
            .test_support()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .child(body.view())
            .into_any_element();
    }
    match &file.message {
        Some(message) => note(t, "preview-message", message.clone()).into_any_element(),
        None if file.is_loading() => {
            note(t, "preview-loading", "Loading…".into()).into_any_element()
        }
        None => note(t, "preview-message", "Nothing to show.".into()).into_any_element(),
    }
}

impl NavoWindow {
    pub(in crate::window_view) fn preview_keys(
        &self,
        root: Div,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let t = tokens::current(cx).clone();
        let frame = self.sheet_frame(&t, window, cx);
        on_resize_keys(root, &self.preview.sheet, frame)
    }

    pub(in crate::window_view) fn preview_layer(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.viewer.is_some() || !self.preview.sheet.read(cx).is_shown(cx) {
            return None;
        }
        let t = tokens::current(cx).clone();
        let frame = self.sheet_frame(&t, window, cx);
        let this = cx.weak_entity();
        let shown = self.preview.shown.as_ref();
        let is_folder = matches!(shown, Some(Shown::Folder(_)));
        let is_browsing = self.preview.is_browsing(window, cx);
        let body = self.preview_body(&t, BodyLook { frame, is_browsing }, cx);
        let close_key = self.close_key(is_browsing, cx);
        let sheet = SideSheet::new("preview-sheet", &self.preview.sheet, frame)
            .label("Preview")
            .header(title_view(
                &t,
                title_of(&t, shown),
                is_browsing,
                is_folder.then(|| view_button(cx.weak_entity()).into_any_element()),
            ))
            .close(close_key.clone().unwrap_or_default(), move |window, cx| {
                let _ = this.update(cx, |view, cx| {
                    view.close_preview(cx);
                    view.focus_core_pane(window, cx);
                    cx.notify();
                });
            })
            .body(self.browse_frame(body, cx))
            .accent_ring(is_browsing);
        let sheet = self.footer(sheet, is_browsing, close_key);
        Some(
            div()
                .absolute()
                .top(t.spacing.xs)
                .bottom(t.spacing.xs)
                .left(t.spacing.md)
                .right(t.spacing.md)
                .child(sheet)
                .into_any_element(),
        )
    }

    /// The key that closes the preview from where focus is, as bound now; `None` when unbound.
    pub(in crate::window_view) fn close_key(
        &self,
        is_browsing: bool,
        cx: &App,
    ) -> Option<SharedString> {
        let keymap = active(cx);
        let in_body = is_browsing
            && matches!(self.preview.shown, Some(Shown::File(ref f)) if f.body.is_some());
        let back = in_body.then(|| keymap.keys_in("viewer.back", VIEWER).next());
        back.flatten()
            .or_else(|| keymap.keys_in("preview.leave", "PreviewBrowse").next())
            .map(|key| key.to_owned().into())
    }

    fn footer(
        &self,
        sheet: SideSheet,
        is_browsing: bool,
        close_key: Option<SharedString>,
    ) -> SideSheet {
        let is_folder = matches!(self.preview.shown, Some(Shown::Folder(_)));
        let is_nested = !self.preview.trail.is_empty();
        let sheet = match (is_browsing, is_folder) {
            (true, true) => sheet
                .hint(&["enter"], "Open")
                .hint(&["shift-enter"], "Go to")
                .hint(&["space"], "Mark"),
            (true, false) => sheet.hint(&["shift-enter"], "Go to"),
            (false, _) => Self::list_hints(sheet).hint(&["[", "]"], ""),
        };
        let sheet = match (is_browsing, is_nested, is_folder) {
            (true, true, _) => sheet.hint(&["backspace"], "Up"),
            (true, false, true) => sheet.hint(&["ctrl-r"], "Recount"),
            _ => sheet,
        };
        let sheet = match &close_key {
            Some(key) => sheet.hint(&[key.as_ref()], "Close"),
            None => sheet,
        };
        let note = self.preview.view.note().map(|note| note.to_string());
        let summary = self.preview.folder().and_then(|f| f.marks.summary());
        match note.or(summary) {
            Some(text) => sheet.status(text),
            None => sheet,
        }
    }

    fn list_hints(sheet: SideSheet) -> SideSheet {
        sheet
            .hint(&["ctrl-shift-q"], "Browse")
            .hint(&["enter", "f3"], "Open")
    }

    fn preview_body(&self, t: &Theme, look: BodyLook, cx: &mut Context<Self>) -> AnyElement {
        let body = self.shown_body(t, look, cx);
        match breadcrumb(t, &self.preview.crumbs()) {
            Some(crumbs) => div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .child(crumbs)
                .child(body)
                .into_any_element(),
            None => body,
        }
    }

    fn shown_body(&self, t: &Theme, look: BodyLook, cx: &mut Context<Self>) -> AnyElement {
        match self.preview.shown.as_ref() {
            Some(Shown::File(file)) => file_body(t, file),
            Some(Shown::Folder(_)) => self.folder_body(t, look, cx),
            Some(Shown::Empty) | None => {
                note(t, "preview-empty", "Nothing to preview here.".into()).into_any_element()
            }
        }
    }

    fn stats_look(&self, summary_width: Pixels) -> StatsLook {
        StatsLook {
            is_row: summary_width >= px(ROW_STATS),
            mode: self.preview.size_mode(),
        }
    }

    fn folder_body(
        &self,
        t: &Theme,
        BodyLook { frame, is_browsing }: BodyLook,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let width = self.preview.sheet.read(cx).width(&frame);
        let is_wide = width >= px(WIDE_SHEET);
        let summary_width = if is_wide {
            width * SUMMARY_SHARE
        } else {
            width
        };
        let Some(folder) = self.preview.folder() else {
            return div().into_any_element();
        };
        let sections = Sections {
            show: self.preview_shown(),
            stats: Self::stats(folder, self.stats_look(summary_width), t, cx),
            profile: folder.scan.profile.clone(),
            scroll: folder.summary_scroll.clone(),
            picks: Picks {
                view: cx.weak_entity(),
                spot: folder.spot,
                is_browsing,
                marked: folder.marked_largest(),
            },
        };
        let contents = self.contents_view(t, cx);
        let rows = folder.contents.len().max(1) as f32;
        let tree_height = px(28. + 8. + 4.) + px(24.) * rows;
        let region = || div().flex().min_h_0().min_w_0().overflow_hidden();
        let (tree, rest) = if is_wide {
            (
                region().flex_grow(1.4).flex_basis(px(0.)),
                region().flex_grow(1.).flex_basis(px(0.)),
            )
        } else {
            (
                region().flex_grow(3.).flex_basis(px(0.)).max_h(tree_height),
                region().flex_grow(2.).flex_basis(px(0.)).min_h(px(180.)),
            )
        };
        div()
            .id("preview-folder")
            .test_support()
            .flex()
            .when(!is_wide, |body| body.flex_col())
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(tree.children(contents))
            .child(rest.child(summary(t, sections)))
            .into_any_element()
    }
}
