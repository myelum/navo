mod block;
mod copy;
mod find;
mod links;
mod preview;
mod runs;
mod table;

use std::any::Any;
use std::rc::Rc;

use gpui_kit::base::{Scrollbar, ScrollbarMode, TestSupportExt};
use gpui_kit::{
    AnyView, FocusHandle, ListAlignment, ListOffset, ListState, MouseButton, MouseDownEvent,
    Stateful, list,
};
use navo_core::Location;
use navo_structured::markdown::{BlockKind, Document};

use super::background::{Job, spawn_job};
use super::body::{BodyKeys, Host, MenuEntry, ViewerBody};
use super::guide::{GuideShell, is_guide_host};
use super::rich_header::{HeaderParts, header};
use super::search::view_find::{ViewFind, find_strip};
use super::{GoEnd, GoStart, PageDown, PageUp, RowDown, RowUp, ScrollLeft, ScrollRight};
use crate::prelude::*;
use crate::tokens;
use block::{Page, draw_block};
use table::TableScrolls;

const CONTEXT: &str = "Markdown";
const LINE_STEP: f32 = 3.;
const OVERDRAW: f32 = 200.;
const MAX_SHOWN_TARGET: usize = 200;

gpui_kit::actions!(
    viewer_markdown,
    [OpenLink, NextLink, PreviousLink, CopyBlock, CopyLink]
);

pub(super) fn bind_keys(cx: &mut App) {
    crate::commands::bind_namespace(cx, "viewer_markdown");
}

fn shown(target: &str) -> String {
    match target.char_indices().nth(MAX_SHOWN_TARGET) {
        Some((at, _)) => format!("{}…", &target[..at]),
        None => target.to_owned(),
    }
}

pub(super) struct MarkdownFile {
    pub doc: Document,
    pub len: u64,
}

pub(super) struct MarkdownView {
    title: SharedString,
    len: u64,
    host: Host,
    focus: FocusHandle,
    doc: Rc<Document>,
    list: ListState,
    picked: Option<u32>,
    find: Option<ViewFind<usize>>,
    pointed: Option<u32>,
    pointed_block: Option<usize>,
    menu_block: Option<usize>,
    note: Option<SharedString>,
    checking: Option<Job>,
    tables: Rc<TableScrolls>,
    is_preview: bool,
    guide: Option<GuideShell>,
    #[cfg(test)]
    drawn: Rc<std::cell::Cell<usize>>,
}

impl MarkdownView {
    fn new(file: MarkdownFile, host: Host, cx: &mut Context<Self>) -> Self {
        let count = file.doc.blocks().len();
        let notes = file.doc.notes();
        let note = (!notes.is_empty()).then(|| SharedString::from(notes.join(" · ")));
        Self {
            title: host.title.clone(),
            len: file.len,
            host,
            focus: cx.focus_handle(),
            doc: Rc::new(file.doc),
            list: ListState::new(count, ListAlignment::Top, px(OVERDRAW)),
            picked: None,
            find: None,
            pointed: None,
            pointed_block: None,
            menu_block: None,
            note,
            checking: None,
            tables: Rc::default(),
            is_preview: false,
            guide: None,
            #[cfg(test)]
            drawn: Rc::default(),
        }
    }

    fn new_in(file: MarkdownFile, host: Host, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let attach_guide = is_guide_host(&host);
        let mut view = Self::new(file, host, cx);
        if attach_guide {
            view.guide = Some(GuideShell::new(&view.doc, window, cx));
        }
        view
    }

    pub(in crate::window_view::viewer) fn guide_query_changed(&mut self, cx: &mut Context<Self>) {
        if let Some(guide) = self.guide.as_mut()
            && guide.sync_query(&self.doc, cx)
        {
            cx.notify();
        }
    }

    /// Sets the live cross-chapter search query in the User Guide shell.
    #[cfg(test)]
    pub(in crate::window_view::viewer) fn set_guide_query(
        &mut self,
        query: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(guide) = self.guide.as_mut() {
            guide.set_query(&self.doc, query, window, cx);
            cx.notify();
        }
    }

    pub(in crate::window_view::viewer) fn clear_guide_query(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(guide) = self.guide.as_mut() {
            guide.clear_query(&self.doc, window, cx);
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    pub(in crate::window_view::viewer) fn select_guide_chapter(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(guide) = self.guide.as_mut() else {
            return;
        };
        guide.clear_query(&self.doc, window, cx);
        if let Some(block_ix) = guide.select_chapter(index) {
            self.list.scroll_to(ListOffset {
                item_ix: block_ix,
                offset_in_item: px(0.),
            });
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(in crate::window_view::viewer) fn toggle_guide_cheat_sheet(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(guide) = self.guide.as_mut() {
            guide.clear_query(&self.doc, window, cx);
            guide.toggle_cheat_sheet();
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    pub(in crate::window_view::viewer) fn open_guide_cheat_sheet(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(guide) = self.guide.as_mut() {
            guide.clear_query(&self.doc, window, cx);
            guide.show_cheat_sheet();
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    pub(in crate::window_view::viewer) fn jump_to_guide_hit(
        &mut self,
        chapter_ix: usize,
        block_ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(guide) = self.guide.as_mut() {
            guide.jump_to_hit(&self.doc, chapter_ix, window, cx);
        }
        self.list.scroll_to(ListOffset {
            item_ix: block_ix,
            offset_in_item: px(0.),
        });
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn say(&mut self, note: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.note = Some(note.into());
        cx.notify();
    }

    fn target(&self, link: u32) -> Option<SharedString> {
        let target = self.doc.link(link)?.target();
        Some(SharedString::from(target.to_owned()))
    }

    fn pick(&mut self, link: u32) {
        self.picked = Some(link);
        if self.is_preview {
            self.note = None;
        }
    }

    pub(super) fn click_link(&mut self, link: u32, opens: bool, cx: &mut Context<Self>) {
        self.pick(link);
        self.pointed = Some(link);
        if opens {
            self.follow_picked(cx);
        } else {
            cx.notify();
        }
    }

    fn follow_picked(&mut self, cx: &mut Context<Self>) {
        let Some(url) = self.picked.and_then(|link| self.target(link)) else {
            cx.propagate();
            return;
        };
        let label = shown(&url);
        match links::classify(&url) {
            links::Link::Web => {
                cx.open_url(&url);
                self.say(format!("Opened {label}"), cx);
            }
            links::Link::Anchor(anchor) => self.go_to_heading(&anchor, &label, cx),
            links::Link::Local(segments) => match links::resolve(&self.host.location, &segments) {
                Some(target) => self.open_if_found(target, cx),
                None => self.say(format!("Cannot open {label}: not a file name."), cx),
            },
            links::Link::Refused => {
                self.say(
                    format!("Not opened: {label} is not a web or file link."),
                    cx,
                );
            }
        }
    }

    fn go_to_heading(&mut self, anchor: &str, label: &str, cx: &mut Context<Self>) {
        let doc = &self.doc;
        let found = doc.blocks().iter().position(|block| {
            matches!(block.kind, BlockKind::Heading(_)) && links::slug(doc.text(block)) == anchor
        });
        match found {
            Some(item_ix) => {
                self.list.scroll_to(ListOffset {
                    item_ix,
                    offset_in_item: px(0.),
                });
                cx.notify();
            }
            None => self.say(
                navo_l10n::t!("viewer-markdown-heading-missing", name = label),
                cx,
            ),
        }
    }

    fn open_if_found(&mut self, target: Location, cx: &mut Context<Self>) {
        let head = self.host.hooks.head.clone();
        self.checking = Some(spawn_job(
            cx,
            move |_, send| {
                let found = head(&target).is_ok();
                send((target, found));
            },
            |view: &mut Self, (target, found): (Location, bool), cx| {
                view.checking = None;
                if found {
                    (view.host.open)(target, cx);
                } else {
                    view.say(format!("Not found: {}", shown(target.as_str())), cx);
                }
            },
        ));
    }

    fn step_link(&mut self, backward: bool, cx: &mut Context<Self>) {
        let count = u32::try_from(self.doc.links().len()).unwrap_or(u32::MAX);
        if count == 0 {
            self.say("No links in this file.", cx);
            return;
        }
        let next = match (self.picked, backward) {
            (None, false) => 0,
            (None, true) => count - 1,
            (Some(at), false) => (at + 1) % count,
            (Some(at), true) => at.checked_sub(1).unwrap_or(count - 1),
        };
        self.pick(next);
        if let Some(link) = self.doc.link(next) {
            self.list.scroll_to_reveal_item(link.block());
        }
        cx.notify();
    }

    fn scroll_by(&mut self, distance: Pixels, cx: &mut Context<Self>) {
        self.list.scroll_by(distance);
        cx.notify();
    }

    fn scroll_tables(&mut self, distance: Pixels, cx: &mut Context<Self>) {
        self.tables.scroll_by(distance);
        cx.notify();
    }

    fn scroll_to(&mut self, end: bool, cx: &mut Context<Self>) {
        if end {
            self.list.scroll_to_end();
        } else {
            self.list.scroll_to(ListOffset::default());
        }
        cx.notify();
    }

    fn keys(root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        let line = tokens::current(cx).typography.line_height * LINE_STEP;
        root.on_action(cx.listener(move |view, _: &RowUp, _, cx| view.scroll_by(-line, cx)))
            .on_action(cx.listener(move |view, _: &RowDown, _, cx| view.scroll_by(line, cx)))
            .on_action(cx.listener(|view, _: &PageUp, window, cx| {
                view.scroll_by(-window.viewport_size().height * 0.8, cx);
            }))
            .on_action(cx.listener(|view, _: &PageDown, window, cx| {
                view.scroll_by(window.viewport_size().height * 0.8, cx);
            }))
            .on_action(cx.listener(move |view, _: &ScrollLeft, _, cx| {
                view.scroll_tables(-line, cx);
            }))
            .on_action(cx.listener(move |view, _: &ScrollRight, _, cx| {
                view.scroll_tables(line, cx);
            }))
            .on_action(cx.listener(|view, _: &GoStart, _, cx| view.scroll_to(false, cx)))
            .on_action(cx.listener(|view, _: &GoEnd, _, cx| view.scroll_to(true, cx)))
            .on_action(cx.listener(|view, _: &OpenLink, _, cx| view.follow_picked(cx)))
            .on_action(cx.listener(|view, _: &NextLink, _, cx| view.step_link(false, cx)))
            .on_action(cx.listener(|view, _: &PreviousLink, _, cx| view.step_link(true, cx)))
            .on_action(cx.listener(|view, _: &CopyBlock, _, cx| view.copy_block(cx)))
            .on_action(cx.listener(|view, _: &CopyLink, _, cx| view.copy_link(cx)))
    }

    fn forget_pointed(root: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        root.capture_any_mouse_down(cx.listener(|view, event: &MouseDownEvent, _, _| {
            if event.button == MouseButton::Right {
                view.pointed = None;
                view.pointed_block = None;
            }
        }))
    }

    fn blocks(&self, page: Page) -> impl IntoElement {
        #[cfg(test)]
        let drawn = self.drawn.clone();
        list(self.list.clone(), move |index, window, cx| {
            #[cfg(test)]
            drawn.set(drawn.get() + 1);
            let shown = draw_block(&page, index, window);
            match page.view.upgrade() {
                Some(view) => view.read(cx).tint_found(&page.t, index, shown),
                None => shown,
            }
        })
        .size_full()
    }
}

impl Render for MarkdownView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = tokens::current(cx).clone();
        let picked = self.picked.and_then(|link| self.target(link));
        let parts = HeaderParts {
            title: self.title.clone(),
            mode: "Markdown".into(),
            len: self.len,
            detail: picked.map(|url| {
                let label = shown(&url);
                ("markdown-link", format!("Enter opens {label}").into())
            }),
            status: self.note.clone().map(|note| ("markdown-status", note)),
        };
        let page = Page {
            t: t.clone(),
            doc: self.doc.clone(),
            picked: self.picked,
            view: cx.weak_entity(),
            tables: self.tables.clone(),
        };
        let root = div()
            .id("markdown")
            .key_context(CONTEXT)
            .track_focus(&self.focus);
        let root = Self::find_keys(Self::keys(Self::forget_pointed(root, cx), cx), cx);
        let body = div()
            .id("markdown-body")
            .test_support()
            .relative()
            .flex_1()
            .min_h_0()
            .child(self.blocks(page))
            .child(
                Scrollbar::vertical(&self.list)
                    .id("markdown-scrollbar")
                    .mode(ScrollbarMode::Always),
            );
        if let Some(guide) = &self.guide {
            let reading = div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .bg(t.colors.surface)
                .children(self.find.as_ref().map(|find| find_strip(&t, find)))
                .child(body)
                .into_any_element();
            return root
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .size_full()
                .child(guide.render(&t, self.title.clone(), self.note.clone(), reading, cx));
        }
        root.flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .size_full()
            .bg(t.colors.surface)
            .text_color(t.colors.text)
            .text_size(t.typography.body)
            .line_height(t.typography.line_height)
            .when(!self.is_preview, |root| root.child(header(&t, parts)))
            .children(self.find.as_ref().map(|find| find_strip(&t, find)))
            .child(body)
    }
}

pub(super) struct MarkdownBody(pub Entity<MarkdownView>);

impl MarkdownBody {
    pub(super) fn new_in(
        file: MarkdownFile,
        host: Host,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        Self(cx.new(|cx| MarkdownView::new_in(file, host, window, cx)))
    }

    #[cfg(test)]
    pub(super) fn rendered(&self, cx: &App) -> String {
        self.0.read(cx).rendered()
    }

    #[cfg(test)]
    pub(super) fn top_text(&self, cx: &App) -> String {
        self.0.read(cx).top_text()
    }

    #[cfg(test)]
    pub(super) fn drawn(&self, cx: &App) -> usize {
        self.0.read(cx).drawn.get()
    }
}

impl ViewerBody for MarkdownBody {
    fn view(&self) -> AnyView {
        self.0.clone().into()
    }

    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.0.read(cx).focus.clone()
    }

    fn keys(&self, _: &App) -> BodyKeys {
        BodyKeys::Normal(vec![
            ("Tab", "Next link"),
            ("Enter", "Open link"),
            ("Ctrl+Click", "Open link"),
        ])
    }

    fn find_again(&self, backward: bool, window: &mut Window, cx: &mut App) {
        self.0
            .update(cx, |view, cx| view.find_next(backward, window, cx));
    }

    fn menu(&self, by_pointer: bool, cx: &mut App) -> Vec<MenuEntry> {
        self.0.update(cx, |view, _| view.menu_entries(by_pointer))
    }

    fn menu_closed(&self, cx: &mut App) {
        self.0.update(cx, |view, _| view.menu_block = None);
    }

    fn set_note(&self, note: SharedString, cx: &mut App) {
        self.0.update(cx, |view, cx| view.say(note, cx));
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
