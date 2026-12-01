//! The F3 status line under the text view and editor: path, state, problem count, position, line
//! ends, encoding and language. The body supplies the model; the window adds the path and clicks.

use std::rc::Rc;

use gpui_kit::base::TestSupportExt;
use gpui_kit::component::WindowExt as _;
use gpui_kit::{Action, FocusHandle, Role};
use navo_core::encoding::TextEncoding;
use navo_l10n::{t, tr};

use super::editor::EditorView;
use super::encoding::encoding_button;
use super::keys::NextProblem;
use super::language::labelled_language_button;
use super::{ChooseEncoding, EditFile, OpenGoTo, Viewer};
use crate::format;
use crate::pane_chrome::{CHEVRON, PathSegment, hidden_crumbs, path_segments};
use crate::prelude::*;
use crate::primitives::fit::Fit;
use crate::primitives::{Button, ButtonVariant, IconName, Tooltip, icon};
use crate::tokens::Theme;
use crate::window_view::NavoWindow;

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

/// Opens the path step with the given index.
type OpenStep = Rc<dyn Fn(&usize, &mut Window, &mut App)>;
/// The window's handler for a click on "Unsaved".
type SaveClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// What the window adds to the model: the body's focus, the path and what the line's own clicks do.
struct Wiring {
    /// The body's focus; absent while the file is read again.
    focus: Option<FocusHandle>,
    /// The file's path, outermost first; empty for a document with no folder of its own.
    path: Vec<PathSegment>,
    on_step: OpenStep,
    on_unsaved: SaveClick,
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

impl NavoWindow {
    /// The open viewer's status line, once its body has reported what to show.
    pub(super) fn viewer_status_line(&self, t: &Theme, cx: &Context<Self>) -> Option<AnyElement> {
        let viewer = self.viewer.as_ref()?;
        let status = viewer.status.as_ref()?;
        let on_step = cx.listener(|view, index: &usize, window, cx| {
            view.open_path_step(*index, window, cx);
        });
        let on_unsaved = cx.listener(|view, _: &ClickEvent, window, cx| {
            view.save_by_click(window, cx);
        });
        let wiring = Wiring {
            focus: viewer.body.as_ref().map(|body| body.focus_handle(cx)),
            path: if viewer.is_guide() {
                Vec::new()
            } else {
                path_segments(&viewer.location)
            },
            on_step: Rc::new(on_step),
            on_unsaved: Box::new(on_unsaved),
        };
        Some(status_line(t, status, wiring).into_any_element())
    }

    /// A click on "Unsaved": saves, but never confirms a pending "changed on disk" overwrite.
    fn save_by_click(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(body) = self.viewer.as_ref().and_then(|viewer| viewer.body.as_ref()) else {
            return;
        };
        window.focus(&body.focus_handle(cx), cx);
        if !body.repeat_overwrite_warning(cx) {
            body.save(cx);
        }
    }

    /// A click on a path step: leaves F3 for the folder that holds it, with the next step selected;
    /// the file's own step selects the file. Unsaved changes keep F3 open and are never discarded.
    fn open_path_step(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(viewer) = self.viewer.as_mut() else {
            return;
        };
        if viewer.unsaved(cx).is_some() {
            viewer.disarm();
            let body = viewer.body.as_ref();
            // A pending overwrite keeps its own warning: the next Ctrl+S confirms it.
            if !body.is_some_and(|body| body.repeat_overwrite_warning(cx)) {
                viewer.say(tr("viewer-status-crumb-unsaved"), cx);
            }
            cx.notify();
            return;
        }
        let path = path_segments(&viewer.location);
        let Some(parent) = path.len().checked_sub(2) else {
            return;
        };
        let at = index.min(parent);
        let next = path[at + 1].label.to_string();
        if self.browser.open_at(path[at].location.clone(), next) {
            self.viewer = None;
            self.focus_core_pane(window, cx);
            // Flush gpui-component's focused_input slot so a closed EditorState is dropped now.
            let _ = window.focused_input(cx);
            cx.notify();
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
        // The second click of a double-click does nothing: the first already ran the command.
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

/// One step of the path. Its mouse press leaves the focus where it was, in case F3 stays open.
fn crumb(
    t: &Theme,
    (index, label): (usize, SharedString),
    is_last: bool,
    on_step: OpenStep,
) -> AnyElement {
    let hover = t.colors.hover;
    let tip: SharedString = tr("viewer-status-crumb-tooltip").into();
    div()
        .id(("status-crumb", index))
        .role(Role::Button)
        .aria_label(label.clone())
        .test_support()
        .px(t.spacing.xs)
        .rounded(t.radii.xs)
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .map(|step| match is_last {
            true => step
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.colors.text),
            false => step.flex_none(),
        })
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
        .on_click(move |_, window, cx| on_step(&index, window, cx))
        .child(label)
        .into_any_element()
}

/// The path's steps between chevrons; the middle ones that do not fit in `room` show as "…".
fn crumbs(
    t: &Theme,
    path: Vec<PathSegment>,
    on_step: &OpenStep,
    (room, window): (f32, &Window),
) -> Vec<AnyElement> {
    let hidden = hidden_crumbs(&path, (t.typography.small, room), window, t);
    let last = path.len().saturating_sub(1);
    let mut row = Vec::new();
    for (index, step) in path.into_iter().enumerate() {
        let is_hidden = hidden.contains(&index);
        if is_hidden && index != hidden.start {
            continue;
        }
        if index > 0 {
            row.push(icon(IconName::ChevronRight, px(CHEVRON), t.colors.faint).into_any_element());
        }
        row.push(if is_hidden {
            let more = div().id("status-crumb-more").test_support().flex_none();
            more.px(t.spacing.xs).child("…").into_any_element()
        } else {
            crumb(t, (index, step.label), index == last, on_step.clone())
        });
    }
    row
}

fn saved_label(at_ms: Option<i64>) -> SharedString {
    match at_ms.and_then(|at| format::clock_in(at, &chrono::Local)) {
        Some(time) => t!("viewer-status-saved-at", time = time).into(),
        None => tr("viewer-status-saved").into(),
    }
}

/// The state pill: "Read-only" starts editing and "Unsaved" saves; the others only report.
fn state_item(
    t: &Theme,
    state: DocState,
    focus: Option<&FocusHandle>,
    on_unsaved: SaveClick,
) -> Div {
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
            .on_click(on_unsaved),
        DocState::Editing => item(id, tr("viewer-status-editing")).icon(IconName::Pencil),
        DocState::Saved(at_ms) => item(id, saved_label(at_ms)).icon(IconName::Check),
    };
    let fill = match state {
        DocState::Editing | DocState::Unsaved => t.colors.warn.opacity(0.18),
        DocState::ReadOnly { .. } | DocState::Saved(_) => t.colors.hover,
    };
    slot(t, STATE_EMS, button).rounded(t.radii.sm).bg(fill)
}

/// The path, then the state pill, in the `width` the fixed items leave.
fn path_and_state(
    t: &Theme,
    state: DocState,
    wiring: Wiring,
    (width, window): (Pixels, &Window),
) -> AnyElement {
    let pill = state_item(t, state, wiring.focus.as_ref(), wiring.on_unsaved);
    let room = f32::from(width - t.typography.small * STATE_EMS - t.spacing.sm);
    let path = (!wiring.path.is_empty()).then(|| {
        div()
            .flex()
            .min_w_0()
            .items_center()
            .gap(t.spacing.xxs)
            .mr(t.spacing.sm)
            .children(crumbs(t, wiring.path, &wiring.on_step, (room, window)))
    });
    div()
        .flex()
        .size_full()
        .items_center()
        .overflow_hidden()
        .children(path)
        .child(pill)
        .into_any_element()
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

/// Draws the line for `status`. The items on the right sit in fixed slots; only the problem count
/// may come and go. The path and the state pill take the room that is left.
fn status_line(t: &Theme, status: &Status, wiring: Wiring) -> impl IntoElement {
    let focus = wiring.focus.clone();
    let focus = focus.as_ref();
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
    let problems = problems_item(t, status.problems, focus);
    let (theme, state) = (t.clone(), status.state);
    let left = Fit::new(t.spacing.status_height, move |width, window, _| {
        path_and_state(&theme, state, wiring, (width, window))
    });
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
        .child(left)
        .children(problems)
        .child(slot(t, POSITION_EMS, position))
        .child(slot(t, LINE_ENDS_EMS, line_ends))
        .child(slot(t, ENCODING_EMS, encoding_button(status.encoding)))
        .child(slot(t, LANGUAGE_EMS, language))
}
