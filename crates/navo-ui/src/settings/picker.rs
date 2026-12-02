//! Narrow-layout page picker (< 640 px): replaces the left nav sidebar with a compact
//! dropdown showing the active page, its count badge, and all pages in nav order.

use std::rc::Rc;

use gpui_kit::base::TestSupportExt;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{Anchor, AnyElement, ClickEvent, Entity, Role, Window, anchored, deferred, point};

use super::fields::{FIELDS, Section};
use super::row_state;
use super::stops;
use super::view::{DIMMED, Look, section_label};
use super::{EditValue, SheetEvent, ValueFlip};
use crate::prelude::*;
use crate::primitives::popup_menu::{
    self, ChooseHandler, Keys, PopupMenu, choose, toggle, wire_anchor, wire_keys,
};
use crate::primitives::{IconName, icon};
use crate::tokens::Theme;

const TRIGGER_HEIGHT: f32 = 32.;
const ROW_HEIGHT: f32 = 30.;
const MENU_MIN_WIDTH: f32 = 220.;
const MENU_GAP: f32 = 4.;
const WINDOW_MARGIN: f32 = 8.;

struct PageEntry {
    page: Section,
    count: Option<usize>,
    changed_dot: bool,
    event: Option<SheetEvent>,
}

/// Keyed popup menu state for the narrow Settings page picker.
pub(super) fn state(window: &mut Window, cx: &mut App) -> Entity<PopupMenu> {
    popup_menu::popup_state("settings-page-picker", window, cx)
}

fn changed_in(look: &Look, page: Section) -> usize {
    FIELDS
        .iter()
        .filter(|spec| spec.section == page && look.values.is_changed(spec.field))
        .count()
}

fn page_count(look: &Look, page: Section) -> (Option<usize>, bool) {
    if !look.filter.is_empty() {
        return (
            Some(look.filter.count_in(page)),
            look.filter.is_changed_only(),
        );
    }
    let changed = changed_in(look, page);
    ((changed > 0).then_some(changed), true)
}

fn entries(look: &Look) -> Vec<PageEntry> {
    Section::ALL
        .into_iter()
        .filter(|page| *page != Section::Terminal || look.values.terminal_module_on())
        .map(|page| {
            let (count, changed_dot) = page_count(look, page);
            PageEntry {
                page,
                count,
                changed_dot,
                event: look.filter.first_in(page).map(SheetEvent::Select),
            }
        })
        .collect()
}

fn select_current(state: &Entity<PopupMenu>, at: usize, count: usize, cx: &mut App) {
    let picked = at.min(count.saturating_sub(1));
    state.update(cx, |menu, cx| {
        menu.selected = picked;
        cx.notify();
    });
}

fn open_at(
    state: &Entity<PopupMenu>,
    (at, count): (usize, usize),
    window: &mut Window,
    cx: &mut App,
) {
    if state.read(cx).is_open {
        return;
    }
    popup_menu::open(state, window, cx);
    select_current(state, at, count, cx);
}

fn toggle_at(
    state: &Entity<PopupMenu>,
    (at, count): (usize, usize),
    event: &ClickEvent,
    window: &mut Window,
    cx: &mut App,
) {
    toggle(state, event, window, cx);
    if state.read(cx).is_open {
        select_current(state, at, count, cx);
    }
}

fn count_badge(
    t: &Theme,
    id: Option<&'static str>,
    count: usize,
    (is_highlighted, changed_dot): (bool, bool),
) -> AnyElement {
    let text = count.to_string();
    let base = div()
        .flex_none()
        .text_size(t.typography.tiny)
        .text_color(if is_highlighted {
            t.colors.on_selection
        } else {
            t.colors.muted
        })
        .child(text.clone());
    let label = match id {
        Some(id) => base
            .id(id)
            .role(Role::Label)
            .aria_label(text)
            .test_support()
            .into_any_element(),
        None => base.into_any_element(),
    };
    if !changed_dot || count == 0 {
        return label;
    }
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(t.spacing.xs)
        .child(row_state::dot(t))
        .child(label)
        .into_any_element()
}

/// Renders the compact narrow-mode page picker bar above the settings list.
pub(super) fn picker(
    look: &Look,
    current: Option<Section>,
    menu_state: &Entity<PopupMenu>,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let t = look.theme;
    let shown = current.unwrap_or(Section::Keyboard);
    let pages = entries(look);
    let current_index = pages
        .iter()
        .position(|entry| entry.page == shown)
        .unwrap_or(0);
    let is_open = menu_state.read(cx).is_open;
    let is_focused = menu_state.read(cx).anchor().is_focused(window);
    let (count, changed_dot) = page_count(look, shown);
    let label = section_label(shown);
    let border = if is_open {
        t.colors.accent
    } else {
        t.colors.line
    };
    let hover = t.colors.hover;
    let toggled = menu_state.clone();
    let open_edit = menu_state.clone();
    let open_flip = menu_state.clone();
    let count_len = pages.len();
    let trigger = div()
        .id("settings-page-picker")
        .role(Role::Button)
        .aria_label(label.clone())
        .aria_expanded(is_open)
        .test_support();
    let trigger = wire_anchor(trigger, (menu_state, t.colors.accent), cx)
        .flex()
        .items_center()
        .gap(t.spacing.md)
        .w_full()
        .h(px(TRIGGER_HEIGHT))
        .px(t.spacing.lg)
        .rounded(t.radii.md)
        .border_1()
        .border_color(border)
        .bg(t.surfaces.field)
        .text_size(t.typography.small)
        .text_color(t.colors.text)
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .hover(move |d| d.bg(hover))
        .on_click(move |event, window, cx| {
            cx.stop_propagation();
            toggle_at(&toggled, (current_index, count_len), event, window, cx);
        })
        .on_action(move |_: &EditValue, window, cx| {
            open_at(&open_edit, (current_index, count_len), window, cx);
        })
        .on_action(move |_: &ValueFlip, window, cx| {
            open_at(&open_flip, (current_index, count_len), window, cx);
        })
        .child(icon(shown.icon(), t.spacing.icon, t.colors.accent_text))
        .child(div().flex_1().min_w_0().truncate().child(label))
        .children(count.map(|n| {
            count_badge(
                t,
                Some("settings-page-picker-count"),
                n,
                (false, changed_dot),
            )
        }))
        .child(icon(IconName::ChevronDown, t.spacing.icon, t.colors.muted));

    let ring = stops::ring(t, "settings-stop-picker", is_focused, trigger);
    let menu = is_open.then(|| menu_popup(look, &pages, current_index, menu_state, cx));
    div()
        .relative()
        .flex_none()
        .px(t.spacing.md)
        .pt(t.spacing.sm)
        .pb(t.spacing.xs)
        .border_b_1()
        .border_color(t.surfaces.card_edge)
        .child(ring)
        .children(menu)
        .into_any_element()
}

fn menu_popup(
    look: &Look,
    pages: &[PageEntry],
    current_index: usize,
    state: &Entity<PopupMenu>,
    cx: &App,
) -> AnyElement {
    let t = look.theme;
    let events: Vec<Option<SheetEvent>> = pages.iter().map(|entry| entry.event.clone()).collect();
    let send = look.send.clone();
    let on_choose: ChooseHandler = Rc::new(move |index, window, cx| {
        if let (Some(send), Some(Some(event))) = (&send, events.get(index)) {
            send(event, window, cx);
        }
    });
    let selected = state.read(cx).selected;
    let rows: Vec<AnyElement> = pages
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            option_row(
                t,
                entry,
                (index, index == selected, index == current_index),
                state,
                &on_choose,
            )
        })
        .collect();
    let keys = Keys {
        state: state.clone(),
        count: pages.len(),
        on_choose,
    };
    let c = &t.colors;
    let panel = wire_keys(div().id("settings-page-picker-menu"), keys, cx)
        .role(Role::Menu)
        .aria_label(navo_l10n::tr("settings-pages"))
        .occlude()
        .flex()
        .flex_col()
        .min_w(px(MENU_MIN_WIDTH))
        .p(t.spacing.xs)
        .rounded(t.radii.md)
        .border_1()
        .border_color(c.line)
        .bg(c.surface)
        .shadow(t.shadows.menu.clone())
        .text_color(c.text)
        .text_size(t.typography.small)
        .children(rows);
    let placed = deferred(
        anchored()
            .anchor(Anchor::TopLeft)
            .offset(point(px(0.), px(MENU_GAP)))
            .snap_to_window_with_margin(px(WINDOW_MARGIN))
            .child(panel),
    )
    .with_priority(1);
    div()
        .absolute()
        .top_full()
        .left(t.spacing.md)
        .child(placed)
        .into_any_element()
}

fn option_row(
    base: &Theme,
    entry: &PageEntry,
    (index, is_highlighted, is_current): (usize, bool, bool),
    state: &Entity<PopupMenu>,
    on_choose: &ChooseHandler,
) -> AnyElement {
    let themed = base.selected_content(is_highlighted);
    let t = &themed;
    let is_dimmed = entry.count.map_or_else(
        || entry.event.is_none(),
        |count| count == 0 && entry.event.is_none(),
    );
    let hover = if is_highlighted && t.is_contrast {
        t.colors.selection
    } else {
        t.colors.hover
    };
    let icon_color = if is_highlighted && t.is_contrast {
        t.colors.on_selection
    } else if is_current {
        t.colors.accent_text
    } else {
        t.colors.muted
    };
    let check_color = if is_highlighted && t.is_contrast {
        t.colors.on_selection
    } else {
        t.colors.accent
    };
    let label = section_label(entry.page);
    let state = state.clone();
    let on_choose = on_choose.clone();
    let is_enabled = entry.event.is_some();
    div()
        .id(("settings-page-option", index))
        .role(Role::MenuItem)
        .aria_label(label.clone())
        .aria_selected(is_highlighted)
        .test_support()
        .flex()
        .items_center()
        .gap(t.spacing.md)
        .h(px(ROW_HEIGHT))
        .px(t.spacing.md)
        .rounded(t.radii.sm)
        .when(is_dimmed, |d| d.opacity(DIMMED))
        .when(is_highlighted, |d| {
            d.bg(t.colors.selection).text_color(t.colors.on_selection)
        })
        .when(is_enabled, |d| {
            d.cursor_pointer()
                .hover(move |d| d.bg(hover))
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    choose(&state, (index, &on_choose), window, cx);
                })
        })
        .child(icon(entry.page.icon(), t.spacing.icon, icon_color))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .whitespace_nowrap()
                .child(label),
        )
        .children(
            entry
                .count
                .map(|n| count_badge(t, None, n, (is_highlighted, entry.changed_dot))),
        )
        .when(is_current, |d| {
            d.child(icon(IconName::Check, t.spacing.icon, check_color))
        })
        .into_any_element()
}
