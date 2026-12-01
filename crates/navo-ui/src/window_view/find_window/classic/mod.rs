//! Classic Find overlay state, input synchronization, validation, and keyboard routing.

mod general;
mod text;
mod view;

use gpui_kit::component::input::InputEvent;
use gpui_kit::{FocusHandle, Focusable, KeyDownEvent, Subscription};
use navo_core::Location;
use navo_l10n::t;

use crate::find_results::classic::{ClassicField, ClassicForm};
use crate::prelude::*;
use crate::primitives::{TextFieldState, text_field_state};
use crate::window_view::NavoWindow;

/// Active tab inside the Classic Find dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ClassicTab {
    General,
    Text,
    Filters,
    Saved,
}

impl ClassicTab {
    pub(super) const ALL: [Self; 4] = [Self::General, Self::Text, Self::Filters, Self::Saved];

    pub(super) fn id(self) -> &'static str {
        match self {
            Self::General => "find-classic-tab-general",
            Self::Text => "find-classic-tab-text",
            Self::Filters => "find-classic-tab-filters",
            Self::Saved => "find-classic-tab-saved",
        }
    }

    pub(super) fn label(self) -> String {
        match self {
            Self::General => t!("find-classic-tab-general"),
            Self::Text => t!("find-classic-tab-text"),
            Self::Filters => t!("find-classic-tab-filters"),
            Self::Saved => t!("find-classic-tab-saved"),
        }
    }
}

/// Identifies a text field in [`ClassicInputs`] so change and Enter events route cleanly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InputKind {
    Names,
    FolderAdd,
    Depth,
    Text,
    Hex,
}

impl InputKind {
    fn field(self) -> ClassicField {
        match self {
            Self::Names => ClassicField::Names,
            Self::FolderAdd => ClassicField::Folders,
            Self::Depth => ClassicField::Depth,
            Self::Text => ClassicField::Text,
            Self::Hex => ClassicField::Hex,
        }
    }
}

/// Text inputs owned by an open Classic Find overlay.
pub(super) struct ClassicInputs {
    pub(super) names: Entity<TextFieldState>,
    pub(super) folder_add: Entity<TextFieldState>,
    pub(super) depth: Entity<TextFieldState>,
    pub(super) text: Entity<TextFieldState>,
    pub(super) hex: Entity<TextFieldState>,
}

impl ClassicInputs {
    fn new(window: &mut Window, cx: &mut App) -> Self {
        Self {
            names: text_field_state(t!("find-classic-names-placeholder"), window, cx),
            folder_add: text_field_state(t!("find-classic-folder-add-placeholder"), window, cx),
            depth: text_field_state(t!("find-classic-depth-placeholder"), window, cx),
            text: text_field_state(t!("find-classic-text-placeholder"), window, cx),
            hex: text_field_state(t!("find-classic-hex-placeholder"), window, cx),
        }
    }

    fn entries(&self) -> [(InputKind, &Entity<TextFieldState>); 5] {
        [
            (InputKind::Names, &self.names),
            (InputKind::FolderAdd, &self.folder_add),
            (InputKind::Depth, &self.depth),
            (InputKind::Text, &self.text),
            (InputKind::Hex, &self.hex),
        ]
    }

    fn any_focused(&self, window: &Window, cx: &App) -> bool {
        self.entries()
            .into_iter()
            .any(|(_, input)| input.read(cx).focus_handle(cx).is_focused(window))
    }
}

/// Live UI state while the Classic Find overlay is open in [`NavoWindow`].
pub(super) struct ClassicOverlay {
    pub(super) open_id: u64,
    pub(super) tab: ClassicTab,
    pub(super) base: Location,
    pub(super) form: ClassicForm,
    pub(super) focused_field: Option<ClassicField>,
    pub(super) inputs: ClassicInputs,
    pub(super) errors: Vec<(ClassicField, String)>,
    pub(super) depth_error: Option<SharedString>,
    pub(super) focus: FocusHandle,
    _subs: Vec<Subscription>,
}

impl ClassicOverlay {
    /// Returns the first validation error attached to `field`, if any.
    pub(super) fn field_error(&self, field: ClassicField) -> Option<SharedString> {
        if field == ClassicField::Depth
            && let Some(err) = &self.depth_error
        {
            return Some(err.clone());
        }
        self.errors
            .iter()
            .find(|(owner, _)| *owner == field)
            .map(|(_, msg)| SharedString::from(msg.clone()))
    }

    /// Returns the first validation error across the entire form for the footer summary.
    pub(super) fn first_error(&self) -> Option<SharedString> {
        self.depth_error
            .clone()
            .or_else(|| self.errors.first().map(|(_, msg)| msg.clone().into()))
    }
}

impl NavoWindow {
    /// Opens the Classic Find overlay, pre-populating "Search in" with the active pane's folder.
    pub(in crate::window_view) fn open_classic_find(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.find.classic.is_some() {
            return;
        }
        let base = self.browser.state().active_tab().base_or_location().clone();
        let form = ClassicForm {
            folders: vec![base.as_str().to_owned()],
            ..ClassicForm::default()
        };
        let inputs = ClassicInputs::new(window, cx);
        let subs = watch_classic_inputs(&inputs, window, cx);
        let focus = cx.focus_handle();
        let initial_focus = inputs.names.read(cx).focus_handle(cx);
        let open_id = self.find.next_classic_id();
        self.find.classic = Some(ClassicOverlay {
            open_id,
            tab: ClassicTab::General,
            base,
            form,
            focused_field: Some(ClassicField::Names),
            inputs,
            errors: Vec::new(),
            depth_error: None,
            focus,
            _subs: subs,
        });
        window.focus(&initial_focus, cx);
        cx.notify();
    }

    /// Closes the Classic Find overlay cleanly and restores active pane focus.
    pub(super) fn close_classic_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.classic.take().is_none() {
            return;
        }
        self.focus_core_pane(window, cx);
        cx.notify();
    }

    /// Switches to `tab` and places focus on its primary field or the overlay root.
    pub(super) fn select_classic_tab(
        &mut self,
        tab: ClassicTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self.find.classic.as_mut() else {
            return;
        };
        open.tab = tab;
        let target = match tab {
            ClassicTab::General => {
                open.focused_field = Some(ClassicField::Names);
                open.inputs.names.read(cx).focus_handle(cx)
            }
            ClassicTab::Text => {
                open.focused_field = Some(ClassicField::Text);
                open.inputs.text.read(cx).focus_handle(cx)
            }
            ClassicTab::Filters | ClassicTab::Saved => {
                open.focused_field = None;
                open.focus.clone()
            }
        };
        window.focus(&target, cx);
        cx.notify();
    }

    /// Syncs [`ClassicForm`] from text inputs and refreshes inline validation errors.
    pub(super) fn sync_classic_form(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.find.classic.as_mut() else {
            return;
        };
        open.form.names = open.inputs.names.read(cx).value().trim().to_owned();
        open.form.text = open.inputs.text.read(cx).value().to_string();
        open.form.hex = open.inputs.hex.read(cx).value().trim().to_owned();
        let depth_raw = open.inputs.depth.read(cx).value().trim().to_owned();
        if depth_raw.is_empty() {
            open.form.depth = None;
            open.depth_error = None;
        } else if let Ok(depth) = depth_raw.parse::<u32>() {
            open.form.depth = Some(depth);
            open.depth_error = None;
        } else {
            open.form.depth = None;
            open.depth_error = Some(t!("find-classic-depth-invalid").into());
        }
        open.errors = open.form.to_query().err().unwrap_or_default();
        cx.notify();
    }

    /// Validates the form, opens a new tab in [`FindHost`] and activates the results window.
    pub(super) fn submit_classic_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_classic_form(cx);
        let Some(open) = self.find.classic.as_mut() else {
            return;
        };
        if open.depth_error.is_some() || !open.errors.is_empty() {
            cx.notify();
            return;
        }
        let text = open.form.to_text();
        let base = open.base.clone();
        self.find.classic = None;
        let walk = self.command_center.content_source.walk();
        self.find.add_tab(text, base, walk, cx);
        self.open_find(window, cx);
        cx.notify();
    }

    /// Handles keyboard shortcuts (Esc, Enter, Alt+letter) inside the Classic Find overlay.
    pub(super) fn classic_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        if ks.key == "escape" {
            cx.stop_propagation();
            self.close_classic_find(window, cx);
            return;
        }
        if ks.modifiers.alt
            && !ks.modifiers.control
            && !ks.modifiers.platform
            && self.classic_alt_key(ks.key.as_str(), window, cx)
        {
            cx.stop_propagation();
            return;
        }
        let plain_enter = ks.key == "enter"
            && !ks.modifiers.control
            && !ks.modifiers.alt
            && !ks.modifiers.shift
            && !ks.modifiers.platform;
        if plain_enter
            && self
                .find
                .classic
                .as_ref()
                .is_some_and(|open| !open.inputs.any_focused(window, cx))
        {
            cx.stop_propagation();
            self.submit_classic_find(window, cx);
        }
    }

    /// Dispatches Alt+letter access keys for tabs and active-tab toggles.
    fn classic_alt_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let tab = match key {
            "g" => Some(ClassicTab::General),
            "t" => Some(ClassicTab::Text),
            "f" => Some(ClassicTab::Filters),
            "s" => Some(ClassicTab::Saved),
            _ => None,
        };
        if let Some(tab) = tab {
            self.select_classic_tab(tab, window, cx);
            return true;
        }
        let on_text = self
            .find
            .classic
            .as_ref()
            .is_some_and(|open| open.tab == ClassicTab::Text);
        if !on_text {
            return false;
        }
        let flag = match key {
            "c" => Some(ClassicField::Case),
            "e" => Some(ClassicField::Regex),
            "w" => Some(ClassicField::Word),
            "n" => Some(ClassicField::Not),
            _ => None,
        };
        let Some(field) = flag else {
            return false;
        };
        self.toggle_classic_text_flag(field, cx);
        true
    }
}

/// Subscribes to change, focus, and Enter events on every Classic Find text field.
fn watch_classic_inputs(
    inputs: &ClassicInputs,
    window: &mut Window,
    cx: &mut Context<NavoWindow>,
) -> Vec<Subscription> {
    inputs
        .entries()
        .into_iter()
        .map(|(kind, input)| {
            cx.subscribe_in(
                input,
                window,
                move |view, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Focus => {
                        if let Some(open) = view.find.classic.as_mut() {
                            open.focused_field = Some(kind.field());
                            cx.notify();
                        }
                    }
                    InputEvent::Change => view.sync_classic_form(cx),
                    InputEvent::PressEnter { .. } => {
                        if kind == InputKind::FolderAdd
                            && view.add_classic_folder_if_typed(window, cx)
                        {
                            return;
                        }
                        view.submit_classic_find(window, cx);
                    }
                    InputEvent::Blur => {}
                },
            )
        })
        .collect()
}

// Pins the entry point until the Alt+F7 route calls it directly.
const _: fn(&mut NavoWindow, &mut Window, &mut Context<NavoWindow>) = NavoWindow::open_classic_find;
