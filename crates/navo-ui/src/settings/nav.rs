//! The Settings nav: pages in clusters, each page's Ctrl+digit while Ctrl is held.

use gpui_kit::Role;
use gpui_kit::base::TestSupportExt;

use super::SheetEvent;
use super::fields::Section;
use super::row_state;
use super::steps::digit_of;
use super::view::{DIMMED, Look, section_label, send_on_click};
use crate::prelude::*;
use crate::primitives::{Kbd, icon};

/// Nav width in px (README `SET_NAV_W`).
pub(super) const NAV_WIDTH: f32 = 200.;
const NAV_ITEM: f32 = 30.;
const MARKER: (f32, f32) = (3., 14.);
/// The nav draws a divider after these pages: the end of each cluster.
const CLUSTER_ENDS: [Section; 3] = [Section::CopyDelete, Section::TrayClipboard, Section::About];

struct NavItem {
    index: usize,
    page: Section,
    is_on: bool,
    count: Option<usize>,
    changed_dot: bool,
    event: Option<SheetEvent>,
}

/// What the nav needs besides the look: the shown page (`None` while the shortcut list
/// has focus, which belongs to Keyboard) and whether Ctrl is held.
pub(super) struct NavState {
    current: Option<Section>,
    shows_digits: bool,
}

impl NavState {
    /// The nav state for the shown page; the digits show while Ctrl is held.
    pub(super) fn new(current: Option<Section>, window: &Window) -> Self {
        Self {
            current,
            shows_digits: window.modifiers().control,
        }
    }
}

fn count_label(
    t: &crate::tokens::Theme,
    index: usize,
    count: usize,
    is_on: bool,
    changed_dot: bool,
) -> AnyElement {
    let text = count.to_string();
    let badge = div()
        .id(("settings-section-count", index))
        .role(Role::Label)
        .aria_label(text.clone())
        .test_support()
        .flex_none()
        .text_size(t.typography.tiny)
        .text_color(if is_on {
            t.colors.on_selection
        } else {
            t.colors.muted
        })
        .child(text);
    if !changed_dot || count == 0 {
        return badge.into_any_element();
    }
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(t.spacing.xs)
        .child(
            row_state::dot(t)
                .id(("settings-section-dot", index))
                .role(Role::Note)
                .aria_label("Changed")
                .test_support(),
        )
        .child(badge)
        .into_any_element()
}

fn nav_item(look: &Look, item: NavItem, shows_digits: bool) -> AnyElement {
    let theme = look.theme.selected_content(item.is_on);
    let t = &theme;
    let marker = div()
        .absolute()
        .left_0()
        .top((px(NAV_ITEM) - px(MARKER.1)) / 2.)
        .w(px(MARKER.0))
        .h(px(MARKER.1))
        .rounded(t.radii.full)
        .bg(t.colors.accent);
    let tint = if item.is_on {
        t.colors.accent_text
    } else {
        t.colors.muted
    };
    let is_dimmed = item
        .count
        .map_or_else(|| item.event.is_none(), |count| count == 0);
    let digit = digit_of(item.page);
    let cap = digit.and_then(|digit| {
        Kbd::new(("settings-digit", item.index), &digit.to_string())
            .filter(|_| shows_digits && item.event.is_some())
    });
    let count_badge = item
        .count
        .map(|count| count_label(t, item.index, count, item.is_on, item.changed_dot));
    let element = div()
        .id(("settings-section", item.index))
        .role(Role::Tab)
        .aria_label(section_label(item.page))
        .aria_selected(item.is_on)
        .when_some(digit, |element, digit| {
            element.aria_keyshortcuts(format!("Control+{digit}"))
        })
        .test_support()
        .relative()
        .flex()
        .items_center()
        .gap(t.spacing.md)
        .h(px(NAV_ITEM))
        .px(t.spacing.lg)
        .rounded(t.radii.md)
        .whitespace_nowrap()
        .when(is_dimmed, |element| element.opacity(DIMMED))
        .when(item.event.is_some(), |element| {
            element
                .cursor_pointer()
                .hover(|element| element.bg(t.colors.hover))
        })
        .when(item.is_on, |element| {
            element
                .bg(t.colors.selection)
                .text_color(t.colors.on_selection)
                .font_weight(FontWeight::SEMIBOLD)
                .child(marker)
        })
        .child(icon(item.page.icon(), t.spacing.icon, tint))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(section_label(item.page)),
        )
        .children(count_badge)
        .children(cap);
    match item.event {
        Some(event) => send_on_click(element, look.send.as_ref(), event).into_any_element(),
        None => element.into_any_element(),
    }
}

fn divider(look: &Look) -> AnyElement {
    let t = look.theme;
    div()
        .flex_none()
        .h(px(1.))
        .mx(t.spacing.md)
        .my(t.spacing.sm)
        .bg(t.colors.line)
        .into_any_element()
}

/// Builds the nav column: the pages in nav order with cluster dividers.
pub(super) fn nav(look: &Look, state: &NavState) -> impl IntoElement + use<> {
    let t = look.theme;
    let shown = state.current.unwrap_or(Section::Keyboard);
    let has_find = !look.filter.is_empty();
    let is_changed_only = look.filter.is_changed_only();
    let mut items = Vec::new();
    for (index, page) in Section::ALL.into_iter().enumerate() {
        if page == Section::Terminal && !look.values.terminal_module_on() {
            continue;
        }
        let item = NavItem {
            index,
            page,
            is_on: shown == page,
            count: has_find.then(|| look.filter.count_in(page)),
            changed_dot: is_changed_only,
            event: look.filter.first_in(page).map(SheetEvent::Select),
        };
        items.push(nav_item(look, item, state.shows_digits));
        if CLUSTER_ENDS.contains(&page) {
            items.push(divider(look));
        }
    }
    div()
        .id("settings-nav")
        .role(Role::TabList)
        .aria_label("Pages")
        .test_support()
        .flex()
        .flex_col()
        .flex_none()
        .gap(t.spacing.xxs)
        .w(px(NAV_WIDTH))
        .p(t.spacing.md)
        .border_r_1()
        .border_color(t.surfaces.card_edge)
        .children(items)
}
