//! Opt-in LSP hook contract between `navo-ui` and the app's stdio JSON-RPC bridge (E15a).
//! All positions use LSP wire coordinates: 0-based line and 0-based UTF-16 code unit column.

use std::sync::Arc;

use navo_core::Location;

/// 0-based line and UTF-16 code unit column, matching LSP 3.17 wire coordinates.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LspPosition {
    pub line: u32,
    pub character: u32,
}

/// Half-open LSP range in 0-based `(line, utf16_character)` coordinates.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LspRange {
    pub start: LspPosition,
    pub end: LspPosition,
}

/// Severity of one diagnostic emitted by `textDocument/publishDiagnostics`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LspSeverity {
    Error,
    Warning,
    Information,
    Hint,
}

/// One diagnostic published by an opt-in language server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LspDiagnostic {
    pub range: LspRange,
    pub severity: LspSeverity,
    pub message: String,
}

/// Hover markdown payload and optional highlighted range from `textDocument/hover`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LspHover {
    pub markdown: String,
    pub range: Option<LspRange>,
}

/// One navigation target returned by `textDocument/definition`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LspLocation {
    pub uri: String,
    pub range: LspRange,
    pub selection_range: LspRange,
    pub origin_range: Option<LspRange>,
}

/// Callback invoked off the UI thread whenever the server publishes diagnostics for this document.
pub type DiagnosticsSink = Arc<dyn Fn(Vec<LspDiagnostic>) + Send + Sync>;

/// Parameters passed when opening a file in the F3 editor to check whether an opt-in LSP applies.
pub struct LspOpen {
    pub location: Location,
    pub language_id: String,
    pub text: String,
    pub on_diagnostics: DiagnosticsSink,
}

/// One live opt-in language server session owned by a single `EditorView`.
/// Dropping the session shuts down and terminates the backing server process.
pub trait LspSession: Send + Sync {
    /// Sends `textDocument/didChange` with the incremented document `version` and full `text`.
    fn did_change(&self, version: i32, text: String);

    /// Requests `textDocument/hover` at `position` (0-based line, UTF-16 character).
    fn hover(&self, position: LspPosition) -> Result<Option<LspHover>, String>;

    /// Requests `textDocument/definition` at `position` (0-based line, UTF-16 character).
    fn definition(&self, position: LspPosition) -> Result<Vec<LspLocation>, String>;
}

/// Factory hook wired from `navo-app` into `FileHooks`. Returns `Ok(None)` when no LSP is
/// configured and enabled for the file's extension, spawning zero processes.
pub type OpenLsp =
    Arc<dyn Fn(LspOpen) -> Result<Option<Arc<dyn LspSession>>, String> + Send + Sync>;

/// Default no-op LSP hook that never spawns a server.
#[must_use]
pub fn no_lsp() -> OpenLsp {
    Arc::new(|_| Ok(None))
}
