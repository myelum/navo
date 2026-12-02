use std::rc::Rc;

use gpui_kit::Role;
use gpui_kit::base::TestSupportExt;
use navo_l10n::tr;

use super::stops::{Act, Stop};
use super::{FILL_ALPHA, StopHandler, key_of};
use crate::activity::ActivityItem;
use crate::prelude::*;
use crate::primitives::{IconName, Kbd, icon};
use crate::tokens::Theme;

pub(super) const BUTTON_HEIGHT: f32 = 24.;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tone {
    Neutral,
    Accent,
    Danger,
}

pub(super) struct Face {
    pub id: ElementId,
    pub label: SharedString,
    pub glyph: Option<IconName>,
    pub key: Option<SharedString>,
    pub is_selected: bool,
    pub is_chip: bool,
    pub tone: Tone,
}

fn act_face(act: Act) -> (&'static str, Option<IconName>, Option<&'static str>, Tone) {
    match act {
        Act::Pause => ("activity-pause", Some(IconName::Pause), None, Tone::Neutral),
        Act::Resume => ("activity-resume", Some(IconName::Play), None, Tone::Neutral),
        Act::Cancel => ("activity-cancel", Some(IconName::X), None, Tone::Danger),
        Act::Show => ("activity-show", None, Some("enter"), Tone::Neutral),
        Act::Dismiss => ("activity-dismiss", None, Some("delete"), Tone::Neutral),
        Act::Stop => ("activity-stop", Some(IconName::Square), None, Tone::Danger),
        Act::OpenFolder => (
            "activity-open-folder",
            Some(IconName::FolderOpen),
            None,
            Tone::Neutral,
        ),
        Act::Retry => (
            "activity-retry",
            Some(IconName::RotateCw),
            None,
            Tone::Neutral,
        ),
        Act::Undo => ("activity-undo", Some(IconName::Undo2), None, Tone::Accent),
    }
}

pub(super) fn act_button(
    item: &ActivityItem,
    act: Act,
    (selected, shows_keys): (Option<Stop>, bool),
    undo_key: Option<&SharedString>,
) -> Face {
    let (name, glyph, key, tone) = act_face(act);
    let key = match act {
        Act::Undo => undo_key.cloned(),
        _ => key.filter(|_| shows_keys).map(SharedString::from),
    };
    Face {
        id: (name, key_of(item.id)).into(),
        label: tr(name).into(),
        glyph,
        key,
        is_selected: selected == Some(Stop::Button(item.id, act)),
        is_chip: false,
        tone,
    }
}

pub(super) fn chip(item: &ActivityItem, selected: Option<Stop>) -> Face {
    Face {
        id: ("activity-chip", key_of(item.id)).into(),
        label: item.chip.clone(),
        glyph: None,
        key: None,
        is_selected: selected == Some(Stop::Chip(item.id)),
        is_chip: true,
        tone: Tone::Neutral,
    }
}

pub(super) fn ring<E: Styled>(t: &Theme, element: E, is_selected: bool) -> E {
    if is_selected {
        element.border_color(t.colors.accent)
    } else {
        element
    }
}

struct Palette {
    fill: Hsla,
    text: Hsla,
    edge: Hsla,
    hover_fill: Hsla,
    hover_text: Hsla,
    hover_edge: Hsla,
}

fn palette(t: &Theme, face: &Face) -> Palette {
    if face.is_chip {
        return Palette {
            fill: t.surfaces.field,
            text: t.colors.muted,
            edge: t.surfaces.card_edge,
            hover_fill: t.colors.hover,
            hover_text: t.colors.text,
            hover_edge: t.surfaces.card_edge,
        };
    }
    match face.tone {
        Tone::Accent => Palette {
            fill: t.colors.selection,
            text: t.colors.accent_text,
            edge: t.colors.selection,
            hover_fill: t.colors.hover,
            hover_text: t.colors.accent_text,
            hover_edge: t.colors.accent,
        },
        Tone::Danger => Palette {
            fill: t.surfaces.card,
            text: t.colors.text,
            edge: t.surfaces.card_edge,
            hover_fill: t.colors.mark.opacity(FILL_ALPHA),
            hover_text: t.colors.mark,
            hover_edge: t.colors.mark,
        },
        Tone::Neutral => Palette {
            fill: t.surfaces.card,
            text: t.colors.text,
            edge: t.surfaces.card_edge,
            hover_fill: t.colors.hover,
            hover_text: t.colors.text,
            hover_edge: t.surfaces.card_edge,
        },
    }
}

pub(super) fn render(
    t: &Theme,
    face: Face,
    stop: Stop,
    on_stop: Option<&StopHandler>,
) -> impl IntoElement + Styled + use<> {
    let kbd = face
        .key
        .as_ref()
        .and_then(|key| Kbd::new("activity-key", key));
    let spoken = match kbd.as_ref().map(Kbd::text) {
        Some(keys) => format!("{} {keys}", face.label),
        None => face.label.to_string(),
    };
    let colors = palette(t, &face);
    let handler = on_stop.map(Rc::clone);
    let label: AnyElement = if face.is_chip {
        div()
            .min_w_0()
            .truncate()
            .child(face.label)
            .into_any_element()
    } else {
        face.label.into_any_element()
    };
    let button = div()
        .id(face.id)
        .role(Role::Button)
        .aria_label(spoken)
        .aria_selected(face.is_selected)
        .test_support()
        .flex()
        .flex_none()
        .items_center()
        .gap(t.spacing.sm)
        .h(px(BUTTON_HEIGHT))
        .px(t.spacing.md)
        .rounded(t.radii.full)
        .border_1()
        .border_color(colors.edge)
        .bg(colors.fill)
        .text_size(t.typography.small)
        .text_color(colors.text)
        .when(face.tone == Tone::Accent, |button| {
            button.font_weight(FontWeight::SEMIBOLD)
        })
        .whitespace_nowrap()
        .when(face.is_chip, |chip| {
            chip.flex_initial().min_w_0().max_w_full().overflow_hidden()
        })
        .cursor_pointer()
        .hover(move |button| {
            button
                .bg(colors.hover_fill)
                .border_color(colors.hover_edge)
                .text_color(colors.hover_text)
        })
        .children(
            face.glyph
                .map(|glyph| icon(glyph, t.spacing.icon - px(2.), colors.text)),
        )
        .child(label)
        .children(kbd)
        .when_some(handler, |button, handler| {
            button.on_click(move |_, window, cx| handler(stop, window, cx))
        });
    ring(t, button, face.is_selected)
}
