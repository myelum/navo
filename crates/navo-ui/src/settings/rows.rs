//! Setting row and control rendering, including narrow-layout label wrapping.

use gpui_kit::base::TestSupportExt;
use gpui_kit::{HighlightStyle, Role, StyledText};

use super::controls::{self, Picks};
use super::dropdown;
use super::fields::{Control, Field, FieldSpec, Look as ChoiceLook};
use super::find::Filter;
use super::git_page;
use super::inspector::Layout;
use super::nested;
use super::row_state;
use super::values::Value;
use super::view::{DIMMED, Look, select_on_click};
use crate::prelude::*;
use crate::tokens::Theme;

/// Height of a setting row in px (README `SET_ROW`).
const ROW: f32 = 36.;
/// The label asks for this much (px) in wide and stacked layouts.
const LABEL_BASIS: f32 = 150.;
/// The label shrinks to this width (px) with an ellipsis before the row runs out of room.
const LABEL_MIN: f32 = 112.;
/// Minimum label width (px) in narrow mode before the control wraps onto its own line.
const NARROW_LABEL_MIN: f32 = 100.;

/// Spoken text for a setting value, used by assistive tech and the inspector.
pub(super) fn spoken(spec: &FieldSpec, value: &Value) -> SharedString {
    match (spec.control, value) {
        (Control::Choices(options, _), Value::Pick(at)) => options
            .get(*at)
            .map_or_else(SharedString::default, |option| option.text()),
        (_, Value::Flag(on)) => navo_l10n::tr(if *on {
            "settings-value-on"
        } else {
            "settings-value-off"
        })
        .into(),
        (_, Value::Text(text)) => text.clone(),
        (_, Value::Number(number)) => number.to_string().into(),
        _ => SharedString::default(),
    }
}

/// The row's control. Picture choices show segments (or the colour theme's name) here; their
/// pictures and the Git tool list live in the inspector.
fn control(look: &Look, spec: &FieldSpec, cx: &App) -> Option<AnyElement> {
    let t = look.theme;
    let value = look.values.get(spec.field);
    let send = look.send.as_ref();
    match (spec.control, value) {
        (
            Control::Choices(options, ChoiceLook::ColorPictures | ChoiceLook::TerminalSchemes),
            Value::Pick(at),
        ) => {
            let name = options.get(*at).map(super::fields::Choice::text);
            Some(quiet_value(t, name.unwrap_or_default()))
        }
        (Control::Choices(options, _), Value::Pick(at)) => {
            let picks = Picks {
                t,
                field: spec.field,
                options,
                at: *at,
                send,
            };
            if let Some(menu) = look.menu(spec.field) {
                Some(dropdown::dropdown(
                    &picks,
                    menu,
                    look.is_enabled(spec.field),
                    cx,
                ))
            } else {
                Some(controls::segments(&picks).into_any_element())
            }
        }
        (Control::Toggle, Value::Flag(on)) => {
            let send = send.filter(|_| look.is_enabled(spec.field));
            Some(controls::toggle(t, *on, send, spec.field))
        }
        (Control::Text | Control::Number, value) => {
            let send = send.filter(|_| look.is_enabled(spec.field));
            Some(controls::value_box(
                t,
                spec.field,
                &spoken(spec, value),
                send,
            ))
        }
        (Control::Tool, _) => {
            let current = look.values.git_tool();
            let name = look
                .git
                .options(current)
                .into_iter()
                .find(|tool| tool.id == current);
            Some(quiet_value(
                t,
                name.map(|tool| tool.label).unwrap_or_default().into(),
            ))
        }
        _ => None,
    }
}

/// A value shown as muted text; it changes with the arrows or in the inspector.
fn quiet_value(t: &Theme, text: SharedString) -> AnyElement {
    div()
        .flex_none()
        .whitespace_nowrap()
        .text_size(t.typography.small)
        .text_color(t.colors.muted)
        .child(text)
        .into_any_element()
}

fn command_problem(look: &Look, field: Field) -> Option<AnyElement> {
    let problem = look
        .git
        .problem
        .as_ref()
        .filter(|_| field == Field::GitToolCommand)?;
    Some(git_page::problem_note(look.theme, problem))
}

/// Draws a setting label, highlighting matching Find words when the filter is active.
pub(super) fn row_label(t: &Theme, filter: &Filter, text: SharedString) -> AnyElement {
    if filter.is_empty() {
        return text.into_any_element();
    }
    let found = HighlightStyle {
        color: Some(t.colors.accent_text),
        font_weight: Some(FontWeight::MEDIUM),
        ..HighlightStyle::default()
    };
    let runs: Vec<_> = filter
        .hits(&text)
        .into_iter()
        .map(|range| (range, found))
        .collect();
    StyledText::new(text)
        .with_highlights(runs)
        .into_any_element()
}

fn control_slot(look: &Look, index: usize, spec: &FieldSpec, cx: &App) -> Option<AnyElement> {
    control(look, spec, cx).map(|inner| {
        div()
            .id(("settings-control", index))
            .test_support()
            .flex_none()
            .child(inner)
            .into_any_element()
    })
}

struct RowLine<'a> {
    index: usize,
    spec: &'a FieldSpec,
    subtitle: Option<AnyElement>,
    has_notes: bool,
}

/// Narrow row line: wraps the label cleanly and keeps the control at full size (`flex_none`),
/// dropping the control onto a second line when both would exceed the narrow viewport.
fn narrow_line(look: &Look, content_look: &Look, line: RowLine<'_>, cx: &App) -> Div {
    let t = look.theme;
    let index = line.index;
    let spec = line.spec;
    let label = div()
        .id(("settings-label", index))
        .test_support()
        .flex_1()
        .min_w_0()
        .child(row_label(content_look.theme, look.filter, spec.label()));
    let tag = (!look.filter.is_empty() && spec.field.is_advanced())
        .then(|| super::fold::advanced_tag(content_look.theme, index));
    let has_subtitle = line.subtitle.is_some();
    let heading_body = match line.subtitle {
        Some(sub) => div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(t.spacing.xxs)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_x(t.spacing.sm)
                    .min_w_0()
                    .child(label)
                    .children(tag),
            )
            .child(sub)
            .into_any_element(),
        None => div()
            .flex()
            .items_center()
            .flex_1()
            .min_w_0()
            .gap_x(t.spacing.md)
            .child(label)
            .children(tag)
            .into_any_element(),
    };
    let heading = div()
        .flex()
        .items_center()
        .gap_x(t.spacing.md)
        .flex_grow(1.)
        .flex_shrink(1.)
        .min_w(px(NARROW_LABEL_MIN))
        .child(row_state::gutter(
            t,
            index,
            look.values.is_changed(spec.field),
        ))
        .child(heading_body);
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_x(t.spacing.md)
        .gap_y(t.spacing.xs)
        .py(if has_subtitle {
            t.spacing.sm
        } else {
            t.spacing.xs
        })
        .when(line.has_notes && !has_subtitle, |d| d.pt(t.spacing.sm))
        .child(heading)
        .children(control_slot(content_look, index, spec, cx))
}

/// One line: the changed dot, the label (with optional inline subtitle) and the control. In
/// wide/stacked layouts the label shrinks with an ellipsis; in narrow layout it wraps while the
/// control stays full size.
fn line(look: &Look, content_look: &Look, row_line: RowLine<'_>, cx: &App) -> Div {
    if look.layout == Layout::Narrow {
        return narrow_line(look, content_look, row_line, cx);
    }
    let t = look.theme;
    let index = row_line.index;
    let spec = row_line.spec;
    let tag = (!look.filter.is_empty() && spec.field.is_advanced())
        .then(|| super::fold::advanced_tag(content_look.theme, index));
    let base = div()
        .flex()
        .items_center()
        .gap_x(t.spacing.xl)
        .child(row_state::gutter(
            t,
            index,
            look.values.is_changed(spec.field),
        ));
    let with_text = match row_line.subtitle {
        Some(sub) => {
            let label = div()
                .id(("settings-label", index))
                .test_support()
                .min_w_0()
                .truncate()
                .child(row_label(content_look.theme, look.filter, spec.label()));
            let text_col = div()
                .flex()
                .flex_col()
                .flex_grow(1.)
                .flex_shrink(1.)
                .flex_basis(px(LABEL_BASIS))
                .min_w(px(LABEL_MIN))
                .gap(t.spacing.xxs)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_x(t.spacing.sm)
                        .min_w_0()
                        .child(label)
                        .children(tag),
                )
                .child(sub);
            base.py(t.spacing.sm).child(text_col)
        }
        None => {
            let label = div()
                .id(("settings-label", index))
                .test_support()
                .flex_grow(1.)
                .flex_shrink(1.)
                .flex_basis(px(LABEL_BASIS))
                .min_w(px(LABEL_MIN))
                .truncate()
                .child(row_label(content_look.theme, look.filter, spec.label()));
            base.when(row_line.has_notes, |d| d.pt(t.spacing.sm))
                .child(label)
                .children(tag)
        }
    };
    with_text.children(control_slot(content_look, index, spec, cx))
}

/// A setting row: one 36 px line (or two-line subtitle row / narrow wrap), plus notes under it.
pub(super) fn row(look: &Look, index: usize, spec: &FieldSpec, cx: &App) -> AnyElement {
    let t = look.theme;
    let is_current = index == look.row;
    let theme = t.selected_content(is_current);
    let content_look = Look {
        theme: &theme,
        send: look.send.clone(),
        ..*look
    };
    let value = look.values.get(spec.field);
    let subtitle = row_state::module_desc(content_look.theme, index, spec);
    let notes: Vec<AnyElement> = row_state::notes(
        content_look.theme,
        spec.field,
        (look.summon_key_taken, look.clipboard_key_taken),
    )
    .chain(command_problem(look, spec.field))
    .chain(row_state::module_notes(
        content_look.theme,
        spec,
        row_state::ModuleNoteState {
            automotive_restart_needed: look.automotive_restart_needed,
            confirming_terminal_off: look.confirming_terminal_off,
        },
        look.send.as_ref(),
    ))
    .collect();
    let row_line = RowLine {
        index,
        spec,
        subtitle,
        has_notes: !notes.is_empty(),
    };
    let row = row_frame(t, is_current)
        .id(("settings-row", index))
        .role(Role::ListItem)
        .aria_label(spec.label())
        .aria_value(spoken(spec, value))
        .aria_selected(is_current)
        .test_support()
        .flex()
        .flex_col()
        .justify_center()
        .when(!look.is_enabled(spec.field), |row| row.opacity(DIMMED))
        .child(line(look, &content_look, row_line, cx))
        .children(under_line(t, notes));
    let is_nested = spec.field.is_nested() && look.filter.is_empty();
    let row = nested::indented(t, row, is_nested);
    select_on_click(row, look.send.as_ref(), index).into_any_element()
}

/// The 36 px frame a setting row and a fold row share: the accent ring and fill while
/// current, a hover tint otherwise.
pub(super) fn row_frame(t: &Theme, is_current: bool) -> Div {
    div()
        .flex_none()
        .min_h(px(ROW))
        .pr(t.spacing.md)
        .rounded(t.radii.md)
        .border_1()
        .border_color(t.colors.accent.opacity(if is_current { 1. } else { 0. }))
        .when(is_current, |row| {
            row.bg(t.colors.selection).text_color(t.colors.on_selection)
        })
        .when(!is_current, |row| row.hover(|row| row.bg(t.colors.hover)))
}

/// The notes under a row's line, indented past the gutter; none when `notes` is empty.
fn under_line(t: &Theme, notes: Vec<AnyElement>) -> Option<Div> {
    (!notes.is_empty()).then(|| {
        div()
            .pl(px(row_state::GUTTER) + t.spacing.xl)
            .pb(t.spacing.sm)
            .children(notes)
    })
}
