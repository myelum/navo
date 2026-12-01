//! Classic Find dialog chrome: centered 720 px card, tabs bar with underlined Alt access keys,
//! live token preview bar, footer, and shared field layout helpers.

use std::ops::Range;

use gpui_kit::base::TestSupportExt;
use gpui_kit::{Animation, AnimationExt, BoxShadow, MouseButton, Role, transparent_black};
use navo_l10n::t;

use super::{ClassicOverlay, ClassicTab};
use crate::prelude::*;
use crate::primitives::access_label::{access_label, plain_text};
use crate::primitives::{Button, ButtonVariant, IconButton, IconName, TextField, TextFieldState};
use crate::tokens::{self, Theme};
use crate::window_view::NavoWindow;

/// Target width of the Classic Find dialog card.
const DIALOG_WIDTH: f32 = 720.;
/// Maximum height of the Classic Find dialog card.
const DIALOG_MAX_HEIGHT: f32 = 620.;
/// Outer margin around the dialog card inside the scrim.
const SCRIM_MARGIN: f32 = 24.;
/// Minimum starting opacity for the fade-in animation.
const FADE_FROM: f32 = 0.15;

/// Descriptor for one labelled text field inside Classic Find.
pub(super) struct FieldSpec<'a> {
    pub(super) id: &'static str,
    pub(super) label: String,
    pub(super) input: &'a Entity<TextFieldState>,
    pub(super) hint: Option<String>,
    pub(super) error: Option<SharedString>,
}

impl NavoWindow {
    /// Renders the Classic Find modal overlay when open.
    pub(in crate::window_view) fn classic_find_view(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = self.find.classic.as_ref()?;
        let t = tokens::current(cx).clone();
        let card = self.classic_card(open, &t, cx);
        let scrim = div()
            .id("find-classic-scrim")
            .test_support()
            .occlude()
            .absolute()
            .inset_0()
            .p(px(SCRIM_MARGIN))
            .flex()
            .items_center()
            .justify_center()
            .bg(t.surfaces.scrim)
            .track_focus(&open.focus)
            .on_key_down(cx.listener(Self::classic_key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, _, window, cx| {
                    cx.stop_propagation();
                    view.close_classic_find(window, cx);
                }),
            )
            .child(card);
        if cx.reduce_motion() {
            return Some(scrim.into_any_element());
        }
        Some(
            scrim
                .with_animation(
                    ("find-classic-fade", open.open_id),
                    Animation::new(t.motion.fade),
                    |el, delta| el.opacity(FADE_FROM + (1. - FADE_FROM) * delta),
                )
                .into_any_element(),
        )
    }

    fn classic_card(
        &self,
        open: &ClassicOverlay,
        t: &Theme,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let body = match open.tab {
            ClassicTab::General => self.classic_general_tab(open, t, cx),
            ClassicTab::Text => self.classic_text_tab(open, t, cx),
            ClassicTab::Filters | ClassicTab::Saved => classic_placeholder_tab(t),
        };
        div()
            .id("find-classic-dialog")
            .role(Role::Dialog)
            .aria_label(t!("find-classic-title"))
            .test_support()
            .occlude()
            .w(px(DIALOG_WIDTH))
            .max_w_full()
            .max_h(px(DIALOG_MAX_HEIGHT))
            .rounded(t.radii.sheet)
            .border_1()
            .border_color(t.surfaces.card_edge)
            .bg(t.surfaces.sheet)
            .shadow(dialog_shadow(t))
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(self.classic_header(t, cx))
            .child(self.classic_tabs_bar(open.tab, t, cx))
            .child(classic_token_bar(open, t))
            .child(
                div()
                    .id("find-classic-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(t.spacing.xl)
                    .py(t.spacing.md)
                    .child(body),
            )
            .child(self.classic_footer(open, t, cx))
    }

    fn classic_header(&self, t: &Theme, cx: &Context<Self>) -> Div {
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .px(t.spacing.xl)
            .py(t.spacing.md)
            .rounded_t(t.radii.sheet)
            .bg(t.surfaces.sheet)
            .border_b_1()
            .border_color(t.surfaces.card_edge)
            .child(
                div()
                    .text_size(t.typography.body)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.colors.text)
                    .child(t!("find-classic-title")),
            )
            .child(
                IconButton::new(
                    "find-classic-close",
                    IconName::Close,
                    t!("find-classic-close"),
                )
                .on_click(cx.listener(|view, _, window, cx| {
                    view.close_classic_find(window, cx);
                })),
            )
    }

    fn classic_tabs_bar(
        &self,
        active: ClassicTab,
        t: &Theme,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let mut bar = div()
            .id("find-classic-tabs")
            .role(Role::TabList)
            .test_support()
            .flex()
            .flex_none()
            .items_center()
            .gap(t.spacing.xs)
            .px(t.spacing.xl)
            .pt(t.spacing.xs)
            .bg(t.surfaces.field)
            .border_b_1()
            .border_color(t.surfaces.card_edge);
        for tab in ClassicTab::ALL {
            bar = bar.child(self.classic_tab_button(tab, tab == active, t, cx));
        }
        bar
    }

    fn classic_tab_button(
        &self,
        tab: ClassicTab,
        selected: bool,
        t: &Theme,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let raw_label = tab.label();
        let (fg, border) = if selected {
            (t.colors.accent_text, t.colors.accent)
        } else {
            (t.colors.muted, transparent_black())
        };
        let hover = t.colors.hover;
        div()
            .id(tab.id())
            .role(Role::Tab)
            .aria_label(plain_text(&raw_label))
            .aria_selected(selected)
            .test_support()
            .px(t.spacing.md)
            .py(t.spacing.xs)
            .rounded_t(t.radii.sm)
            .border_b_2()
            .border_color(border)
            .text_size(t.typography.small)
            .font_weight(if selected {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::NORMAL
            })
            .text_color(fg)
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .on_click(cx.listener(move |view, _, window, cx| {
                view.select_classic_tab(tab, window, cx);
            }))
            .child(access_label(&raw_label, true))
    }

    fn classic_footer(&self, open: &ClassicOverlay, t: &Theme, cx: &Context<Self>) -> Div {
        let error = open.first_error();
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(t.spacing.md)
            .px(t.spacing.xl)
            .py(t.spacing.md)
            .rounded_b(t.radii.sheet)
            .bg(t.surfaces.field)
            .border_t_1()
            .border_color(t.surfaces.card_edge)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .when_some(error, |slot, msg| slot.child(classic_error_badge(msg, t))),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(t.spacing.sm)
                    .child(
                        Button::new("find-classic-cancel", t!("find-classic-cancel"))
                            .variant(ButtonVariant::Ghost)
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.close_classic_find(window, cx);
                            })),
                    )
                    .child(
                        Button::new("find-classic-start", t!("find-classic-start"))
                            .variant(ButtonVariant::Primary)
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.submit_classic_find(window, cx);
                            })),
                    ),
            )
    }
}

/// Renders the live token preview strip, highlighting the focused field's span via `token_span`.
fn classic_token_bar(open: &ClassicOverlay, t: &Theme) -> Div {
    let text = open.form.to_text();
    let span = open
        .focused_field
        .and_then(|field| open.form.token_span(field));
    let aria = if text.is_empty() {
        t!("find-classic-token-empty")
    } else {
        text.clone()
    };
    let preview = if text.is_empty() {
        div()
            .text_color(t.colors.muted)
            .child(t!("find-classic-token-empty"))
    } else {
        highlighted_token_line(&text, span, t)
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(t.spacing.sm)
        .px(t.spacing.xl)
        .py(t.spacing.xs)
        .bg(t.surfaces.field)
        .border_b_1()
        .border_color(t.surfaces.card_edge)
        .child(
            div()
                .flex_none()
                .text_size(t.typography.tiny)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.colors.muted)
                .child(t!("find-classic-token-label")),
        )
        .child(
            div()
                .id("find-classic-token-preview")
                .role(Role::Status)
                .aria_label(aria)
                .test_support()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .font_family(t.typography.mono_font.clone())
                .text_size(t.typography.small)
                .text_color(t.colors.text)
                .child(preview),
        )
}

/// Splits `text` around `span` so the active field's token draws on the find-hit highlight.
fn highlighted_token_line(text: &str, span: Option<Range<usize>>, t: &Theme) -> Div {
    let Some(range) = span.filter(|r| {
        r.start < r.end && text.is_char_boundary(r.start) && text.is_char_boundary(r.end)
    }) else {
        return div().child(text.to_owned());
    };
    let before = text[..range.start].to_owned();
    let active = text[range.start..range.end].to_owned();
    let after = text[range.end..].to_owned();
    div()
        .flex()
        .items_center()
        .when(!before.is_empty(), |row| row.child(before))
        .child(
            div()
                .px(px(2.))
                .rounded(t.radii.xs)
                .bg(t.find.hit)
                .text_color(t.find.hit_text)
                .font_weight(FontWeight::SEMIBOLD)
                .child(active),
        )
        .when(!after.is_empty(), |row| row.child(after))
}

/// Renders a labelled field group with an optional inline hint and validation error.
pub(super) fn classic_field_group(spec: FieldSpec<'_>, t: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(t.spacing.xxs)
        .child(
            div()
                .text_size(t.typography.small)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.colors.text)
                .child(spec.label.clone()),
        )
        .child(TextField::new(spec.id, spec.input, spec.label))
        .when_some(spec.hint, |col, text| {
            col.child(
                div()
                    .text_size(t.typography.tiny)
                    .text_color(t.colors.muted)
                    .child(text),
            )
        })
        .when_some(spec.error, |col, msg| {
            col.child(classic_inline_error(msg, t))
        })
}

/// Inline field-level validation error text.
pub(super) fn classic_inline_error(message: SharedString, t: &Theme) -> Div {
    div()
        .text_size(t.typography.tiny)
        .text_color(t.find.bad)
        .child(message)
}

fn classic_error_badge(message: SharedString, t: &Theme) -> impl IntoElement {
    div()
        .id("find-classic-error")
        .role(Role::Alert)
        .aria_label(message.clone())
        .test_support()
        .truncate()
        .text_size(t.typography.small)
        .text_color(t.find.bad)
        .child(message)
}

fn classic_placeholder_tab(t: &Theme) -> AnyElement {
    div()
        .py(t.spacing.lg)
        .text_size(t.typography.small)
        .text_color(t.colors.muted)
        .child(t!("find-classic-tab-coming-soon"))
        .into_any_element()
}

fn dialog_shadow(t: &Theme) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: t.shadows.ink.opacity(0.24),
        offset: point(px(0.), px(12.)),
        blur_radius: px(32.),
        spread_radius: px(0.),
        inset: false,
    }]
}
