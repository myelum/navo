//! 2-pane User Guide shell: top search bar, chapter TOC rail, highlighted cross-chapter search
//! results, Quick Start strip, and Keyboard Cheat Sheet toggle.

use gpui_kit::base::TestSupportExt;
use gpui_kit::component::input::InputEvent;
use gpui_kit::{Role, Subscription, Toggled};
use navo_l10n::{t, tr};
use navo_structured::markdown::Document;

use super::cheat_sheet::{cheat_sheet_view, quick_start_strip};
use super::index::{Chapter, SearchResult, build_chapters, search_guide};
use super::search_view;
use crate::prelude::*;
use crate::primitives::{
    Button, ButtonVariant, IconButton, IconName, Kbd, TextField, TextFieldState, icon,
    text_field_state,
};
use crate::tokens::Theme;
use crate::window_view::viewer::markdown::MarkdownView;

const TOC_WIDTH: f32 = 224.;
const SEARCH_MAX_W: f32 = 420.;
const ACTIVE_BAR_W: f32 = 3.;
const DIMMED: f32 = 0.45;

/// Active reading pane mode for the User Guide shell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum GuideMode {
    #[default]
    Reading,
    CheatSheet,
}

/// Interactive state for the 2-pane User Guide shell attached to `MarkdownView`.
pub(in crate::window_view::viewer) struct GuideShell {
    chapters: Vec<Chapter>,
    active_chapter: usize,
    mode: GuideMode,
    search: Entity<TextFieldState>,
    query: String,
    cached: SearchResult,
    _search: Subscription,
}

impl GuideShell {
    /// Initializes the guide TOC index and live cross-chapter search input.
    pub(in crate::window_view::viewer) fn new(
        doc: &Document,
        window: &mut Window,
        cx: &mut Context<MarkdownView>,
    ) -> Self {
        let placeholder = tr("guide-search-placeholder");
        let search = text_field_state(&placeholder, window, cx);
        let sub = cx.subscribe(
            &search,
            |view: &mut MarkdownView, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    view.guide_query_changed(cx);
                }
            },
        );
        let chapters = build_chapters(doc);
        let chapter_counts = vec![0; chapters.len()];
        Self {
            chapters,
            active_chapter: 0,
            mode: GuideMode::Reading,
            search,
            query: String::new(),
            cached: SearchResult {
                chapter_counts,
                ..SearchResult::default()
            },
            _search: sub,
        }
    }

    pub(in crate::window_view::viewer) fn sync_query(&mut self, doc: &Document, cx: &App) -> bool {
        let next = self.search.read(cx).value().to_string();
        if next == self.query {
            return false;
        }
        self.query = next;
        self.cached = search_guide(doc, &self.chapters, &self.query);
        true
    }

    pub(in crate::window_view::viewer) fn set_query(
        &mut self,
        doc: &Document,
        query: &str,
        window: &mut Window,
        cx: &mut App,
    ) {
        let owned = query.to_owned();
        self.search
            .update(cx, |state, cx| state.set_value(owned.clone(), window, cx));
        self.query = owned;
        self.cached = search_guide(doc, &self.chapters, &self.query);
    }

    pub(in crate::window_view::viewer) fn clear_query(
        &mut self,
        doc: &Document,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.set_query(doc, "", window, cx);
    }

    pub(in crate::window_view::viewer) fn select_chapter(&mut self, index: usize) -> Option<usize> {
        let chapter = self.chapters.get(index)?;
        self.active_chapter = index;
        self.mode = GuideMode::Reading;
        Some(chapter.block_ix)
    }

    pub(in crate::window_view::viewer) fn toggle_cheat_sheet(&mut self) {
        self.mode = match self.mode {
            GuideMode::Reading => GuideMode::CheatSheet,
            GuideMode::CheatSheet => GuideMode::Reading,
        };
    }

    pub(in crate::window_view::viewer) fn show_cheat_sheet(&mut self) {
        self.mode = GuideMode::CheatSheet;
    }

    pub(in crate::window_view::viewer) fn jump_to_hit(
        &mut self,
        doc: &Document,
        chapter_ix: usize,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.active_chapter = chapter_ix;
        self.mode = GuideMode::Reading;
        self.clear_query(doc, window, cx);
    }

    /// Renders the complete 2-pane User Guide shell around `markdown_body`.
    pub(in crate::window_view::viewer) fn render(
        &self,
        t: &Theme,
        title: SharedString,
        note: Option<SharedString>,
        markdown_body: AnyElement,
        cx: &Context<MarkdownView>,
    ) -> Div {
        let right = self.reading_pane(t, markdown_body, cx);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .size_full()
            .bg(t.colors.background)
            .text_color(t.colors.text)
            .text_size(t.typography.body)
            .line_height(t.typography.line_height)
            .child(self.top_bar(t, title, note, cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .child(self.toc_rail(t, cx))
                    .child(right),
            )
    }

    fn top_bar(
        &self,
        t: &Theme,
        title: SharedString,
        note: Option<SharedString>,
        cx: &Context<MarkdownView>,
    ) -> impl IntoElement + use<> {
        let has_query = !self.query.trim().is_empty();
        let is_cheat = !has_query && self.mode == GuideMode::CheatSheet;
        let cheat_btn = Button::new("guide-cheatsheet-btn", tr("guide-cheatsheet-btn"))
            .icon(IconName::Keyboard)
            .variant(if is_cheat {
                ButtonVariant::Primary
            } else {
                ButtonVariant::Secondary
            })
            .on_click(cx.listener(|view, _: &ClickEvent, window, cx| {
                view.toggle_guide_cheat_sheet(window, cx);
            }));
        let status = note.map(|status| {
            div()
                .id("markdown-status")
                .role(Role::Status)
                .aria_label(status.clone())
                .test_support()
                .flex_none()
                .text_size(t.typography.small)
                .text_color(t.colors.muted)
                .child(status)
        });
        div()
            .id("guide-topbar")
            .flex()
            .flex_none()
            .items_center()
            .gap(t.spacing.lg)
            .px(t.spacing.xl)
            .h(t.spacing.header_height)
            .border_b_1()
            .border_color(t.colors.line)
            .bg(t.colors.rail)
            .child(brand_header(t, title))
            .child(self.search_bar(t, has_query, cx))
            .child(div().flex_1())
            .children(status)
            .child(cheat_btn)
    }

    fn search_bar(&self, t: &Theme, has_query: bool, cx: &Context<MarkdownView>) -> Div {
        let match_pill = has_query.then(|| {
            let label = t!("guide-search-count", count = self.cached.total as i64);
            div()
                .id("guide-search-count")
                .role(Role::Status)
                .aria_label(label.clone())
                .test_support()
                .flex_none()
                .px(t.spacing.sm)
                .py(t.spacing.xxs)
                .rounded(t.radii.full)
                .bg(t.colors.selection)
                .font_family(t.typography.mono_font.clone())
                .text_size(t.typography.tiny)
                .text_color(t.colors.accent_text)
                .child(label)
        });
        let clear_btn = has_query.then(|| {
            IconButton::new("guide-search-clear", IconName::X, tr("guide-search-clear")).on_click(
                cx.listener(|view, _: &ClickEvent, window, cx| {
                    view.clear_guide_query(window, cx);
                }),
            )
        });
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .max_w(px(SEARCH_MAX_W))
            .items_center()
            .gap(t.spacing.xs)
            .child(icon(IconName::Search, t.spacing.icon, t.colors.muted))
            .child(div().flex_1().min_w_0().child(TextField::new(
                "guide-search",
                &self.search,
                tr("guide-search-label"),
            )))
            .children(match_pill)
            .children(clear_btn)
    }

    fn toc_rail(&self, t: &Theme, cx: &Context<MarkdownView>) -> impl IntoElement + use<> {
        let has_query = !self.query.trim().is_empty();
        let chapter_buttons = self
            .chapters
            .iter()
            .enumerate()
            .map(|(ix, ch)| self.toc_item(t, ix, ch, has_query, cx));
        let is_cheat = !has_query && self.mode == GuideMode::CheatSheet;
        let cheat_row = div()
            .id("guide-toc-cheatsheet")
            .role(Role::Button)
            .aria_label(tr("guide-toc-cheatsheet"))
            .aria_selected(is_cheat)
            .aria_toggled(if is_cheat {
                Toggled::True
            } else {
                Toggled::False
            })
            .test_support()
            .relative()
            .flex()
            .items_center()
            .gap(t.spacing.sm)
            .px(t.spacing.md)
            .py(t.spacing.sm)
            .rounded(t.radii.md)
            .cursor_pointer()
            .when(is_cheat, |row| {
                row.bg(t.colors.selection)
                    .text_color(t.colors.on_selection)
                    .font_weight(FontWeight::SEMIBOLD)
            })
            .when(!is_cheat, |row| {
                row.text_color(t.colors.muted)
                    .hover(|row| row.bg(t.colors.hover).text_color(t.colors.text))
            })
            .on_click(cx.listener(|view, _: &ClickEvent, window, cx| {
                view.open_guide_cheat_sheet(window, cx);
            }))
            .child(icon(IconName::Keyboard, t.spacing.icon, t.colors.muted))
            .child(div().flex_1().truncate().child(tr("guide-toc-cheatsheet")));
        div()
            .id("guide-toc")
            .role(Role::Region)
            .aria_label(tr("guide-toc-region"))
            .test_support()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(TOC_WIDTH))
            .min_h_0()
            .overflow_y_scroll()
            .p(t.spacing.md)
            .gap(t.spacing.xxs)
            .border_r_1()
            .border_color(t.colors.line)
            .bg(t.colors.rail)
            .child(
                div()
                    .px(t.spacing.md)
                    .py(t.spacing.xs)
                    .text_size(t.typography.tiny)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.colors.muted)
                    .child(tr("guide-toc-heading")),
            )
            .children(chapter_buttons)
            .child(div().h(px(1.)).my(t.spacing.sm).bg(t.colors.line))
            .child(cheat_row)
    }

    fn toc_item(
        &self,
        t: &Theme,
        ix: usize,
        chapter: &Chapter,
        has_query: bool,
        cx: &Context<MarkdownView>,
    ) -> AnyElement {
        let is_active = !has_query && self.mode == GuideMode::Reading && self.active_chapter == ix;
        let matches = self.cached.chapter_counts.get(ix).copied().unwrap_or(0);
        let is_dimmed = has_query && matches == 0;
        let badge = (has_query && matches > 0).then(|| {
            div()
                .id(ElementId::Name(
                    format!("guide-toc-match-{}", chapter.slug).into(),
                ))
                .role(Role::Status)
                .aria_label(matches.to_string())
                .test_support()
                .flex_none()
                .px(t.spacing.xs)
                .rounded(t.radii.full)
                .border_1()
                .border_color(t.colors.line)
                .bg(t.colors.background)
                .font_family(t.typography.mono_font.clone())
                .text_size(t.typography.tiny)
                .text_color(t.colors.accent_text)
                .child(matches.to_string())
        });
        let bar = is_active.then(|| {
            div()
                .absolute()
                .left_0()
                .top(t.spacing.xs)
                .bottom(t.spacing.xs)
                .w(px(ACTIVE_BAR_W))
                .rounded(t.radii.full)
                .bg(t.colors.accent)
        });
        div()
            .id(ElementId::Name(
                format!("guide-toc-{}", chapter.slug).into(),
            ))
            .role(Role::Button)
            .aria_label(chapter.title.clone())
            .aria_selected(is_active)
            .test_support()
            .relative()
            .flex()
            .items_center()
            .gap(t.spacing.sm)
            .px(t.spacing.md)
            .py(t.spacing.xs)
            .rounded(t.radii.md)
            .text_size(t.typography.small)
            .cursor_pointer()
            .when(is_dimmed, |row| row.opacity(DIMMED))
            .when(is_active, |row| {
                row.bg(t.colors.selection)
                    .text_color(t.colors.on_selection)
                    .font_weight(FontWeight::SEMIBOLD)
            })
            .when(!is_active, |row| {
                row.text_color(t.colors.muted)
                    .hover(|row| row.bg(t.colors.hover).text_color(t.colors.text))
            })
            .on_click(cx.listener(move |view, _: &ClickEvent, window, cx| {
                view.select_guide_chapter(ix, window, cx);
            }))
            .children(bar)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(chapter.title.clone()),
            )
            .children(badge)
            .into_any_element()
    }

    fn reading_pane(
        &self,
        t: &Theme,
        markdown_body: AnyElement,
        cx: &Context<MarkdownView>,
    ) -> AnyElement {
        if !self.query.trim().is_empty() {
            return search_view::render(t, &self.query, &self.cached, cx);
        }
        if self.mode == GuideMode::CheatSheet {
            return cheat_sheet_view(t);
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .when(self.active_chapter == 0, |pane| {
                pane.child(quick_start_strip(t))
            })
            .child(markdown_body)
            .into_any_element()
    }
}

fn brand_header(t: &Theme, title: SharedString) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(t.spacing.sm)
        .child(icon(
            IconName::BookOpen,
            t.spacing.icon,
            t.colors.accent_text,
        ))
        .child(
            div()
                .id("viewer-title")
                .aria_label(title.clone())
                .test_support()
                .font_family(t.typography.brand_font.clone())
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
        .children(Kbd::new("guide-title-kbd", "shift-f1"))
}
