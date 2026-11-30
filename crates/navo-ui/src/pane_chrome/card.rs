use gpui_kit::base::{ObservedElement, TestSupportExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    AnyElement, App, BoxShadow, Div, ElementId, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Role, SharedString, Stateful, StatefulInteractiveElement, Styled, div, px,
    transparent_black,
};

use crate::primitives::{IconName, Tooltip, icon};
use crate::tokens::{self, Theme};

const HEADER_HEIGHT: f32 = 42.;
const TARGET_ARROW: f32 = 11.;
const STATE_CARD_MAX_WIDTH: f32 = 360.;
const STATE_ICON: f32 = 34.;

/// Content for a calm centered empty, filtered, or error state card inside a pane.
pub struct StateCard {
    pub card_id: ElementId,
    pub icon: IconName,
    pub is_error: bool,
    pub title: SharedString,
    pub subtitle: SharedString,
    pub action: Option<AnyElement>,
}

/// Builds the centred empty, no-match or error message of a pane.
#[must_use]
pub fn state_card(t: &Theme, card: StateCard) -> AnyElement {
    let glyph_color = if card.is_error {
        t.colors.mark
    } else {
        t.colors.faint
    };
    let card_box = div()
        .id(card.card_id)
        .test_support()
        .flex()
        .flex_col()
        .items_center()
        .gap(t.spacing.sm)
        .max_w(px(STATE_CARD_MAX_WIDTH))
        .p(t.spacing.xxl)
        .child(icon(card.icon, px(STATE_ICON), glyph_color))
        .child(
            div()
                .pt(t.spacing.xs)
                .font_family(t.typography.brand_font.clone())
                .text_size(t.typography.body + px(1.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.colors.text)
                .text_center()
                .child(card.title),
        )
        .child(
            div()
                .text_size(t.typography.small)
                .text_color(t.colors.muted)
                .text_center()
                .child(card.subtitle),
        )
        .when_some(card.action, |d, action| {
            d.child(div().pt(t.spacing.sm).child(action))
        });
    div()
        .flex()
        .flex_1()
        .size_full()
        .items_center()
        .justify_center()
        .p(t.spacing.xxl)
        .child(card_box)
        .into_any_element()
}

#[must_use]
pub fn card_shadow(t: &Theme, is_active: bool) -> Vec<BoxShadow> {
    if is_active {
        t.shadows.card_active.clone()
    } else {
        t.shadows.card.clone()
    }
}

/// A pane's surface: the focused one is lit and carries an accent line along its top edge.
pub fn pane_card(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    is_active: bool,
    cx: &App,
) -> ObservedElement<Stateful<Div>> {
    let t = tokens::current(cx);
    let (ground, edge) = if is_active {
        (t.panes.active, t.panes.edge)
    } else {
        (t.panes.idle, transparent_black())
    };
    div()
        .id(id)
        .role(Role::Group)
        .aria_label(label.into())
        .aria_selected(is_active)
        .test_support()
        .flex()
        .flex_col()
        .size_full()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .rounded(t.radii.pane)
        .bg(ground)
        .border_t_2()
        .border_color(edge)
}

#[must_use]
pub fn card_header(t: &Theme) -> Div {
    div()
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .gap(t.spacing.sm)
        .h(px(HEADER_HEIGHT))
        .px(t.spacing.md)
        .rounded_t(t.radii.card)
}

/// What a pane's header says about its place in the layout.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PaneMarks {
    /// The pane's key number, shown once there are three panes or more.
    pub number: Option<usize>,
    /// F5 and F6 send files here.
    pub is_target: bool,
}

impl PaneMarks {
    #[must_use]
    pub fn new(shown: usize, number: usize, is_target: bool) -> Self {
        Self {
            number: (shown >= 3).then_some(number),
            is_target: shown >= 2 && is_target,
        }
    }
}

/// The pane's key number, in a small box.
pub fn number_badge(t: &Theme, id: u64, number: usize) -> impl IntoElement {
    div()
        .id(("pane-number", id))
        .test_support()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(t.spacing.icon + t.spacing.xxs)
        .rounded(t.radii.sm)
        .border_1()
        .border_color(t.colors.line)
        .font_family(t.typography.numbers_font.clone())
        .text_size(t.typography.tiny)
        .line_height(t.spacing.icon)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.colors.muted)
        .child(number.to_string())
}

/// The copy and move keys of the file list as `F5/F6`, or `None` when neither has a key.
#[must_use]
pub fn target_keys(cx: &App) -> Option<String> {
    let keymap = crate::commands::active(cx);
    let (copy, mv) = (
        keymap.shown_in("files.copy", "FileList"),
        keymap.shown_in("files.move", "FileList"),
    );
    match (copy, mv) {
        (Some(copy), Some(mv)) => Some(format!("{copy}/{mv}")),
        (one, other) => one.or(other),
    }
}

/// The "Target" pill on the pane that copy and move send files to.
#[must_use]
pub fn target_pill(t: &Theme, id: u64, cx: &App) -> AnyElement {
    let tip: Option<SharedString> =
        target_keys(cx).map(|keys| navo_l10n::t!("pane-target-here", keys = keys).into());
    div()
        .id(("pane-tag-target", id))
        .test_support()
        .flex()
        .flex_none()
        .items_center()
        .gap(t.spacing.xs)
        .h(t.spacing.icon + t.spacing.xxs)
        .px(t.spacing.md)
        .rounded_full()
        .border_1()
        .border_color(t.panes.cursor_edge)
        .text_size(t.typography.tiny)
        .line_height(t.spacing.icon)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.colors.accent_text)
        .when_some(tip, |d, tip| {
            d.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        })
        .child(icon(
            IconName::ArrowRight,
            px(TARGET_ARROW),
            t.colors.accent_text,
        ))
        .child(navo_l10n::tr("pane-target-here-plain"))
        .into_any_element()
}
