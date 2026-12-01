//! The floating find bar: query field, case and regex toggles, counter and match navigation.

use std::rc::Rc;

use gpui_kit::base::TestSupportExt;
use gpui_kit::{KeyDownEvent, MouseButton, Role};

use crate::prelude::*;
use crate::primitives::{IconButton, IconName, TextField, TextFieldState, Tooltip, icon};
use crate::tokens::{self, Theme};

const BAR_HEIGHT: f32 = 34.0;
const FIELD_WIDTH: f32 = 180.0;
const FIELD_COMPACT_WIDTH: f32 = 112.0;
const TOGGLE_SIZE: f32 = 24.0;
const ICON_SIZE: f32 = 14.0;

pub(crate) type FindCallback = Rc<dyn Fn(&mut Window, &mut App)>;
pub(crate) type FindKeyHandler = Rc<dyn Fn(&KeyDownEvent, &mut Window, &mut App)>;

/// Visual model for rendering the floating terminal find bar.
pub(crate) struct FindBarModel {
    pub input: Entity<TextFieldState>,
    pub match_case: bool,
    pub use_regex: bool,
    pub count_text: Option<SharedString>,
    pub error: Option<SharedString>,
    pub has_matches: bool,
    pub is_compact: bool,
}

/// Interactive callbacks wired to the floating terminal find bar.
pub(crate) struct FindBarActions {
    pub on_toggle_case: FindCallback,
    pub on_toggle_regex: FindCallback,
    pub on_prev: FindCallback,
    pub on_next: FindCallback,
    pub on_close: FindCallback,
    pub on_capture_key: FindKeyHandler,
}

/// Renders the floating top-right find bar over the terminal grid.
pub(crate) fn render_find_bar(
    model: FindBarModel,
    actions: FindBarActions,
    cx: &App,
) -> AnyElement {
    let t = tokens::current(cx);
    let field_w = if model.is_compact {
        px(FIELD_COMPACT_WIDTH)
    } else {
        px(FIELD_WIDTH)
    };
    let on_capture = Rc::clone(&actions.on_capture_key);
    let status = render_find_status(model.error, model.count_text, t);
    let case_btn = find_toggle_button(
        FindToggleSpec {
            id: "terminal-find-case",
            glyph: "Aa",
            label: navo_l10n::tr("terminal-find-case").into(),
            tip: navo_l10n::tr("terminal-find-case-tip").into(),
            active: model.match_case,
        },
        actions.on_toggle_case,
        t,
    );
    let regex_btn = find_toggle_button(
        FindToggleSpec {
            id: "terminal-find-regex",
            glyph: ".*",
            label: navo_l10n::tr("terminal-find-regex").into(),
            tip: navo_l10n::tr("terminal-find-regex-tip").into(),
            active: model.use_regex,
        },
        actions.on_toggle_regex,
        t,
    );
    let nav = render_find_nav_buttons(
        model.has_matches,
        actions.on_prev,
        actions.on_next,
        actions.on_close,
    );

    div()
        .id("terminal-find-bar")
        .test_support()
        .aria_label(navo_l10n::tr("terminal-find-label"))
        .occlude()
        .flex()
        .items_center()
        .gap(t.spacing.xs)
        .h(px(BAR_HEIGHT))
        .pl(t.spacing.sm)
        .pr(t.spacing.xs)
        .rounded(t.radii.card)
        .bg(t.colors.surface)
        .border_1()
        .border_color(t.colors.line)
        .shadow(t.shadows.menu.clone())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .capture_key_down(move |event, window, cx| on_capture(event, window, cx))
        .child(icon(IconName::Search, px(ICON_SIZE), t.colors.muted))
        .child(div().w(field_w).child(TextField::new(
            "terminal-find-input",
            &model.input,
            navo_l10n::tr("terminal-find-label"),
        )))
        .child(case_btn)
        .child(regex_btn)
        .children(status)
        .children(nav)
        .into_any_element()
}

fn render_find_status(
    error: Option<SharedString>,
    count_text: Option<SharedString>,
    t: &Theme,
) -> Option<AnyElement> {
    if let Some(err) = error {
        return Some(
            div()
                .id("terminal-find-error")
                .role(Role::Status)
                .aria_label(err.clone())
                .test_support()
                .px(t.spacing.xs)
                .text_size(t.typography.small)
                .text_color(t.terminal.mark_fail)
                .child(err)
                .into_any_element(),
        );
    }
    count_text.map(|text| {
        div()
            .id("terminal-find-count")
            .role(Role::Status)
            .aria_label(text.clone())
            .test_support()
            .px(t.spacing.xs)
            .text_size(t.typography.small)
            .text_color(t.colors.muted)
            .child(text)
            .into_any_element()
    })
}

struct FindToggleSpec {
    id: &'static str,
    glyph: &'static str,
    label: SharedString,
    tip: SharedString,
    active: bool,
}

fn find_toggle_button(spec: FindToggleSpec, on_click: FindCallback, t: &Theme) -> AnyElement {
    let hover = t.colors.hover;
    let text_color = if spec.active {
        t.colors.accent_text
    } else {
        t.colors.muted
    };
    let tip = spec.tip;
    div()
        .id(spec.id)
        .role(Role::Button)
        .aria_label(spec.label)
        .aria_selected(spec.active)
        .test_support()
        .flex()
        .items_center()
        .justify_center()
        .w(px(TOGGLE_SIZE))
        .h(px(TOGGLE_SIZE))
        .rounded(t.radii.sm)
        .font_family(t.typography.mono_font.clone())
        .text_size(t.typography.small)
        .text_color(text_color)
        .cursor_pointer()
        .when(spec.active, |d| {
            d.bg(t.colors.selection)
                .border_1()
                .border_color(t.colors.accent)
        })
        .hover(move |style| style.bg(hover))
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .on_click(move |_, window, cx| on_click(window, cx))
        .child(spec.glyph)
        .into_any_element()
}

fn render_find_nav_buttons(
    has_matches: bool,
    on_prev: FindCallback,
    on_next: FindCallback,
    on_close: FindCallback,
) -> [AnyElement; 3] {
    let prev = IconButton::new(
        "terminal-find-prev",
        IconName::ArrowUp,
        navo_l10n::tr("terminal-find-prev-tip"),
    )
    .disabled(!has_matches)
    .on_click(move |_, window, cx| on_prev(window, cx))
    .into_any_element();
    let next = IconButton::new(
        "terminal-find-next",
        IconName::ArrowDown,
        navo_l10n::tr("terminal-find-next-tip"),
    )
    .disabled(!has_matches)
    .on_click(move |_, window, cx| on_next(window, cx))
    .into_any_element();
    let close = IconButton::new(
        "terminal-find-close",
        IconName::X,
        navo_l10n::tr("terminal-find-close-tip"),
    )
    .on_click(move |_, window, cx| on_close(window, cx))
    .into_any_element();
    [prev, next, close]
}
