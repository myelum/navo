use gpui_kit::base::TestSupportExt;
use gpui_kit::{AnyView, Role, canvas};

use super::status_line::status_line;
use super::{CONTEXT, CloseViewer, SaveFile, Viewer};
use crate::prelude::*;
use crate::tokens::{self, Theme};
use crate::window_view::NavoWindow;

fn header(t: &Theme, viewer: &Viewer, window: &Window) -> Div {
    div()
        .relative()
        .flex()
        .items_center()
        .gap(t.spacing.md)
        .px(t.spacing.xl)
        .h(t.spacing.path_height)
        .border_b_1()
        .border_color(t.colors.line)
        .bg(t.colors.rail)
        .when(viewer.focus.is_focused(window), |header| {
            header.child(
                div()
                    .id("viewer-focus-ring")
                    .test_support()
                    .absolute()
                    .inset_0()
                    .m(t.spacing.xxs)
                    .rounded(t.radii.sm)
                    .shadow(t.shadows.focus.clone()),
            )
        })
        .child(
            div()
                .id("viewer-title")
                .test_support()
                .font_weight(FontWeight::SEMIBOLD)
                .child(viewer.shown_title()),
        )
        .child(div().flex_1())
        .when_some(viewer.message.clone(), |d, message| {
            d.child(
                div()
                    .id("viewer-message")
                    .role(Role::Status)
                    .aria_label(message.clone())
                    .test_support()
                    .text_color(t.colors.muted)
                    .text_size(t.typography.small)
                    .child(message),
            )
        })
}

fn status(viewer: &Viewer) -> &'static str {
    match &viewer.opening {
        Some(opening) if opening.is_slow => "Opening… (Esc closes)",
        Some(_) => "Opening…",
        None => "Esc closes.",
    }
}

fn waiting(t: &Theme, viewer: &Viewer) -> impl IntoElement {
    div()
        .id("viewer-status")
        .role(Role::Status)
        .aria_label(status(viewer))
        .test_support()
        .flex_1()
        .p(t.spacing.xxl)
        .text_color(t.colors.muted)
        .child(status(viewer))
}

/// A hidden layer of the size the editor will have: its child gets a layout but no paint.
/// `line` is left free for the status line, so the editor's top row holds when it is shown.
fn staged_layer(staged: AnyView, line: Pixels) -> impl IntoElement {
    div()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .bottom(line)
        .flex()
        .flex_col()
        .invisible()
        .child(staged)
}

impl NavoWindow {
    pub(in crate::window_view) fn viewer_view(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.viewer.as_mut()?.refresh_status(cx);
        let viewer = self.viewer.as_ref()?;
        let t = tokens::current(cx).clone();
        let save = cx.listener(|view, _: &SaveFile, _, cx| view.save_viewer(cx));
        let close = cx.listener(|view, _: &CloseViewer, window, cx| view.close_viewer(window, cx));
        let root = div()
            .id("viewer")
            .key_context(CONTEXT)
            .track_focus(&viewer.focus)
            .on_action(save)
            .on_action(close);
        let root = Self::lister_actions(Self::slot_actions(root, cx), cx);
        let root = Self::marking_actions(Self::menu_opening(root, cx), cx);
        let bounds = viewer.bounds.clone();
        let root = Self::view_actions(root, cx)
            .relative()
            .child(
                canvas(move |area, _, _| bounds.set(area), |_, (), _, _| {})
                    .absolute()
                    .size_full(),
            )
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .bg(t.colors.surface);
        // The staged editor is laid out but not painted, under the paged view it replaces.
        let root = match viewer.staged_view() {
            Some(staged) => root.child(staged_layer(staged, t.spacing.status_height)),
            None => root,
        };
        let root = match &viewer.body {
            Some(body) => root.child(body.view()),
            None => root
                .child(header(&t, viewer, window))
                .child(waiting(&t, viewer)),
        };
        let focus = viewer.body.as_ref().map(|body| body.focus_handle(cx));
        let line = viewer
            .status
            .as_ref()
            .map(|status| status_line(&t, status, focus.as_ref()));
        Some(root.children(line).into_any_element())
    }

    fn save_viewer(&mut self, cx: &mut Context<Self>) {
        if let Some(body) = self.viewer.as_ref().and_then(|viewer| viewer.body.as_ref()) {
            body.save(cx);
        }
    }
}
