//! Focus stops, Tab/Shift+Tab ordering (`dialog_focus::cycle`), and focus rings for Settings.

use gpui_kit::base::{ObservedElement, TestSupportExt};
use gpui_kit::{ElementId, Entity, FocusHandle, Stateful, transparent_black};

use super::SettingsBody;
use super::fields::Field;
use super::fold;
use super::inspector::Layout;
use super::picker;
use crate::dialog_focus;
use crate::prelude::*;
use crate::primitives::popup_menu::PopupMenu;
use crate::tokens::Theme;

/// Result of stepping backward (`Shift+Tab`) inside Settings.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum BackStep {
    /// Focus moved within the current page's stops (or stayed in Find).
    Moved,
    /// Focus was on the list row (or Shortcuts) and should step to the previous page.
    PreviousPage,
}

/// Keyed focus handle for the changed-filter chip in the Settings header.
pub(super) fn changed_chip(window: &mut Window, cx: &mut App) -> FocusHandle {
    window
        .use_keyed_state("settings-changed-chip-focus", cx, |_, cx| {
            cx.focus_handle().tab_stop(true).tab_index(1)
        })
        .read(cx)
        .clone()
}

/// Keyed focus handle for the inspector's Reset button stop.
pub(super) fn reset_handle(window: &mut Window, cx: &mut App) -> FocusHandle {
    window
        .use_keyed_state("settings-inspector-reset-focus", cx, |_, cx| {
            cx.focus_handle()
        })
        .read(cx)
        .clone()
}

/// Keyed focus handle for the inspector's Open-the-line button stop.
pub(super) fn locate_handle(window: &mut Window, cx: &mut App) -> FocusHandle {
    window
        .use_keyed_state("settings-inspector-locate-focus", cx, |_, cx| {
            cx.focus_handle()
        })
        .read(cx)
        .clone()
}

/// Keyed focus handle for a single advanced setting entry in a fold inspector.
pub(super) fn fold_handle(field: Field, window: &mut Window, cx: &mut App) -> FocusHandle {
    window
        .use_keyed_state(
            ("settings-inspector-advanced-focus", field.index()),
            cx,
            |_, cx| cx.focus_handle(),
        )
        .read(cx)
        .clone()
}

/// Focus handles for the active inspector items of the currently focused row.
#[derive(Clone)]
pub(super) struct InspectorStops {
    pub reset: FocusHandle,
    pub locate: FocusHandle,
    pub fold_items: Vec<(Field, FocusHandle)>,
    pub active: Vec<FocusHandle>,
}

impl InspectorStops {
    /// Collects the keyed focus handles for the focused row's interactive inspector items.
    pub(super) fn collect(body: &SettingsBody, window: &mut Window, cx: &mut App) -> Self {
        let reset = reset_handle(window, cx);
        let locate = locate_handle(window, cx);
        if body.shortcuts.is_some() {
            return Self {
                reset,
                locate,
                fold_items: Vec::new(),
                active: Vec::new(),
            };
        }
        let filter = body.effective_filter();
        if fold::group_of_fold(body.row).is_some() && filter.is_empty() {
            let fold_items: Vec<(Field, FocusHandle)> = fold::fold_fields(&filter, body.row)
                .into_iter()
                .map(|field| (field, fold_handle(field, window, cx)))
                .collect();
            let active = fold_items.iter().map(|(_, h)| h.clone()).collect();
            return Self {
                reset,
                locate,
                fold_items,
                active,
            };
        }
        let mut active = Vec::new();
        if !body.diagnostics_open_selected()
            && let Some(spec) = body.shown_spec_for(&filter)
        {
            if body.values.is_changed(spec.field) {
                active.push(reset.clone());
            }
            active.push(locate.clone());
        }
        Self {
            reset,
            locate,
            fold_items: Vec::new(),
            active,
        }
    }

    pub(super) fn fold_handle(&self, field: Field) -> Option<&FocusHandle> {
        self.fold_items
            .iter()
            .find(|(item, _)| *item == field)
            .map(|(_, handle)| handle)
    }
}

/// Shared keyed handles collected once at the `SettingsContent` root so header, body, picker,
/// and inspector all track the exact same `FocusHandle` instances.
#[derive(Clone)]
pub(super) struct Handles {
    pub changed: FocusHandle,
    pub picker: Entity<PopupMenu>,
    pub inspector: InspectorStops,
}

impl Handles {
    pub(super) fn collect(body: &SettingsBody, window: &mut Window, cx: &mut App) -> Self {
        Self {
            changed: changed_chip(window, cx),
            picker: picker::state(window, cx),
            inspector: InspectorStops::collect(body, window, cx),
        }
    }
}

/// Explicit Tab stop sequence for the Settings window (D162.9):
/// Find → changed chip (when visible) → page picker (narrow) → list row → inspector items.
#[derive(Clone)]
pub(super) struct Stops {
    pub find: Option<FocusHandle>,
    pub picker: Option<FocusHandle>,
    pub row: Option<FocusHandle>,
    pub inspector: Vec<FocusHandle>,
    pub ordered: Vec<FocusHandle>,
}

impl Stops {
    /// Collects the active Settings Tab stops in exact D162.9 order.
    pub(super) fn collect(
        body: &SettingsBody,
        layout: Layout,
        handles: &Handles,
        cx: &App,
    ) -> Self {
        let find = (body.shortcuts.is_none())
            .then(|| body.find_focus.clone())
            .flatten();
        let changed = (body.values.changed_count() > 0).then(|| handles.changed.clone());
        let picker = (layout == Layout::Narrow).then(|| handles.picker.read(cx).anchor().clone());
        let row = body
            .shortcuts
            .is_none()
            .then(|| body.focus.clone())
            .flatten();
        let mut ordered = Vec::new();
        if let Some(handle) = &find {
            ordered.push(handle.clone());
        }
        if let Some(handle) = &changed {
            ordered.push(handle.clone());
        }
        if let Some(handle) = &picker {
            ordered.push(handle.clone());
        }
        if let Some(handle) = &row {
            ordered.push(handle.clone());
        }
        ordered.extend(handles.inspector.active.iter().cloned());
        Self {
            find,
            picker,
            row,
            inspector: handles.inspector.active.clone(),
            ordered,
        }
    }

    /// Steps one stop forward or backward from the narrow page picker without changing pages.
    pub(super) fn step_from_picker(&self, forward: bool, window: &mut Window, cx: &mut App) {
        let Some(picker) = &self.picker else {
            return;
        };
        let Some(index) = self.ordered.iter().position(|stop| stop == picker) else {
            window.focus(picker, cx);
            return;
        };
        let target = if forward {
            self.ordered.get(index + 1).unwrap_or(picker)
        } else {
            index
                .checked_sub(1)
                .and_then(|prev| self.ordered.get(prev))
                .unwrap_or(picker)
        };
        window.focus(target, cx);
    }

    /// Moves forward one stop; returns `false` when at the last stop so the caller advances
    /// to the next page's row.
    pub(super) fn step_forward(&self, window: &mut Window, cx: &mut App) -> bool {
        let Some(current) = self.ordered.iter().position(|stop| stop.is_focused(window)) else {
            return false;
        };
        if current + 1 >= self.ordered.len() {
            return false;
        }
        dialog_focus::cycle(&self.ordered, true, window, cx);
        true
    }

    /// Moves backward one stop: no-op in Find, previous page from the list row, otherwise
    /// steps back through `ordered` via `dialog_focus::cycle`.
    pub(super) fn step_backward(&self, window: &mut Window, cx: &mut App) -> BackStep {
        if self.find.as_ref().is_some_and(|h| h.is_focused(window)) {
            return BackStep::Moved;
        }
        if self.row.as_ref().is_some_and(|h| h.is_focused(window)) {
            return BackStep::PreviousPage;
        }
        match self.ordered.iter().position(|stop| stop.is_focused(window)) {
            Some(index) if index > 0 => {
                dialog_focus::cycle(&self.ordered, false, window, cx);
                BackStep::Moved
            }
            Some(_) => BackStep::Moved,
            None => BackStep::PreviousPage,
        }
    }

    /// If focus is currently on an inspector item, returns focus to the list row.
    pub(super) fn return_from_inspector(&self, window: &mut Window, cx: &mut App) -> bool {
        if self.inspector.iter().any(|h| h.is_focused(window))
            && let Some(row) = &self.row
        {
            window.focus(row, cx);
            return true;
        }
        false
    }
}

/// Draws a focus ring matching `dialog_focus::focus_ring` around a non-Button focus stop.
pub(super) fn ring(
    t: &Theme,
    id: impl Into<ElementId>,
    is_focused: bool,
    child: impl IntoElement,
) -> ObservedElement<Stateful<Div>> {
    let color = if is_focused {
        t.colors.accent
    } else {
        transparent_black()
    };
    div()
        .id(id)
        .test_support()
        .p(px(2.))
        .rounded(t.radii.lg)
        .border_2()
        .border_color(color)
        .child(child)
}
