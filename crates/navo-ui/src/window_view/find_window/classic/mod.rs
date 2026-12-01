//! Classic Find overlay state, input synchronization, validation, and keyboard routing.

mod filters;
mod general;
mod saved;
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
    Ext,
    Size,
    Modified,
    Attrs,
    SaveName,
}

impl InputKind {
    fn field(self) -> Option<ClassicField> {
        match self {
            Self::Names => Some(ClassicField::Names),
            Self::FolderAdd => Some(ClassicField::Folders),
            Self::Depth => Some(ClassicField::Depth),
            Self::Text => Some(ClassicField::Text),
            Self::Hex => Some(ClassicField::Hex),
            Self::Ext => Some(ClassicField::Ext),
            Self::Size => Some(ClassicField::Size),
            Self::Modified => Some(ClassicField::Modified),
            Self::Attrs => Some(ClassicField::Attrs),
            Self::SaveName => None,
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
    pub(super) ext: Entity<TextFieldState>,
    pub(super) size: Entity<TextFieldState>,
    pub(super) modified: Entity<TextFieldState>,
    pub(super) attrs: Entity<TextFieldState>,
    pub(super) save_name: Entity<TextFieldState>,
}

impl ClassicInputs {
    fn new(window: &mut Window, cx: &mut App) -> Self {
        Self {
            names: text_field_state(t!("find-classic-names-placeholder"), window, cx),
            folder_add: text_field_state(t!("find-classic-folder-add-placeholder"), window, cx),
            depth: text_field_state(t!("find-classic-depth-placeholder"), window, cx),
            text: text_field_state(t!("find-classic-text-placeholder"), window, cx),
            hex: text_field_state(t!("find-classic-hex-placeholder"), window, cx),
            ext: text_field_state(t!("find-classic-ext-placeholder"), window, cx),
            size: text_field_state(t!("find-classic-size-placeholder"), window, cx),
            modified: text_field_state(t!("find-classic-modified-placeholder"), window, cx),
            attrs: text_field_state(t!("find-classic-attrs-placeholder"), window, cx),
            save_name: text_field_state(t!("find-classic-save-name-placeholder"), window, cx),
        }
    }

    fn entries(&self) -> [(InputKind, &Entity<TextFieldState>); 10] {
        [
            (InputKind::Names, &self.names),
            (InputKind::FolderAdd, &self.folder_add),
            (InputKind::Depth, &self.depth),
            (InputKind::Text, &self.text),
            (InputKind::Hex, &self.hex),
            (InputKind::Ext, &self.ext),
            (InputKind::Size, &self.size),
            (InputKind::Modified, &self.modified),
            (InputKind::Attrs, &self.attrs),
            (InputKind::SaveName, &self.save_name),
        ]
    }

    /// Populates every form text field from a loaded [`ClassicForm`].
    pub(super) fn fill_from_form(&self, form: &ClassicForm, window: &mut Window, cx: &mut App) {
        let depth = form.depth.map(|d| d.to_string()).unwrap_or_default();
        let pairs = [
            (&self.names, form.names.clone()),
            (&self.depth, depth),
            (&self.text, form.text.clone()),
            (&self.hex, form.hex.clone()),
            (&self.ext, form.ext.clone()),
            (&self.size, form.size.clone()),
            (&self.modified, form.modified.clone()),
            (&self.attrs, form.attrs.clone()),
        ];
        for (input, value) in pairs {
            input.update(cx, |field, cx| field.set_value(value, window, cx));
        }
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
    saved: saved::SavedState,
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
    /// Returns whether the Classic Find modal overlay is currently open.
    pub(in crate::window_view) fn is_classic_find_open(&self) -> bool {
        self.find.classic.is_some()
    }

    /// Opens the Classic Find overlay, pre-populating "Search in" with the active pane's folder.
    pub(in crate::window_view) fn open_classic_find(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let blocked = self.find.classic.is_some()
            || self.prompt.is_some()
            || self.own_pending_op().is_some()
            || self.is_multi_rename_open()
            || self.settings.is_open()
            || self.command_center.is_open();
        if blocked {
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
            saved: saved::SavedState::default(),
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
            ClassicTab::Filters => {
                open.focused_field = Some(ClassicField::Ext);
                open.inputs.ext.read(cx).focus_handle(cx)
            }
            ClassicTab::Saved => {
                open.focused_field = None;
                open.inputs.save_name.read(cx).focus_handle(cx)
            }
        };
        window.focus(&target, cx);
        if tab == ClassicTab::Saved {
            self.load_classic_saved(window, cx);
        }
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
        open.form.ext = open.inputs.ext.read(cx).value().trim().to_owned();
        open.form.size = open.inputs.size.read(cx).value().trim().to_owned();
        open.form.modified = open.inputs.modified.read(cx).value().trim().to_owned();
        open.form.attrs = open.inputs.attrs.read(cx).value().trim().to_owned();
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
        let active_tab = self.find.classic.as_ref().map(|open| open.tab);
        match active_tab {
            Some(ClassicTab::Text) => {
                let field = match key {
                    "c" => Some(ClassicField::Case),
                    "e" => Some(ClassicField::Regex),
                    "w" => Some(ClassicField::Word),
                    "n" => Some(ClassicField::Not),
                    _ => None,
                };
                if let Some(field) = field {
                    self.toggle_classic_text_flag(field, cx);
                    return true;
                }
                false
            }
            Some(ClassicTab::Filters) => {
                let field = match key {
                    "a" => Some(ClassicField::Archives),
                    "i" => Some(ClassicField::GitOff),
                    "d" => Some(ClassicField::Docs),
                    _ => None,
                };
                if let Some(field) = field {
                    self.toggle_classic_filter_flag(field, cx);
                    return true;
                }
                false
            }
            _ => false,
        }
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
                            open.focused_field = kind.field();
                            cx.notify();
                        }
                    }
                    InputEvent::Change if kind != InputKind::SaveName => view.sync_classic_form(cx),
                    InputEvent::Change | InputEvent::Blur => {}
                    InputEvent::PressEnter { .. } => match kind {
                        InputKind::SaveName => view.save_current_classic_search(window, cx),
                        InputKind::FolderAdd if view.add_classic_folder_if_typed(window, cx) => {}
                        _ => view.submit_classic_find(window, cx),
                    },
                },
            )
        })
        .collect()
}
