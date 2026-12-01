use gpui_kit::test::TestWindowExt;
use gpui_kit::{AnyWindowHandle, AppContext as _, ElementId, Entity, TestAppContext};

use super::{editor_text, has_editor, redraw, text_of, window_with};
use crate::window_view::NavoWindow;
use crate::window_view::tests::{fake, press, settle, type_in, viewer_open};
use crate::window_view::viewer::markdown::MarkdownBody;
use crate::window_view::viewer::{FileHooks, Kinds};

fn open_guide(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<NavoWindow>) {
    let (window, view) = window_with(cx, fake(), FileHooks::none(), Kinds::builtin());
    press(cx, window, &view, "shift-f1");
    settle(cx, &view);
    redraw(cx, window);
    (window, view)
}

fn body_of<T>(
    cx: &mut TestAppContext,
    view: &Entity<NavoWindow>,
    read: impl FnOnce(&MarkdownBody, &gpui_kit::App) -> T,
) -> T {
    view.read_with(cx, |view, cx| {
        let body = view.viewer.as_ref()?.body.as_ref()?;
        Some(read(body.as_any().downcast_ref::<MarkdownBody>()?, cx))
    })
    .expect("the guide is shown in the markdown view")
}

#[gpui_kit::test]
fn shift_f1_opens_the_guide_in_the_markdown_view_under_its_own_title(cx: &mut TestAppContext) {
    let (window, view) = open_guide(cx);
    let rendered = body_of(cx, &view, MarkdownBody::rendered);
    assert!(rendered.starts_with("Navo user guide"), "{rendered}");
    assert!(rendered.contains("Reporting a problem"));
    assert!(
        !rendered.contains("]("),
        "links are rendered, not shown raw"
    );
    assert_eq!(text_of(cx, window, "viewer-title"), "Navo user guide");
}

#[gpui_kit::test]
fn the_guide_is_read_only_and_escape_closes_it(cx: &mut TestAppContext) {
    let (window, view) = open_guide(cx);
    press(cx, window, &view, "f4");
    assert!(!has_editor(cx, &view));
    assert!(viewer_open(cx, &view));
    press(cx, window, &view, "escape");
    assert!(!viewer_open(cx, &view));
}

#[gpui_kit::test]
fn the_guide_source_cannot_be_typed_into(cx: &mut TestAppContext) {
    let (window, view) = open_guide(cx);
    press(cx, window, &view, "1");
    let before = editor_text(cx, &view);
    assert!(before.starts_with("# Navo user guide"));
    type_in(cx, window, &view, "x");
    assert_eq!(editor_text(cx, &view), before);
}

#[gpui_kit::test]
fn a_contents_link_jumps_to_its_heading(cx: &mut TestAppContext) {
    let (window, view) = open_guide(cx);
    for _ in 0..4 {
        press(cx, window, &view, "tab");
    }
    press(cx, window, &view, "enter");
    redraw(cx, window);
    assert_eq!(
        body_of(cx, &view, MarkdownBody::top_text),
        "Working with files"
    );
    assert_eq!(text_of(cx, window, "markdown-status"), "");
}

fn shows(cx: &mut TestAppContext, window: AnyWindowHandle, id: impl Into<ElementId>) -> bool {
    let id = id.into();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.try_find(id).is_some_and(|found| found.visible())
    })
    .expect("window")
}

fn click(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    view: &Entity<NavoWindow>,
    id: impl Into<ElementId>,
) {
    let id = id.into();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    })
    .expect("window");
    settle(cx, view);
    redraw(cx, window);
}

#[gpui_kit::test]
fn guide_renders_toc_quick_start_and_jumps_on_toc_click(cx: &mut TestAppContext) {
    let (window, view) = open_guide(cx);
    assert!(shows(cx, window, "guide-toc"));
    assert!(shows(cx, window, "guide-quickstart-cards"));
    click(
        cx,
        window,
        &view,
        ElementId::Name("guide-toc-working-with-files".into()),
    );
    assert_eq!(
        body_of(cx, &view, MarkdownBody::top_text),
        "Working with files"
    );
}

fn set_guide_query(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    view: &Entity<NavoWindow>,
    query: &str,
) {
    let md = view
        .read_with(cx, |view, _| {
            view.viewer
                .as_ref()
                .and_then(|v| v.body.as_ref())
                .and_then(|b| b.as_any().downcast_ref::<MarkdownBody>())
                .map(|b| b.0.clone())
        })
        .expect("guide markdown body");
    cx.update_window(window, |_, window, cx| {
        md.update(cx, |md, cx| md.set_guide_query(query, window, cx));
    })
    .expect("window");
    settle(cx, view);
    redraw(cx, window);
}

#[gpui_kit::test]
fn guide_live_cross_chapter_search_filters_and_jumps(cx: &mut TestAppContext) {
    let (window, view) = open_guide(cx);
    set_guide_query(cx, window, &view, "Multi-rename");

    assert!(shows(cx, window, "guide-search-results"));
    assert!(shows(cx, window, "guide-search-count"));
    assert!(shows(
        cx,
        window,
        ElementId::Name("guide-toc-match-working-with-files".into())
    ));

    click(
        cx,
        window,
        &view,
        ElementId::Name("guide-search-hit-0".into()),
    );
    assert!(!shows(cx, window, "guide-search-results"));
    assert!(shows(cx, window, "markdown-body"));

    set_guide_query(cx, window, &view, "xyzzy-unmatched-term");

    assert!(shows(cx, window, "guide-search-empty"));
    click(cx, window, &view, "guide-search-clear");
    assert!(!shows(cx, window, "guide-search-empty"));
    assert!(shows(cx, window, "markdown-body"));
}

#[gpui_kit::test]
fn guide_keyboard_cheat_sheet_renders_groups_and_toggles(cx: &mut TestAppContext) {
    let (window, view) = open_guide(cx);
    assert!(!shows(cx, window, "guide-cheatsheet"));
    click(cx, window, &view, "guide-cheatsheet-btn");
    assert!(shows(cx, window, "guide-cheatsheet"));
    assert!(shows(
        cx,
        window,
        ElementId::Name("guide-cheat-group-navigation".into())
    ));
    assert!(shows(
        cx,
        window,
        ElementId::Name("guide-cheat-group-file-ops".into())
    ));
    click(cx, window, &view, "guide-cheatsheet-btn");
    assert!(!shows(cx, window, "guide-cheatsheet"));
    assert!(shows(cx, window, "markdown-body"));
}
