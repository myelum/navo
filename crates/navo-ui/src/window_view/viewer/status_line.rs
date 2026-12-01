//! The F3 status line under the text view and editor: state, problem count, position, line ends,
//! encoding and language. The body supplies the model; each item runs an existing command.

use gpui_kit::assets::IconName;
use gpui_kit::base::TestSupportExt;
use gpui_kit::{Action, ClickEvent, FocusHandle, Role};
use navo_core::encoding::TextEncoding;
use navo_l10n::{t, tr};

use super::editor::EditorView;
use super::encoding::encoding_button;
use super::keys::NextProblem;
use super::language::labelled_language_button;
use super::{ChooseEncoding, EditFile, OpenGoTo, SaveFile, Viewer};
use crate::format;
use crate::prelude::*;
use crate::primitives::{Button, ButtonVariant};
use crate::tokens::Theme;

// Slot widths in multiples of the small text size, so they follow the UI scale.
const STATE_EMS: f32 = 9.;
const POSITION_EMS: f32 = 11.;
const LINE_ENDS_EMS: f32 = 4.5;
const ENCODING_EMS: f32 = 10.;
const LANGUAGE_EMS: f32 = 9.;

/// Where the document stands against the file on disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DocState {
    /// Not editing; `can_edit` is false when the file only opens for reading.
    ReadOnly { can_edit: bool },
    /// Editing with nothing changed or saved yet.
    Editing,
    /// Changes that are not on disk yet.
    Unsaved,
    /// Saved while open here; the value is the saved file's write time in ms, when known.
    Saved(Option<i64>),
}

/// What the status line shows for the active document.
#[derive(Clone, Debug)]
pub struct Status {
    pub state: DocState,
    /// Lint errors and warnings; both zero hides the item.
    pub problems: (usize, usize),
    /// The cursor's 1-based line and column.
    pub position: (u32, u32),
    pub line_ends: SharedString,
    pub encoding: TextEncoding,
    pub language: SharedString,
}

impl Viewer {
    /// Reads the line's model from the body; keeps the last one while the file is read again.
    pub(super) fn refresh_status(&mut self, cx: &App) {
        match &self.body {
            Some(body) => self.status = body.status(cx),
            // No body and nothing being read: the load failed, so the old facts are stale.
            None if self.opening.is_none() => self.status = None,
            None => {}
        }
    }
}

/// A click handler that runs `action` from the body's focus, so editor and viewer handlers see it.
fn runs(
    focus: Option<&FocusHandle>,
    action: Box<dyn Action>,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let focus = focus.cloned();
    move |event, window, cx| {
        // The second click of a double-click does nothing: a repeated Save confirms an overwrite.
        let Some(focus) = focus.as_ref().filter(|_| event.click_count() <= 1) else {
            return;
        };
        window.focus(focus, cx);
        focus.dispatch_action(action.as_ref(), window, cx);
    }
}

/// A slot of fixed width, so the items beside it never move when its value changes.
fn slot(t: &Theme, ems: f32, child: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_none()
        .w(t.typography.small * ems)
        .overflow_hidden()
        .child(child)
}

fn item(id: &'static str, label: impl Into<SharedString>) -> Button {
    Button::new(id, label).variant(ButtonVariant::Ghost)
}

fn saved_label(at_ms: Option<i64>) -> SharedString {
    match at_ms.and_then(|at| format::clock_in(at, &chrono::Local)) {
        Some(time) => t!("viewer-status-saved-at", time = time).into(),
        None => tr("viewer-status-saved").into(),
    }
}

/// The state pill: "Read-only" starts editing and "Unsaved" saves; the others only report.
fn state_item(t: &Theme, state: DocState, focus: Option<&FocusHandle>) -> Div {
    let id = "status-state";
    let button = match state {
        DocState::ReadOnly { can_edit } => {
            let button = item(id, tr("viewer-status-read-only")).icon(IconName::Lock);
            if can_edit {
                button
                    .tooltip(tr("viewer-status-edit-tooltip"))
                    .on_click(runs(focus, Box::new(EditFile)))
            } else {
                button
            }
        }
        DocState::Unsaved => item(id, tr("viewer-status-unsaved"))
            .icon(IconName::Pencil)
            .tooltip(tr("viewer-status-save-tooltip"))
            .on_click(runs(focus, Box::new(SaveFile))),
        DocState::Editing => item(id, tr("viewer-status-editing")).icon(IconName::Pencil),
        DocState::Saved(at_ms) => item(id, saved_label(at_ms)).icon(IconName::Check),
    };
    let fill = match state {
        DocState::Editing | DocState::Unsaved => t.colors.warn.opacity(0.18),
        DocState::ReadOnly { .. } | DocState::Saved(_) => t.colors.hover,
    };
    slot(t, STATE_EMS, button).rounded(t.radii.sm).bg(fill)
}

/// The lint count, absent when there is none; a click moves to the next problem.
fn problems_item(
    t: &Theme,
    counts: (usize, usize),
    focus: Option<&FocusHandle>,
) -> Option<impl IntoElement> {
    let count = EditorView::problem_count(t, counts)?;
    let hover = t.colors.hover;
    Some(
        div()
            .id("status-problems")
            .role(Role::Button)
            .aria_label(tr("viewer-status-problems-label"))
            .test_support()
            .flex_none()
            .px(t.spacing.sm)
            .rounded(t.radii.sm)
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .on_click(runs(focus, Box::new(NextProblem)))
            .child(count),
    )
}

/// Draws the line for `status`. `focus` is the body's, absent while the file is read again.
/// The items right of the spacer sit in fixed slots; only the problem count may come and go.
pub(super) fn status_line(
    t: &Theme,
    status: &Status,
    focus: Option<&FocusHandle>,
) -> impl IntoElement {
    let (row, column) = status.position;
    let position = item(
        "status-position",
        t!("viewer-status-position", line = row, column = column),
    )
    .tooltip(tr("viewer-status-position-tooltip"))
    .on_click(runs(focus, Box::new(OpenGoTo)));
    let line_ends = item("status-eol", status.line_ends.clone())
        .disabled(matches!(status.state, DocState::ReadOnly { .. }))
        .tooltip(tr("viewer-status-line-ends-tooltip"))
        .on_click(runs(focus, Box::new(ChooseEncoding)));
    let language = labelled_language_button(status.language.clone());
    div()
        .id("status-line")
        .test_support()
        .flex()
        .flex_none()
        .items_center()
        .gap(t.spacing.xxs)
        .px(t.spacing.md)
        .h(t.spacing.status_height)
        .overflow_hidden()
        .border_t_1()
        .border_color(t.colors.line)
        .bg(t.colors.rail)
        .text_color(t.colors.muted)
        .text_size(t.typography.small)
        .child(state_item(t, status.state, focus))
        .child(div().flex_1())
        .children(problems_item(t, status.problems, focus))
        .child(slot(t, POSITION_EMS, position))
        .child(slot(t, LINE_ENDS_EMS, line_ends))
        .child(slot(t, ENCODING_EMS, encoding_button(status.encoding)))
        .child(slot(t, LANGUAGE_EMS, language))
}
