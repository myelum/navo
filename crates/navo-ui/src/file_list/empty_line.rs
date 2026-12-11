//! The file list's calm centered card for a finished listing with no rows: empty folder or filter.

use std::rc::Rc;

use gpui_kit::base::TestSupportExt;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    App, Corners, FontWeight, InteractiveElement, ParentElement, Role, StatefulInteractiveElement,
    Styled, Window, div, px,
};
use navo_l10n::t;

use crate::chrome_texture::{ChromeLayerSpec, ChromeSurface, chrome_layer};
use crate::pane_chrome::{StateCard, state_card};
use crate::primitives::{Button, ButtonVariant, IconName, icon};
use crate::tokens::Theme;
use crate::{AnyElement, Div, IntoElement};

const EMPTY_CARD_MAX_WIDTH: f32 = 360.;
const EMPTY_BANNER_HEIGHT: f32 = 64.;
const EMPTY_BANNER_ICON: f32 = 24.;

pub(super) type ClearHandler = Rc<dyn Fn(&mut Window, &mut App)>;

/// Builds the centered state card: filter-no-match with clear action, or empty-folder card.
/// Only a true empty folder (`is_empty_folder`) may paint the clipped decorative texture banner.
pub(super) fn empty_line(
    t: &Theme,
    is_filtered: bool,
    is_empty_folder: bool,
    on_clear: Option<ClearHandler>,
    window: &Window,
    cx: &mut App,
) -> impl IntoElement + Styled {
    let (status_label, content) = if is_filtered {
        let button = Button::new("list-empty-clear-filter", t!("pane-empty-clear-filter"))
            .variant(ButtonVariant::Primary)
            .when_some(on_clear, |button, clear| {
                button.on_click(move |_, window, cx| clear(window, cx))
            })
            .into_any_element();
        let card = state_card(
            t,
            StateCard {
                card_id: "list-empty-card".into(),
                icon: IconName::Search,
                is_error: false,
                title: t!("pane-empty-filter-title").into(),
                subtitle: t!("pane-empty-filter-hint").into(),
                action: Some(button),
            },
        );
        (t!("pane-empty-filter"), card)
    } else {
        let texture = is_empty_folder
            .then(|| {
                chrome_layer(
                    ChromeLayerSpec {
                        surface: ChromeSurface::EmptyFolderBanner,
                        base_fill: t.surfaces.card,
                        corners: Corners::all(t.radii.md),
                    },
                    window,
                    cx,
                )
            })
            .flatten();
        let card = match texture {
            Some(layer) => empty_folder_banner_card(t, layer),
            None => state_card(
                t,
                StateCard {
                    card_id: "list-empty-card".into(),
                    icon: IconName::FolderOpen,
                    is_error: false,
                    title: t!("pane-empty-folder").into(),
                    subtitle: t!("pane-empty-folder-hint").into(),
                    action: None,
                },
            ),
        };
        (t!("pane-empty-folder"), card)
    };
    div()
        .id("list-empty")
        .role(Role::Status)
        .aria_label(status_label)
        .test_support()
        .flex()
        .flex_1()
        .size_full()
        .child(content)
}

/// Renders the true empty-folder card with a corner-clipped decorative texture banner and
/// opaque local scrims behind the icon badge and text labels.
fn empty_folder_banner_card(t: &Theme, texture: AnyElement) -> AnyElement {
    let badge = div()
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .p(t.spacing.sm)
        .rounded(t.radii.md)
        .bg(t.surfaces.card)
        .border_1()
        .border_color(t.surfaces.card_edge)
        .child(icon(
            IconName::FolderOpen,
            px(EMPTY_BANNER_ICON),
            t.colors.accent_text,
        ));
    let banner = div()
        .id("list-empty-banner")
        .test_support()
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .w_full()
        .h(px(EMPTY_BANNER_HEIGHT))
        .rounded(t.radii.md)
        .overflow_hidden()
        .child(texture)
        .child(badge);
    let body = div()
        .flex()
        .flex_col()
        .items_center()
        .gap(t.spacing.xs)
        .px(t.spacing.xl)
        .pt(t.spacing.md)
        .pb(t.spacing.xl)
        .child(
            div()
                .font_family(t.typography.brand_font.clone())
                .text_size(t.typography.body + px(1.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.colors.text)
                .text_center()
                .child(t!("pane-empty-folder")),
        )
        .child(
            div()
                .text_size(t.typography.small)
                .text_color(t.colors.muted)
                .text_center()
                .child(t!("pane-empty-folder-hint")),
        );
    let card_box = div()
        .id("list-empty-card")
        .test_support()
        .flex()
        .flex_col()
        .w_full()
        .max_w(px(EMPTY_CARD_MAX_WIDTH))
        .p(t.spacing.sm)
        .rounded(t.radii.card)
        .bg(t.surfaces.card)
        .border_1()
        .border_color(t.surfaces.card_edge)
        .overflow_hidden()
        .child(banner)
        .child(body);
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

/// Lays the optional `note` over the list `area` so the area keeps its drop target and its space.
pub(super) fn over(area: Div, note: Option<impl IntoElement + Styled>) -> AnyElement {
    let Some(note) = note else {
        return area.into_any_element();
    };
    div()
        .relative()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .child(area)
        .child(note.absolute().inset_0())
        .into_any_element()
}
