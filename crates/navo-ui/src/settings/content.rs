//! Standalone Settings content: title row, body and page-specific key-hint footer.

use gpui_kit::base::TestSupportExt;
use gpui_kit::{FocusHandle, RenderOnce, Role, Toggled};

use super::inspector::Layout;
use super::stops::{self, BackStep};
use super::{
    CONTEXT, CloseSettings, EditValue, FindSetting, Handler, NextStop, PreviousStop, SettingsBody,
    SheetEvent, UndoChange, ValueFlip, dismiss_menus, dropdown, row_state, section_of, send,
};
use crate::prelude::*;
use crate::primitives::Kbd;
use crate::primitives::popup_menu::{self, PopupMenu};
use crate::tokens;

struct ContentHint {
    keys: &'static [&'static str],
    label: SharedString,
}

/// The Settings header row, body and key-hint footer.
#[derive(IntoElement)]
pub struct SettingsContent {
    body: SettingsBody,
    hints: Vec<ContentHint>,
}

/// Builds the Settings header row, `body` and the key hints that fit the shown page.
pub fn content(body: SettingsBody) -> SettingsContent {
    let hints = hints_for(&body);
    SettingsContent { body, hints }
}

fn hints_for(body: &SettingsBody) -> Vec<ContentHint> {
    let hint = |keys, id| ContentHint {
        keys,
        label: navo_l10n::tr(id).into(),
    };
    if body.shortcuts.is_some() {
        return vec![
            hint(&["↑", "↓"], "settings-hint-move"),
            hint(&["enter"], "settings-hint-record"),
            hint(&["ctrl-r"], "settings-hint-reset"),
            hint(&["ctrl-tab"], "settings-hint-page"),
        ];
    }
    let mut hints = vec![
        hint(&["↑", "↓"], "settings-hint-move"),
        hint(&["←", "→"], "settings-hint-change"),
        hint(&["ctrl-tab"], "settings-hint-page"),
        hint(&["f3"], "settings-hint-toml-line"),
    ];
    if body.reset_event().is_some() {
        hints.push(hint(&["f8"], "settings-hint-reset"));
    }
    hints.push(hint(&["ctrl-z"], "settings-hint-undo"));
    hints.push(hint(&["ctrl-f"], "settings-hint-find"));
    hints
}

impl RenderOnce for SettingsContent {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens::current(cx).clone();
        let layout = self.body.layout_for(window);
        let handles = stops::Handles::collect(&self.body, window, cx);
        let all_stops = stops::Stops::collect(&self.body, layout, &handles, cx);
        let picker_menu = handles.picker.clone();
        let header_title = header_row(&t, &self.body, handles.changed.clone(), window);
        self.body.handles = Some(handles);
        let section = section_of(self.body.row);
        let filter = self.body.effective_filter();
        let menus: Vec<gpui_kit::Entity<PopupMenu>> =
            dropdown::visible_menus(&filter, section, self.body.shortcuts.is_some(), window, cx)
                .into_iter()
                .map(|(_, menu)| menu)
                .chain(std::iter::once(picker_menu.clone()))
                .collect();
        let next_stops = all_stops.clone();
        let prev_stops = all_stops;
        let next_event = self.body.section_event(true);
        let prev_event = self.body.section_event(false);
        let next_send = self.body.on_event.clone();
        let prev_send = self.body.on_event.clone();
        let next_menus = menus.clone();
        let prev_menus = menus;
        let prev_picker = picker_menu.clone();

        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(t.spacing.lg)
            .min_w_0()
            .py(t.spacing.md)
            .px(t.spacing.xl)
            .border_b_1()
            .border_color(t.surfaces.card_edge)
            .child(header_title);
        let body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .child(self.body);
        div()
            .id("settings-content")
            .role(Role::Group)
            .aria_label(navo_l10n::tr("settings-title"))
            .test_support()
            .on_action(move |_: &NextStop, window, cx| {
                if popup_menu::dismiss(&picker_menu, cx).is_some() {
                    next_stops.step_from_picker(true, window, cx);
                } else if !next_stops.step_forward(window, cx) {
                    dismiss_menus(&next_menus, cx);
                    send(next_send.as_ref(), next_event.clone(), window, cx);
                }
            })
            .on_action(move |_: &PreviousStop, window, cx| {
                if popup_menu::dismiss(&prev_picker, cx).is_some() {
                    prev_stops.step_from_picker(false, window, cx);
                } else if matches!(prev_stops.step_backward(window, cx), BackStep::PreviousPage) {
                    dismiss_menus(&prev_menus, cx);
                    send(prev_send.as_ref(), prev_event.clone(), window, cx);
                }
            })
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .text_color(t.colors.text)
            .child(header)
            .child(body)
            .child(footer_strip(&t, self.hints, layout == Layout::Narrow))
    }
}

fn footer_strip(t: &tokens::Theme, hints: Vec<ContentHint>, is_narrow: bool) -> impl IntoElement {
    let chips = hints.into_iter().enumerate().map(|(index, entry)| {
        let keys: Vec<Kbd> = entry
            .keys
            .iter()
            .enumerate()
            .filter_map(|(at, key)| Kbd::new(("key", at), key))
            .collect();
        div()
            .id(("settings-hint", index))
            .role(Role::Label)
            .aria_label(entry.label.clone())
            .test_support()
            .flex()
            .flex_none()
            .items_center()
            .gap(t.spacing.xs)
            .children(keys)
            .child(entry.label)
    });
    div()
        .id("settings-hints")
        .test_support()
        .flex()
        .flex_wrap()
        .flex_none()
        .min_w_0()
        .items_center()
        .gap_x(if is_narrow {
            t.spacing.lg
        } else {
            t.spacing.xl
        })
        .gap_y(t.spacing.xs)
        .px(t.spacing.xl)
        .py(t.spacing.sm)
        .border_t_1()
        .border_color(t.surfaces.card_edge)
        .bg(t.surfaces.field)
        .text_color(t.colors.muted)
        .text_size(t.typography.small)
        .whitespace_nowrap()
        .children(chips)
}

fn changed_chip(
    t: &tokens::Theme,
    count: usize,
    is_active: bool,
    handler: Option<&Handler>,
    focus: FocusHandle,
    window: &Window,
) -> AnyElement {
    let mut args = navo_l10n::FluentArgs::new();
    args.set("count", count as i64);
    let label: SharedString = navo_l10n::tr_args("settings-changed-chip", &args).into();
    let is_focused = focus.is_focused(window);
    let theme = t.selected_content(is_active);
    let (bg, edge, text_color) = if is_active {
        (
            theme.colors.selection,
            theme.colors.accent,
            theme.colors.accent_text,
        )
    } else {
        (t.surfaces.field, t.surfaces.card_edge, t.colors.text)
    };
    let click_send = handler.cloned();
    let edit_send = handler.cloned();
    let flip_send = handler.cloned();
    let chip = div()
        .id("settings-changed-chip")
        .role(Role::Button)
        .aria_label(label.clone())
        .aria_selected(is_active)
        .aria_toggled(if is_active {
            Toggled::True
        } else {
            Toggled::False
        })
        .test_support()
        .flex()
        .flex_none()
        .items_center()
        .gap(t.spacing.xs)
        .px(t.spacing.md)
        .py(t.spacing.xxs)
        .rounded(t.radii.pill)
        .border_1()
        .border_color(edge)
        .bg(bg)
        .text_size(t.typography.small)
        .text_color(text_color)
        .when(is_active, |chip| chip.font_weight(FontWeight::MEDIUM))
        .cursor_pointer()
        .track_focus(&focus)
        .when(!is_active, |chip| {
            chip.hover(|chip| chip.bg(t.colors.hover))
        })
        .on_click(move |_, window, cx| {
            send(
                click_send.as_ref(),
                Some(SheetEvent::ToggleChangedFilter),
                window,
                cx,
            );
        })
        .on_action(move |_: &EditValue, window, cx| {
            send(
                edit_send.as_ref(),
                Some(SheetEvent::ToggleChangedFilter),
                window,
                cx,
            );
        })
        .on_action(move |_: &ValueFlip, window, cx| {
            send(
                flip_send.as_ref(),
                Some(SheetEvent::ToggleChangedFilter),
                window,
                cx,
            );
        })
        .child(row_state::dot(&theme))
        .child(label);
    stops::ring(t, "settings-stop-changed", is_focused, chip).into_any_element()
}

fn header_row(t: &tokens::Theme, body: &SettingsBody, focus: FocusHandle, window: &Window) -> Div {
    let count = body.values.changed_count();
    let changed = (count > 0).then(|| {
        changed_chip(
            t,
            count,
            body.filter.is_changed_only(),
            body.on_event.as_ref(),
            focus,
            window,
        )
    });
    let close_send = body.on_event.clone();
    let find_send = body.on_event.clone();
    let undo_send = body.on_event.clone();
    div()
        .key_context(CONTEXT)
        .on_action(move |_: &CloseSettings, window, cx| {
            send(close_send.as_ref(), Some(SheetEvent::Close), window, cx);
        })
        .on_action(move |_: &FindSetting, window, cx| {
            send(find_send.as_ref(), Some(SheetEvent::Find), window, cx);
        })
        .on_action(move |_: &UndoChange, window, cx| {
            send(undo_send.as_ref(), Some(SheetEvent::Undo), window, cx);
        })
        .flex()
        .items_center()
        .gap(t.spacing.lg)
        .child(
            div()
                .font_family(t.typography.brand_font.clone())
                .font_weight(FontWeight::SEMIBOLD)
                .child(navo_l10n::tr("settings-title")),
        )
        .child(row_state::live_chip(t))
        .children(changed)
}
