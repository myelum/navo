//! Shortcut details inspector column with metadata, conflict resolution card, and actions.

use gpui_kit::base::TestSupportExt;
use gpui_kit::{Focusable, Role};
use navo_l10n::tr;

use super::model::{Row, area_label, scope_label};
use super::page::{ShortcutsPage, Stage};
use super::proposal::Conflict;
use crate::commands::shown;
use crate::prelude::*;
use crate::primitives::{Button, ButtonVariant, IconName, Kbd, icon};
use crate::tokens::Theme;

/// Width of the side-by-side shortcut inspector column (px).
pub(super) const WIDTH: f32 = 280.;
const LABEL_W: f32 = 64.;
const DOT: f32 = 7.;
const TINT_ALPHA: f32 = 0.12;

/// Renders the right-hand (or stacked) inspector panel for the currently selected shortcut.
pub(super) fn panel(
    page: &ShortcutsPage,
    t: &Theme,
    is_stacked: bool,
    cx: &Context<ShortcutsPage>,
) -> Option<AnyElement> {
    let row = page.selected_row()?;
    let active_conflict = match &page.stage {
        Stage::Conflict(_, conflict) => Some(conflict),
        _ => None,
    };
    let body = div()
        .id("shortcuts-inspector-body")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .gap(t.spacing.md)
        .px(t.spacing.xl)
        .py(t.spacing.lg)
        .child(header(t, row))
        .child(metadata(t, row, active_conflict.is_some()))
        .children(active_conflict.map(|conflict| conflict_box(t, conflict, cx)));
    let footer = div()
        .id("shortcuts-inspector-actions")
        .flex()
        .flex_col()
        .flex_none()
        .px(t.spacing.xl)
        .py(t.spacing.md)
        .border_t_1()
        .border_color(t.colors.line)
        .bg(t.surfaces.sheet)
        .child(actions(t, page, row, cx));
    let frame = div()
        .id("shortcuts-inspector")
        .role(Role::Region)
        .aria_label(tr("shortcuts-inspector-region"))
        .test_support()
        .flex()
        .flex_col()
        .flex_none()
        .min_h_0()
        .overflow_hidden()
        .bg(t.surfaces.sheet)
        .border_color(t.colors.line);
    let frame = if is_stacked {
        frame.w_full().max_h(relative(0.38)).border_t_1()
    } else {
        frame.w(px(WIDTH)).h_full().border_l_1()
    };
    Some(frame.child(body).child(footer).into_any_element())
}

fn header(t: &Theme, row: &Row) -> Div {
    let area = area_label(super::model::area_of(&row.spec));
    let scope = scope_label(row.spec.context);
    div()
        .flex()
        .flex_col()
        .gap(t.spacing.xs)
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(t.spacing.sm)
                .text_size(t.typography.tiny)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.colors.muted)
                .child(area)
                .child(scope_badge(t, scope)),
        )
        .child(
            div()
                .id("shortcuts-inspector-title")
                .role(Role::Heading)
                .aria_label(tr(row.spec.label))
                .test_support()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.colors.text)
                .child(tr(row.spec.label)),
        )
}

fn scope_badge(t: &Theme, label: String) -> Div {
    div()
        .flex_none()
        .px(t.spacing.xs)
        .py(t.spacing.xxs)
        .rounded(t.radii.xs)
        .border_1()
        .border_color(t.colors.line)
        .bg(t.surfaces.field)
        .text_size(t.typography.tiny)
        .text_color(t.colors.muted)
        .child(label)
}

fn metadata(t: &Theme, row: &Row, has_conflict: bool) -> Div {
    let command_id = div()
        .px(t.spacing.xs)
        .py(t.spacing.xxs)
        .rounded(t.radii.xs)
        .border_1()
        .border_color(t.colors.line)
        .bg(t.surfaces.field)
        .font_family(t.typography.mono_font.clone())
        .text_size(t.typography.tiny)
        .truncate()
        .child(row.spec.name);
    let current = keys_strip(t, "insp-cur", &row.keys, "shortcuts-unbound");
    let default = keys_strip(t, "insp-def", &row.default_keys, "shortcuts-inspector-none");
    div()
        .flex()
        .flex_col()
        .gap(t.spacing.xs)
        .py(t.spacing.sm)
        .border_t_1()
        .border_b_1()
        .border_color(t.colors.line)
        .text_size(t.typography.small)
        .child(meta_row(t, tr("shortcuts-inspector-command"), command_id))
        .child(meta_row(
            t,
            tr("shortcuts-inspector-scope"),
            div().child(scope_label(row.spec.context)),
        ))
        .child(meta_row(t, tr("shortcuts-inspector-current"), current))
        .child(meta_row(t, tr("shortcuts-inspector-default"), default))
        .child(meta_row(
            t,
            tr("shortcuts-inspector-status"),
            status_pill(t, row, has_conflict),
        ))
}

fn meta_row(t: &Theme, label: String, value: impl IntoElement) -> Div {
    div()
        .flex()
        .items_center()
        .gap(t.spacing.md)
        .child(
            div()
                .flex_none()
                .w(px(LABEL_W))
                .text_color(t.colors.muted)
                .child(label),
        )
        .child(div().flex_1().min_w_0().child(value))
}

fn keys_strip(t: &Theme, prefix: &'static str, keys: &[String], empty_key: &'static str) -> Div {
    if keys.is_empty() {
        return div().text_color(t.colors.muted).child(tr(empty_key));
    }
    let items = keys
        .iter()
        .enumerate()
        .map(|(index, key)| match Kbd::new((prefix, index), key) {
            Some(kbd) => kbd.into_any_element(),
            None => div()
                .font_family(t.typography.mono_font.clone())
                .text_size(t.typography.key)
                .child(shown(key).unwrap_or_else(|| key.clone()))
                .into_any_element(),
        });
    div().flex().flex_wrap().gap(t.spacing.xs).children(items)
}

fn status_pill(t: &Theme, row: &Row, has_conflict: bool) -> Div {
    let (dot_color, text_color, key) = if has_conflict {
        (t.colors.warn, t.colors.warn, "shortcuts-status-conflict")
    } else if row.is_changed {
        (
            t.colors.accent,
            t.colors.accent_text,
            "shortcuts-status-customised",
        )
    } else if row.is_unbound() {
        (t.colors.muted, t.colors.muted, "shortcuts-status-unbound")
    } else {
        (t.colors.ok, t.colors.text, "shortcuts-status-default")
    };
    div()
        .flex()
        .items_center()
        .gap(t.spacing.xs)
        .text_color(text_color)
        .child(
            div()
                .flex_none()
                .size(px(DOT))
                .rounded(t.radii.full)
                .bg(dot_color),
        )
        .child(tr(key))
}

fn conflict_box(
    t: &Theme,
    conflict: &Conflict,
    cx: &Context<ShortcutsPage>,
) -> impl IntoElement + use<> {
    let message = conflict.message();
    let replace = Button::new(
        "shortcuts-inspector-replace",
        tr("shortcuts-conflict-replace"),
    )
    .variant(ButtonVariant::Danger)
    .on_click(cx.listener(|page, _: &ClickEvent, _, cx| page.replace(cx)));
    let cancel = Button::new(
        "shortcuts-inspector-cancel",
        tr("shortcuts-conflict-cancel"),
    )
    .variant(ButtonVariant::Ghost)
    .on_click(cx.listener(|page, _: &ClickEvent, _, cx| page.cancel(cx)));
    div()
        .id("shortcuts-inspector-conflict")
        .role(Role::Alert)
        .aria_label(message.clone())
        .test_support()
        .flex()
        .flex_col()
        .gap(t.spacing.sm)
        .p(t.spacing.md)
        .rounded(t.radii.md)
        .border_1()
        .border_color(t.colors.warn)
        .bg(t.colors.warn.opacity(TINT_ALPHA))
        .text_size(t.typography.small)
        .child(
            div()
                .flex()
                .items_center()
                .gap(t.spacing.xs)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.colors.warn)
                .child(icon(IconName::TriangleAlert, t.spacing.icon, t.colors.warn))
                .child(tr("shortcuts-conflict-title")),
        )
        .child(div().text_color(t.colors.text).child(message))
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(t.spacing.xs)
                .child(replace)
                .child(cancel),
        )
}

fn actions(t: &Theme, page: &ShortcutsPage, row: &Row, cx: &Context<ShortcutsPage>) -> Div {
    let is_recording = page.stage == Stage::Recording(row.spec);
    let is_blocked = page.problem.is_some();
    let record_label = if is_recording {
        tr("shortcuts-inspector-listening")
    } else {
        tr("shortcuts-inspector-record")
    };
    let record = Button::new("shortcuts-inspector-record", record_label)
        .variant(ButtonVariant::Primary)
        .icon(IconName::Keyboard)
        .disabled(is_blocked)
        .on_click(cx.listener(|page, _: &ClickEvent, window, cx| {
            if page.is_recording() {
                page.cancel(cx);
            } else {
                page.start_recording(cx);
                window.focus(&page.focus_handle(cx), cx);
            }
        }));
    let clear = Button::new("shortcuts-inspector-clear", tr("shortcuts-inspector-clear"))
        .disabled(is_blocked || row.is_unbound())
        .on_click(cx.listener(|page, _: &ClickEvent, _, cx| page.unbind_selected(cx)));
    let reset = Button::new("shortcuts-inspector-reset", tr("shortcuts-inspector-reset"))
        .icon(IconName::RotateCcw)
        .disabled(is_blocked || !row.is_changed)
        .on_click(cx.listener(|page, _: &ClickEvent, _, cx| page.reset(cx)));
    div()
        .flex()
        .flex_col()
        .gap(t.spacing.sm)
        .child(record)
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(t.spacing.sm)
                .child(clear)
                .child(reset),
        )
}
