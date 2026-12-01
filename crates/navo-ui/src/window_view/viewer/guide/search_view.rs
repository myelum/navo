//! Live cross-chapter search results view with highlighted snippets and cheat-sheet matches.

use std::ops::Range;

use gpui_kit::base::TestSupportExt;
use gpui_kit::{HighlightStyle, Role, StyledText};
use navo_l10n::{t, tr};

use super::cheat_sheet::key_pills;
use super::index::{CheatHit, SearchHit, SearchResult};
use crate::prelude::*;
use crate::primitives::Button;
use crate::tokens::Theme;
use crate::window_view::viewer::markdown::MarkdownView;

/// Renders live cross-chapter search results or a calm empty state with clear button.
pub(super) fn render(
    t: &Theme,
    query: &str,
    result: &SearchResult,
    cx: &Context<MarkdownView>,
) -> AnyElement {
    if result.total == 0 {
        return empty_search(t, cx);
    }
    let summary = t!(
        "guide-search-summary",
        count = result.total as i64,
        query = query.trim()
    );
    let hits = result
        .hits
        .iter()
        .enumerate()
        .map(|(ix, hit)| search_hit_card(t, ix, hit, cx));
    let cheat_hits = result
        .cheat_hits
        .iter()
        .enumerate()
        .map(|(ix, hit)| cheat_hit_card(t, ix, hit));
    div()
        .id("guide-search-results")
        .role(Role::Region)
        .aria_label(summary.clone())
        .test_support()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .overflow_y_scroll()
        .p(t.spacing.xxl)
        .gap(t.spacing.md)
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .p(t.spacing.md)
                .rounded(t.radii.card)
                .border_1()
                .border_color(t.surfaces.card_edge)
                .bg(t.surfaces.card)
                .text_size(t.typography.small)
                .text_color(t.colors.muted)
                .child(summary),
        )
        .children(hits)
        .children(cheat_hits)
        .into_any_element()
}

fn highlighted_text(t: &Theme, text: String, ranges: &[Range<usize>]) -> AnyElement {
    if ranges.is_empty() {
        return div().child(text).into_any_element();
    }
    let style = HighlightStyle {
        color: Some(t.colors.accent_text),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..HighlightStyle::default()
    };
    let runs: Vec<_> = ranges.iter().cloned().map(|r| (r, style)).collect();
    StyledText::new(text)
        .with_highlights(runs)
        .into_any_element()
}

fn search_hit_card(
    t: &Theme,
    ix: usize,
    hit: &SearchHit,
    cx: &Context<MarkdownView>,
) -> AnyElement {
    let chapter_ix = hit.chapter_ix;
    let block_ix = hit.block_ix;
    div()
        .id(ElementId::Name(format!("guide-search-hit-{ix}").into()))
        .role(Role::Button)
        .aria_label(hit.snippet.clone())
        .test_support()
        .flex()
        .flex_col()
        .gap(t.spacing.xxs)
        .p(t.spacing.md)
        .rounded(t.radii.md)
        .border_1()
        .border_color(t.surfaces.card_edge)
        .bg(t.surfaces.card)
        .cursor_pointer()
        .hover(|card| card.bg(t.colors.hover))
        .on_click(cx.listener(move |view, _: &ClickEvent, window, cx| {
            view.jump_to_guide_hit(chapter_ix, block_ix, window, cx);
        }))
        .child(
            div()
                .text_size(t.typography.tiny)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.colors.accent_text)
                .child(hit.chapter_title.clone()),
        )
        .child(
            div()
                .text_size(t.typography.small)
                .text_color(t.colors.text)
                .child(highlighted_text(t, hit.snippet.clone(), &hit.match_ranges)),
        )
        .into_any_element()
}

fn cheat_hit_card(t: &Theme, ix: usize, hit: &CheatHit) -> AnyElement {
    let prefix = format!("guide-search-cheat-{ix}");
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(t.spacing.lg)
        .p(t.spacing.md)
        .rounded(t.radii.md)
        .border_1()
        .border_color(t.surfaces.card_edge)
        .bg(t.surfaces.card)
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(t.spacing.xxs)
                .child(highlighted_text(t, hit.action.clone(), &hit.match_ranges))
                .child(
                    div()
                        .text_size(t.typography.tiny)
                        .text_color(t.colors.muted)
                        .child(hit.group_title.clone()),
                ),
        )
        .child(key_pills(t, &prefix, hit.keys))
        .into_any_element()
}

fn empty_search(t: &Theme, cx: &Context<MarkdownView>) -> AnyElement {
    let clear = Button::new("guide-search-empty-clear", tr("guide-search-clear")).on_click(
        cx.listener(|view, _: &ClickEvent, window, cx| view.clear_guide_query(window, cx)),
    );
    div()
        .id("guide-search-empty")
        .role(Role::Status)
        .aria_label(tr("guide-search-empty-title"))
        .test_support()
        .flex()
        .flex_col()
        .flex_1()
        .items_center()
        .justify_center()
        .gap(t.spacing.sm)
        .p(t.spacing.xxl)
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.colors.text)
                .child(tr("guide-search-empty-title")),
        )
        .child(
            div()
                .text_size(t.typography.small)
                .text_color(t.colors.muted)
                .child(tr("guide-search-empty-body")),
        )
        .child(clear)
        .into_any_element()
}
