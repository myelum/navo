//! A modal confirm dialog: title, paths, summary, optional check rows, a typed word and buttons.
mod details;
mod elide;
mod keys;
mod options;
mod rows;
mod sheet;
mod summary;

#[cfg(test)]
mod details_tests;
#[cfg(test)]
mod key_tests;
#[cfg(test)]
mod tests;

use std::rc::Rc;

use gpui_kit::base::{ObservedElement, TestSupportExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    App, Div, ElementId, Entity, FocusHandle, Focusable, FontWeight, InteractiveElement,
    IntoElement, ParentElement, RenderOnce, Role, ScrollHandle, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Subscription, Window, div, px,
};

use crate::dialog_focus::{Stop, focus_ring};
use crate::primitives::{
    Button, ButtonVariant, IconName, TextField, TextFieldState, icon, text_field_state,
};
use crate::tokens::{self, Theme};
pub use details::{DetailRow, Details};
use keys::Keys;
pub use options::{OptionItem, Options};
pub use sheet::Destination;

type Handler = Rc<dyn Fn(&mut Window, &mut App)>;

/// How many of [`ConfirmProps::lines`] the dialog lists; the rest are counted.
pub const SHOWN_LINES: usize = 5;
const LINE_CHARS: usize = 58;
const TITLE_SIZE: f32 = 18.;
const TITLE_LINE_HEIGHT: f32 = 26.;

#[derive(Clone, Debug, PartialEq)]
pub struct ConfirmProps {
    pub title: SharedString,
    pub lines: Vec<SharedString>,
    pub more: u64,
    pub summary: SharedString,
    pub confirm_label: SharedString,
    pub danger: bool,
    pub typed: Option<SharedString>,
    pub mode: Option<SharedString>,
    pub choice: Option<Choice>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub label: SharedString,
    pub on: bool,
}

impl ConfirmProps {
    fn shown(&self) -> &[SharedString] {
        self.lines.get(..SHOWN_LINES).unwrap_or(&self.lines)
    }

    fn hidden(&self) -> u64 {
        let cut = self.lines.len().saturating_sub(SHOWN_LINES);
        self.more
            .saturating_add(u64::try_from(cut).unwrap_or(u64::MAX))
    }
}

#[derive(IntoElement)]
pub struct ConfirmDialog {
    id: ElementId,
    props: ConfirmProps,
    on_confirm: Option<Handler>,
    on_cancel: Option<Handler>,
    on_toggle: Option<Handler>,
    switch: Option<Choice>,
    on_switch: Option<Handler>,
    options: Option<Options>,
    on_pick: Option<options::PickHandler>,
    details: Option<Details>,
    destination: Option<Destination>,
}

impl ConfirmDialog {
    pub fn new(id: impl Into<ElementId>, props: ConfirmProps) -> Self {
        Self {
            id: id.into(),
            props,
            on_confirm: None,
            on_cancel: None,
            on_toggle: None,
            switch: None,
            on_switch: None,
            options: None,
            on_pick: None,
            details: None,
            destination: None,
        }
    }

    pub fn on_confirm(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_confirm = Some(Rc::new(handler));
        self
    }

    pub fn on_cancel(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_cancel = Some(Rc::new(handler));
        self
    }

    pub fn on_toggle(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(handler));
        self
    }
}

struct DialogState {
    root: FocusHandle,
    confirm: FocusHandle,
    cancel: FocusHandle,
    choice: FocusHandle,
    switch: FocusHandle,
    options: FocusHandle,
    /// Whether the details list shows in place of the body, with the focus stops it uses.
    details_open: bool,
    link: FocusHandle,
    list: FocusHandle,
    back: FocusHandle,
    list_scroll: ScrollHandle,
    field: Option<Entity<TextFieldState>>,
    has_started: bool,
    _field_changes: Option<Subscription>,
}

impl DialogState {
    fn new(
        typed: Option<&SharedString>,
        window: &mut Window,
        cx: &mut gpui_kit::Context<Self>,
    ) -> Self {
        let field =
            typed.map(|word| text_field_state(format!("Type {word} to confirm"), window, cx));
        let changes = field
            .as_ref()
            .map(|field| cx.observe(field, |_, _, cx| cx.notify()));
        Self {
            root: cx.focus_handle(),
            confirm: cx.focus_handle(),
            cancel: cx.focus_handle(),
            choice: cx.focus_handle(),
            switch: cx.focus_handle(),
            options: cx.focus_handle(),
            details_open: false,
            link: cx.focus_handle(),
            list: cx.focus_handle(),
            back: cx.focus_handle(),
            list_scroll: ScrollHandle::new(),
            field,
            has_started: false,
            _field_changes: changes,
        }
    }

    fn field_focus(&self, cx: &App) -> Option<FocusHandle> {
        self.field.as_ref().map(|field| field.focus_handle(cx))
    }

    fn first_stop(&self, props: &ConfirmProps, cx: &App) -> FocusHandle {
        match (self.field_focus(cx), props.danger) {
            (Some(field), _) => field,
            (None, true) => self.cancel.clone(),
            (None, false) => self.confirm.clone(),
        }
    }
}

fn is_typed_ok(props: &ConfirmProps, state: &DialogState, cx: &App) -> bool {
    match (&props.typed, &state.field) {
        (Some(word), Some(field)) => field.read(cx).value() == *word,
        (Some(_), None) => false,
        (None, _) => true,
    }
}

fn start_focus(
    state: &Entity<DialogState>,
    props: &ConfirmProps,
    window: &mut Window,
    cx: &mut App,
) {
    let first = state.update(cx, |state, cx| {
        let is_first = !state.has_started;
        state.has_started = true;
        is_first.then(|| state.first_stop(props, cx))
    });
    if let Some(handle) = first {
        window.defer(cx, move |window, cx| window.focus(&handle, cx));
    }
}

fn label(id: impl Into<ElementId>, text: SharedString) -> ObservedElement<Stateful<Div>> {
    spoken_label(id, text.clone(), text)
}

fn spoken_label(
    id: impl Into<ElementId>,
    text: SharedString,
    spoken: SharedString,
) -> ObservedElement<Stateful<Div>> {
    div()
        .id(id)
        .role(Role::Label)
        .aria_label(spoken)
        .test_support()
        .min_w_0()
        .truncate()
        .child(text)
}

/// The title, in the brand face. Only a risky question also gets a warning mark.
fn heading(t: &Theme, props: &ConfirmProps, shown: Option<SharedString>) -> Div {
    let warning = props
        .danger
        .then(|| icon(IconName::TriangleAlert, t.spacing.icon, t.colors.mark));
    let shown = shown.unwrap_or_else(|| props.title.clone());
    div()
        .flex()
        .items_center()
        .gap(t.spacing.md)
        .children(warning)
        .child(
            spoken_label("title", shown, props.title.clone())
                .font_family(t.typography.brand_font.clone())
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(TITLE_SIZE))
                .line_height(px(TITLE_LINE_HEIGHT)),
        )
}

fn paths(t: &Theme, props: &ConfirmProps) -> Div {
    let hidden = props.hidden();
    let lines = props.shown().iter().enumerate().map(|(index, line)| {
        spoken_label(
            ("line", index),
            elide::middle(line, LINE_CHARS).into(),
            line.clone(),
        )
    });
    div()
        .flex()
        .flex_col()
        .gap(t.spacing.xxs)
        .py(t.spacing.sm)
        .px(t.spacing.md)
        .rounded(t.radii.pane)
        .bg(t.colors.rail)
        .font_family(t.typography.mono_font.clone())
        .text_size(t.typography.small)
        .children(lines)
        .when(hidden > 0, |list| {
            list.child(
                label("more", format!("and {hidden} more").into())
                    .font_family(t.typography.ui_font.clone())
                    .text_color(t.colors.muted),
            )
        })
}

fn buttons(t: &Theme, props: &ConfirmProps, keys: &Rc<Keys>, window: &Window) -> Div {
    let variant = if props.danger {
        ButtonVariant::Danger
    } else {
        ButtonVariant::Primary
    };
    let confirm = keys.clone();
    let cancel = keys.clone();
    let confirm_button = Button::new("confirm-button", props.confirm_label.clone())
        .variant(variant)
        .disabled(!keys.can_confirm)
        .on_click(move |_, window, cx| confirm.confirm(window, cx));
    // Enter presses the focused button, so the hint shows only while Confirm holds focus.
    let confirm_button = if keys.confirm.is_focused(window) {
        confirm_button.key_hint("Enter")
    } else {
        confirm_button
    };
    let cancel_button = Button::new("cancel-button", "Cancel")
        .key_hint("Esc")
        .on_click(move |_, window, cx| cancel.cancel(window, cx));
    div()
        .flex()
        .justify_end()
        .gap(t.spacing.xs)
        .child(focus_ring(
            t,
            Stop {
                id: "confirm",
                context: keys::BUTTON,
                handle: &keys.confirm,
                button: confirm_button,
            },
            window,
        ))
        .child(focus_ring(
            t,
            Stop {
                id: "cancel",
                context: keys::BUTTON,
                handle: &keys.cancel,
                button: cancel_button,
            },
            window,
        ))
}

/// What the dialog body draws: the props, the options row, the switch row, the details link and
/// the typed-word field.
struct Parts {
    props: ConfirmProps,
    options: Option<Options>,
    switch: Option<Choice>,
    details: Option<Details>,
    field: Option<Entity<TextFieldState>>,
    destination: Option<Destination>,
}

/// The dialog body under the heading: paths, summary, rows, the details link and the buttons.
fn body(t: &Theme, parts: Parts, keys: &Rc<Keys>, window: &Window) -> Div {
    let Parts {
        props,
        options,
        switch,
        details,
        field,
        destination,
    } = parts;
    let link = details
        .as_ref()
        .and_then(|details| details::link(t, details, keys, window));
    let options = options.and_then(|options| options::options_block(t, options, keys, window));
    div()
        .flex()
        .flex_col()
        .gap(t.spacing.xl)
        .child(paths(t, &props))
        .child(summary::summary_row(t, &props))
        .children(destination.map(|to| sheet::destination_row(t, &to)))
        .children(options)
        .children(link)
        .children(rows::check_rows(
            t,
            (props.choice.clone(), switch),
            keys,
            window,
        ))
        .when_some(field, |dialog, field| {
            dialog.child(TextField::new("typed", &field, "Confirmation word"))
        })
        .child(buttons(t, &props, keys, window))
}

impl RenderOnce for ConfirmDialog {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = tokens::current(cx).clone();
        let props = self.props.clone();
        let state = window.use_keyed_state(self.id.clone(), cx, |window, cx| {
            DialogState::new(props.typed.as_ref(), window, cx)
        });
        start_focus(&state, &props, window, cx);
        let id = self.id.clone();
        let current = state.read(cx);
        let can_confirm = is_typed_ok(&props, current, cx);
        let root = current.root.clone();
        let parts = Parts {
            props: props.clone(),
            options: self.options.clone(),
            switch: self.switch.clone(),
            details: self.details.clone(),
            field: current.field.clone(),
            destination: self.destination.clone(),
        };
        let shown_title = parts.destination.as_ref().map(|to| to.heading.clone());
        let keys = Rc::new(keys::keys_for(self, &state, can_confirm, cx));
        let inner = match parts.details.as_ref().filter(|_| keys.details.open) {
            Some(details) => {
                details::panel(&t, details, &keys, window).map(IntoElement::into_any_element)
            }
            None => Some(body(&t, parts, &keys, window).into_any_element()),
        };
        let dialog = keys::register(div().id(id.clone()).track_focus(&root), &keys)
            .role(Role::AlertDialog)
            .aria_label(props.title.clone())
            .test_support()
            .flex()
            .flex_col()
            .gap(t.spacing.xl)
            .text_color(t.colors.text)
            .font_family(t.typography.ui_font.clone())
            .text_size(t.typography.body)
            .child(heading(&t, &props, shown_title))
            .children(inner);
        sheet::rise(&t, &id, sheet::surface(dialog, &t), cx)
    }
}
