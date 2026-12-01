//! Wires an opt-in [`LspSession`] into `EditorView` and `gpui-base`'s `EditorState::lsp_mut()`
//! overlay (diagnostics, `didChange`, hover and go-to-definition). The editor view is the sole
//! strong owner of the session so dropping the viewer always shuts down and kills the server.

use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui_kit::Task;
use gpui_kit::base::input::{
    DefinitionProvider, Diagnostic as Marked, DiagnosticSeverity, HoverProvider, Position, Rope,
    RopeExt as _, ShowDocumentHandler,
};
use navo_core::Location;

use super::EditorView;
use crate::prelude::*;
use crate::window_view::viewer::body::OpenFile;
use crate::window_view::viewer::lsp::{
    DiagnosticsSink, LspDiagnostic, LspHover, LspLocation, LspOpen, LspPosition, LspRange,
    LspSession, LspSeverity,
};

/// Debounce delay before sending `textDocument/didChange` after an edit.
const CHANGE_DEBOUNCE: Duration = Duration::from_millis(150);

/// Latest-wins diagnostics slot shared between the background LSP reader and the UI task.
type DiagnosticsSlot = Arc<Mutex<Option<Vec<LspDiagnostic>>>>;

/// Per-editor opt-in LSP state. Dropping this value cancels background tasks and drops the
/// only strong `Arc<dyn LspSession>`, terminating the language server with its viewer.
#[derive(Default)]
pub(super) struct EditorLsp {
    session: Option<Arc<dyn LspSession>>,
    version: i32,
    start_task: Option<Task<()>>,
    diagnostics_task: Option<Task<()>>,
    change_task: Option<Task<()>>,
}

/// Drops an [`LspSession`] on a short-lived background thread so synchronous server shutdown
/// or process-tree reaping can never stall the GPUI frame budget.
fn drop_session_off_thread(session: Arc<dyn LspSession>) {
    let _ = std::thread::Builder::new()
        .name("navo-lsp-drop".to_owned())
        .spawn(move || drop(session));
}

impl Drop for EditorLsp {
    fn drop(&mut self) {
        self.start_task = None;
        self.diagnostics_task = None;
        self.change_task = None;
        if let Some(session) = self.session.take() {
            drop_session_off_thread(session);
        }
    }
}

/// Converts a byte `offset` in `rope` to a 0-based `(line, utf16_character)` LSP wire position.
pub(super) fn offset_to_lsp_position(rope: &Rope, offset: usize) -> LspPosition {
    let point = rope.offset_to_point(offset.min(rope.len()));
    let line = rope.slice_line(point.row);
    let byte_col = point.column.min(line.len());
    let utf16_col = line.byte_to_utf16_idx(byte_col);
    LspPosition {
        line: u32::try_from(point.row).unwrap_or(u32::MAX),
        character: u32::try_from(utf16_col).unwrap_or(u32::MAX),
    }
}

/// Converts a 0-based `(line, utf16_character)` LSP wire position to `gpui-base`'s char-column
/// [`Position`] against `rope`.
pub(super) fn lsp_position_to_widget_position(rope: &Rope, pos: LspPosition) -> Position {
    let lines = rope.lines_len();
    if lines == 0 {
        return Position::new(0, 0);
    }
    let row = (pos.line as usize).min(lines.saturating_sub(1));
    let line = rope.slice_line(row);
    let utf16_col = (pos.character as usize).min(line.len_utf16());
    let byte_col = line.utf16_to_byte_idx(utf16_col);
    let char_col = line.byte_to_char_idx(byte_col);
    Position::new(
        u32::try_from(row).unwrap_or(u32::MAX),
        u32::try_from(char_col).unwrap_or(u32::MAX),
    )
}

/// Converts an LSP wire range to `lsp_types::Range` in widget char coordinates against `rope`.
fn widget_range(rope: &Rope, range: LspRange) -> lsp_types::Range {
    lsp_types::Range {
        start: lsp_position_to_widget_position(rope, range.start),
        end: lsp_position_to_widget_position(rope, range.end),
    }
}

/// Converts a raw LSP wire range without remapping against the current file's rope.
fn raw_range(range: LspRange) -> lsp_types::Range {
    lsp_types::Range {
        start: Position::new(range.start.line, range.start.character),
        end: Position::new(range.end.line, range.end.character),
    }
}

/// Converts published LSP diagnostics into widget diagnostics against `rope`.
fn to_marked(rope: &Rope, diagnostics: Vec<LspDiagnostic>) -> Vec<Marked> {
    diagnostics
        .into_iter()
        .map(|diag| {
            let start = lsp_position_to_widget_position(rope, diag.range.start);
            let end = lsp_position_to_widget_position(rope, diag.range.end);
            let severity = match diag.severity {
                LspSeverity::Error => DiagnosticSeverity::Error,
                LspSeverity::Warning => DiagnosticSeverity::Warning,
                LspSeverity::Information => DiagnosticSeverity::Info,
                LspSeverity::Hint => DiagnosticSeverity::Hint,
            };
            Marked::new(start..end, diag.message).with_severity(severity)
        })
        .collect()
}

/// Converts a `file://` URI string into a Navo [`Location`] when it refers to a local file.
fn file_uri_to_location(uri: &str) -> Option<Location> {
    let parsed = url::Url::parse(uri).ok()?;
    if parsed.scheme() != "file" {
        return None;
    }
    let path = parsed.to_file_path().ok()?;
    Location::new(path.to_str()?).ok()
}

/// Converts an [`LspHover`] into the widget's `lsp_types::Hover`.
fn to_widget_hover(rope: &Rope, hover: LspHover) -> lsp_types::Hover {
    lsp_types::Hover {
        contents: lsp_types::HoverContents::Markup(lsp_types::MarkupContent {
            kind: lsp_types::MarkupKind::Markdown,
            value: hover.markdown,
        }),
        range: hover.range.map(|range| widget_range(rope, range)),
    }
}

/// Converts [`LspLocation`] targets into `lsp_types::LocationLink` entries for `gpui-base`.
fn to_location_links(
    rope: &Rope,
    current: &Location,
    locations: Vec<LspLocation>,
) -> Vec<lsp_types::LocationLink> {
    locations
        .into_iter()
        .filter_map(|loc| {
            let target_uri: lsp_types::Uri = loc.uri.parse().ok()?;
            let same_file = file_uri_to_location(&loc.uri).as_ref() == Some(current);
            let map_target = |range| {
                if same_file {
                    widget_range(rope, range)
                } else {
                    raw_range(range)
                }
            };
            Some(lsp_types::LocationLink {
                origin_selection_range: loc.origin_range.map(|range| widget_range(rope, range)),
                target_uri,
                target_range: map_target(loc.range),
                target_selection_range: map_target(loc.selection_range),
            })
        })
        .collect()
}

/// `gpui-base` hover provider backed by a weak reference so it never extends server lifetime.
struct EditorHoverProvider {
    session: Weak<dyn LspSession>,
}

impl HoverProvider for EditorHoverProvider {
    fn hover(
        &self,
        text: &Rope,
        offset: usize,
        _window: &mut Window,
        cx: &mut App,
    ) -> Task<gpui_kit::Result<Option<lsp_types::Hover>>> {
        let Some(session) = self.session.upgrade() else {
            return Task::ready(Ok(None));
        };
        let rope = text.clone();
        let position = offset_to_lsp_position(&rope, offset);
        cx.background_spawn(async move {
            let result = session.hover(position).map_err(std::io::Error::other)?;
            Ok(result.map(|hover| to_widget_hover(&rope, hover)))
        })
    }
}

/// `gpui-base` go-to-definition provider backed by a weak reference to the active LSP session.
struct EditorDefinitionProvider {
    session: Weak<dyn LspSession>,
    location: Location,
}

impl DefinitionProvider for EditorDefinitionProvider {
    fn definitions(
        &self,
        text: &Rope,
        offset: usize,
        _window: &mut Window,
        cx: &mut App,
    ) -> Task<gpui_kit::Result<Vec<lsp_types::LocationLink>>> {
        let Some(session) = self.session.upgrade() else {
            return Task::ready(Ok(Vec::new()));
        };
        let rope = text.clone();
        let position = offset_to_lsp_position(&rope, offset);
        let current = self.location.clone();
        cx.background_spawn(async move {
            let locations = session
                .definition(position)
                .map_err(std::io::Error::other)?;
            Ok(to_location_links(&rope, &current, locations))
        })
    }
}

/// Builds a `ShowDocumentHandler` that opens cross-file `file://` definition targets in Navo and
/// lets `gpui-base` handle same-file jumps directly.
fn show_document_handler(current: Location, open: OpenFile) -> ShowDocumentHandler {
    Rc::new(move |params, _window, cx| {
        let Some(target) = file_uri_to_location(params.uri.as_str()) else {
            return false;
        };
        if target == current {
            return false;
        }
        open(target, cx);
        true
    })
}

/// Creates the latest-wins diagnostics channel pair (`sink` for the LSP thread, `slot` + `rx`
/// for the UI task) using a bounded capacity-1 wakeup channel.
fn diagnostics_channel() -> (DiagnosticsSink, DiagnosticsSlot, mpsc::Receiver<()>) {
    let slot: DiagnosticsSlot = Arc::new(Mutex::new(None));
    let (wake_tx, wake_rx) = mpsc::channel::<()>(1);
    let slot_writer = Arc::clone(&slot);
    let wake_sender = Mutex::new(wake_tx);
    let sink: DiagnosticsSink = Arc::new(move |diagnostics| {
        *slot_writer.lock().unwrap_or_else(PoisonError::into_inner) = Some(diagnostics);
        let _ = wake_sender
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .try_send(());
    });
    (sink, slot, wake_rx)
}

/// Spawns the UI-side task that drains `slot` whenever `wake_rx` signals new LSP diagnostics.
fn spawn_diagnostics_loop(
    slot: DiagnosticsSlot,
    mut wake_rx: mpsc::Receiver<()>,
    cx: &mut Context<EditorView>,
) -> Task<()> {
    cx.spawn(async move |this, cx| {
        while wake_rx.next().await.is_some()
            && this
                .update(cx, |view, cx| view.drain_lsp_diagnostics(&slot, cx))
                .is_ok()
        {}
    })
}

impl EditorView {
    /// Checks whether an opt-in LSP server is enabled for this file and starts it off the UI
    /// thread. Quick View previews never spawn language servers.
    pub(super) fn start_lsp(&mut self, cx: &mut Context<Self>) {
        if self.host.is_preview {
            return;
        }
        let open = Arc::clone(&self.host.hooks.lsp);
        let location = self.host.location.clone();
        let state = self.editor.read(cx);
        let language_id = state.language_name().to_string();
        let rope = state.text().clone();
        let (on_diagnostics, slot, wake_rx) = diagnostics_channel();
        self.lsp.start_task = Some(cx.spawn(async move |this, cx| {
            let started = cx
                .background_spawn(async move {
                    let req = LspOpen {
                        location,
                        language_id,
                        text: rope.to_string(),
                        on_diagnostics,
                    };
                    open(req)
                })
                .await;
            let session = match started {
                Ok(Some(session)) => session,
                Ok(None) => return,
                Err(error) => {
                    tracing::warn!(%error, "opt-in LSP server did not start");
                    return;
                }
            };
            let mut pending = Some(session);
            let _ = this.update(cx, |view, cx| {
                view.attach_pending_lsp(&mut pending, slot, wake_rx, cx);
            });
            if let Some(session) = pending {
                drop_session_off_thread(session);
            }
        }));
    }

    fn attach_pending_lsp(
        &mut self,
        pending: &mut Option<Arc<dyn LspSession>>,
        slot: DiagnosticsSlot,
        wake_rx: mpsc::Receiver<()>,
        cx: &mut Context<Self>,
    ) {
        if let Some(session) = pending.take() {
            self.attach_lsp(session, slot, wake_rx, cx);
        }
    }

    /// Attaches an initialized LSP session to the editor widget and begins receiving diagnostics.
    fn attach_lsp(
        &mut self,
        session: Arc<dyn LspSession>,
        slot: DiagnosticsSlot,
        wake_rx: mpsc::Receiver<()>,
        cx: &mut Context<Self>,
    ) {
        let weak = Arc::downgrade(&session);
        self.lsp.session = Some(session);
        self.lsp.version = 1;
        let location = self.host.location.clone();
        let open = Rc::clone(&self.host.open);
        self.editor.update(cx, |state, _| {
            let lsp = state.lsp_mut();
            lsp.hover_provider = Some(Rc::new(EditorHoverProvider {
                session: weak.clone(),
            }));
            lsp.definition_provider = Some(Rc::new(EditorDefinitionProvider {
                session: weak,
                location: location.clone(),
            }));
            lsp.show_document = Some(show_document_handler(location, open));
        });
        self.drain_lsp_diagnostics(&slot, cx);
        self.lsp.diagnostics_task = Some(spawn_diagnostics_loop(slot, wake_rx, cx));
    }

    /// Reads the latest diagnostics batch from `slot`, maps UTF-16 positions, and updates the editor.
    fn drain_lsp_diagnostics(&mut self, slot: &DiagnosticsSlot, cx: &mut Context<Self>) {
        let pending = slot.lock().unwrap_or_else(PoisonError::into_inner).take();
        let Some(diagnostics) = pending else {
            return;
        };
        let rope = self.editor.read(cx).text().clone();
        let marks = to_marked(&rope, diagnostics);
        self.set_lsp_diagnostics(marks, cx);
    }

    /// Schedules a debounced `textDocument/didChange` notification when an LSP session is active.
    pub(super) fn lsp_edited(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.lsp.session.clone() else {
            return;
        };
        self.lsp.version = self.lsp.version.saturating_add(1);
        let version = self.lsp.version;
        self.lsp.change_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(CHANGE_DEBOUNCE).await;
            let Ok(rope) = this.update(cx, |view, cx| view.editor.read(cx).text().clone()) else {
                return;
            };
            cx.background_spawn(async move {
                session.did_change(version, rope.to_string());
            })
            .await;
        }));
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::base::input::{Position, Rope};

    use super::{lsp_position_to_widget_position, offset_to_lsp_position};
    use crate::window_view::viewer::lsp::LspPosition;

    #[test]
    fn utf16_and_widget_positions_match_across_ascii_cjk_and_surrogate_emoji() {
        // Line 0: "a😀b" -> 'a' (1 byte, 1 utf16, 1 char), '😀' (4 bytes, 2 utf16, 1 char), 'b' (1 byte, 1 utf16, 1 char)
        // Line 1: "中文x" -> '中' (3 bytes, 1 utf16, 1 char), '文' (3 bytes, 1 utf16, 1 char), 'x' (1 byte, 1 utf16, 1 char)
        let text = "a\u{1f600}b\n\u{4e2d}\u{6587}x";
        let rope = Rope::from_str(text);

        // Byte offset of 'b' is 1 + 4 = 5 -> UTF-16 col 3, widget char col 2.
        let lsp_b = offset_to_lsp_position(&rope, 5);
        assert_eq!(
            lsp_b,
            LspPosition {
                line: 0,
                character: 3
            }
        );
        assert_eq!(
            lsp_position_to_widget_position(&rope, lsp_b),
            Position::new(0, 2)
        );

        // Byte offset of 'x' on line 1 is 7 + 6 = 13 -> UTF-16 col 2, widget char col 2.
        let lsp_x = offset_to_lsp_position(&rope, 13);
        assert_eq!(
            lsp_x,
            LspPosition {
                line: 1,
                character: 2
            }
        );
        assert_eq!(
            lsp_position_to_widget_position(&rope, lsp_x),
            Position::new(1, 2)
        );

        // Out-of-bounds line/column clamps cleanly instead of panicking.
        assert_eq!(
            lsp_position_to_widget_position(
                &rope,
                LspPosition {
                    line: 99,
                    character: 999
                }
            ),
            Position::new(1, 3)
        );
    }
}
