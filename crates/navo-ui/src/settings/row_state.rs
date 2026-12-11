//! Row state of the Settings sheet: the changed dot, Reset, the footer, the Live chip and
//! the notes for refused keys.

use gpui_kit::Role;
use gpui_kit::base::TestSupportExt;

use super::fields::{Field, FieldSpec, Section};
use super::values::{Change, Values};
use super::{Handler, SheetEvent};
use crate::prelude::*;
use crate::primitives::{Button, ButtonVariant, IconName, icon};
use crate::tokens::{TextureOverrideReason, Theme};

const DOT: f32 = 6.;
/// Width of the left gutter that holds a row's changed dot (px).
pub(super) const GUTTER: f32 = 14.;
const DEFAULT: &str = "Default";
const CHANGED: &str = "Changed";
const LIVE: &str = "Live";

/// The accent dot that marks a changed setting.
pub(super) fn dot(t: &Theme) -> Div {
    div()
        .flex_none()
        .size(px(DOT))
        .rounded(t.radii.full)
        .bg(t.colors.accent)
}

/// The row's left gutter: the changed dot, or nothing; it names the state for assistive tech.
pub(super) fn gutter(t: &Theme, index: usize, is_changed: bool) -> impl IntoElement + use<> {
    let text = if is_changed { CHANGED } else { DEFAULT };
    div()
        .id(("settings-state", index))
        .role(Role::Note)
        .aria_label(text)
        .test_support()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(GUTTER))
        .when(is_changed, |gutter| {
            gutter.child(dot(t).id(("settings-dot", index)).test_support())
        })
}

/// Reset to default for `field`; disabled while the value is already the default. It sends
/// the same reset change as F8.
pub(super) fn reset(
    index: usize,
    field: Field,
    send: Option<&Handler>,
    is_changed: bool,
) -> Button {
    let send = send.cloned().filter(|_| is_changed);
    Button::new(
        ("settings-reset", index),
        navo_l10n::tr("settings-reset-default"),
    )
    .variant(ButtonVariant::Secondary)
    .icon(IconName::RotateCcw)
    .disabled(!is_changed)
    .tooltip("Write the default to navo.toml")
    .when_some(send, |button, send| {
        let event = SheetEvent::Set(Change::reset(field));
        button.on_click(move |_, window, cx| send(&event, window, cx))
    })
}

pub(super) fn footer(t: &Theme, values: &Values) -> impl IntoElement + use<> {
    let text = format!(
        "Applied live · Saved to navo.toml · {} changed",
        values.changed_count()
    );
    div()
        .id("settings-footer")
        .role(Role::Status)
        .aria_label(text.clone())
        .test_support()
        .flex()
        .flex_none()
        .items_center()
        .gap(t.spacing.sm)
        .px(t.spacing.xl)
        .py(t.spacing.sm)
        .border_t_1()
        .border_color(t.surfaces.card_edge)
        .text_size(t.typography.small)
        .text_color(t.colors.muted)
        .child(icon(IconName::Check, t.spacing.icon, t.colors.ok))
        .child(text)
}

pub(super) fn live_chip(t: &Theme) -> impl IntoElement + use<> {
    div()
        .id("settings-live")
        .role(Role::Note)
        .aria_label(LIVE)
        .test_support()
        .flex()
        .flex_none()
        .items_center()
        .gap(t.spacing.xs)
        .px(t.spacing.md)
        .rounded(t.radii.pill)
        .bg(t.surfaces.field)
        .border_1()
        .border_color(t.surfaces.card_edge)
        .text_size(t.typography.small)
        .text_color(t.colors.muted)
        .child(
            div()
                .flex_none()
                .size(px(DOT))
                .rounded(t.radii.full)
                .bg(t.colors.ok),
        )
        .child(LIVE)
}

/// The element id and string of the note for a key the OS refused; only the field whose key
/// was refused gets one.
fn taken_note(
    field: Field,
    (summon, clipboard): (bool, bool),
) -> Option<(&'static str, &'static str)> {
    match field {
        Field::SummonKey if summon => Some(("settings-summon-taken", "settings-summon-key-taken")),
        Field::ClipboardKey if clipboard => {
            Some(("settings-clipboard-taken", "settings-clipboard-key-taken"))
        }
        _ => None,
    }
}

/// The element id and Fluent key explaining why chrome texture is currently forced off.
fn texture_override_note(
    field: Field,
    reason: Option<TextureOverrideReason>,
) -> Option<(&'static str, &'static str)> {
    if field != Field::ChromeTexture {
        return None;
    }
    let key = match reason? {
        TextureOverrideReason::HighContrast => "settings-chrome-texture-override-high-contrast",
        TextureOverrideReason::ReducedEffects => "settings-chrome-texture-override-reduced-effects",
        TextureOverrideReason::Both => "settings-chrome-texture-override-both",
        TextureOverrideReason::SystemPolicyUnavailable => {
            "settings-chrome-texture-override-policy-unavailable"
        }
    };
    Some(("settings-chrome-texture-override", key))
}

/// `taken` says whether the summon key and the clipboard key were refused.
pub(super) fn notes(
    t: &Theme,
    field: Field,
    taken: (bool, bool),
) -> impl Iterator<Item = AnyElement> + use<> {
    let taken_el = taken_note(field, taken)
        .map(|(id, key)| note(t, id, navo_l10n::tr(key).into(), t.colors.mark));
    let override_color = if t.is_contrast {
        t.colors.text
    } else {
        t.colors.muted
    };
    let texture_el = texture_override_note(field, t.chrome_texture.forced_off_reason)
        .map(|(id, key)| note(t, id, navo_l10n::tr(key).into(), override_color));
    taken_el.into_iter().chain(texture_el)
}

/// Module-row status flags shown under the Automotive and Terminal rows in Settings → Modules.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct ModuleNoteState {
    pub automotive_restart_needed: bool,
    pub confirming_terminal_off: bool,
}

/// One-line module subtitle shown inside the row's label column on Settings → Modules.
pub(super) fn module_desc(t: &Theme, index: usize, spec: &FieldSpec) -> Option<AnyElement> {
    if spec.section != Section::Modules {
        return None;
    }
    let desc = spec.help();
    Some(
        div()
            .id(("settings-module-desc", index))
            .role(Role::Note)
            .aria_label(desc.clone())
            .test_support()
            .text_size(t.typography.small)
            .text_color(t.colors.muted)
            .child(desc)
            .into_any_element(),
    )
}

/// Dynamic module notices under the row: automotive restart notice or terminal-off confirmation.
pub(super) fn module_notes(
    t: &Theme,
    spec: &FieldSpec,
    state: ModuleNoteState,
    send: Option<&Handler>,
) -> Vec<AnyElement> {
    if spec.section != Section::Modules {
        return Vec::new();
    }
    let mut lines = Vec::new();
    if spec.field == Field::ModuleAutomotive && state.automotive_restart_needed {
        let restart: SharedString = navo_l10n::tr("settings-module-restart-note").into();
        lines.push(
            div()
                .id("settings-module-automotive-restart")
                .role(Role::Status)
                .aria_label(restart.clone())
                .test_support()
                .text_size(t.typography.small)
                .text_color(t.colors.accent_text)
                .child(restart)
                .into_any_element(),
        );
    }
    if spec.field == Field::ModuleTerminal && state.confirming_terminal_off {
        lines.push(terminal_disable_confirm(t, send));
    }
    lines
}

fn terminal_disable_confirm(t: &Theme, send: Option<&Handler>) -> AnyElement {
    let prompt: SharedString = navo_l10n::tr("settings-module-terminal-confirm-text").into();
    let yes = {
        let send = send.cloned();
        Button::new(
            "settings-module-terminal-confirm-yes",
            navo_l10n::tr("settings-module-terminal-confirm-yes"),
        )
        .variant(ButtonVariant::Primary)
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            if let Some(send) = &send {
                send(&SheetEvent::ConfirmDisableTerminal, window, cx);
            }
        })
    };
    let cancel = {
        let send = send.cloned();
        Button::new(
            "settings-module-terminal-confirm-cancel",
            navo_l10n::tr("settings-module-terminal-confirm-cancel"),
        )
        .variant(ButtonVariant::Ghost)
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            if let Some(send) = &send {
                send(&SheetEvent::CancelDisableTerminal, window, cx);
            }
        })
    };
    div()
        .id("settings-module-terminal-confirm")
        .role(Role::Status)
        .aria_label(prompt.clone())
        .test_support()
        .mt(t.spacing.xs)
        .px(t.spacing.md)
        .py(t.spacing.sm)
        .rounded(t.radii.md)
        .border_1()
        .border_color(t.colors.warn)
        .bg(t.surfaces.field)
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(t.spacing.sm)
        .child(
            div()
                .text_size(t.typography.small)
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.colors.text)
                .child(prompt),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(t.spacing.xs)
                .child(yes)
                .child(cancel),
        )
        .into_any_element()
}

fn note(t: &Theme, id: &'static str, text: SharedString, color: Hsla) -> AnyElement {
    div()
        .id(id)
        .role(Role::Note)
        .aria_label(text.clone())
        .test_support()
        .text_size(t.typography.small)
        .text_color(color)
        .child(text)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_key_notes_only_its_own_field() {
        let clipboard = Some(("settings-clipboard-taken", "settings-clipboard-key-taken"));
        let summon = Some(("settings-summon-taken", "settings-summon-key-taken"));
        assert_eq!(taken_note(Field::ClipboardKey, (false, true)), clipboard);
        assert_eq!(taken_note(Field::SummonKey, (true, false)), summon);
        assert_eq!(taken_note(Field::ClipboardKey, (true, false)), None);
        assert_eq!(taken_note(Field::SummonKey, (false, true)), None);
        assert_eq!(taken_note(Field::ClipboardKey, (false, false)), None);
        assert_eq!(taken_note(Field::Font, (true, true)), None);
    }

    #[test]
    fn texture_override_notes_only_chrome_texture_with_a_reason() {
        assert_eq!(texture_override_note(Field::ChromeTexture, None), None);
        assert_eq!(
            texture_override_note(Field::Theme, Some(TextureOverrideReason::HighContrast)),
            None
        );
        assert_eq!(
            texture_override_note(
                Field::ChromeTexture,
                Some(TextureOverrideReason::HighContrast)
            ),
            Some((
                "settings-chrome-texture-override",
                "settings-chrome-texture-override-high-contrast",
            ))
        );
        assert_eq!(
            texture_override_note(
                Field::ChromeTexture,
                Some(TextureOverrideReason::ReducedEffects)
            ),
            Some((
                "settings-chrome-texture-override",
                "settings-chrome-texture-override-reduced-effects",
            ))
        );
        assert_eq!(
            texture_override_note(Field::ChromeTexture, Some(TextureOverrideReason::Both)),
            Some((
                "settings-chrome-texture-override",
                "settings-chrome-texture-override-both",
            ))
        );
        assert_eq!(
            texture_override_note(
                Field::ChromeTexture,
                Some(TextureOverrideReason::SystemPolicyUnavailable)
            ),
            Some((
                "settings-chrome-texture-override",
                "settings-chrome-texture-override-policy-unavailable",
            ))
        );
    }
}
