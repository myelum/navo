//! Runs allowlisted command-line lint and format tools for the F3 editor: an absolute exe with
//! an explicit argv list, never a shell, with folder-trust checks, timeout, output byte caps,
//! and diagnostic parsing into `navo_structured::lint::Diagnostic`.

use std::path::{Path, PathBuf};
use std::time::Duration;

use navo_store::{Editor, EditorToolCommand};
use navo_structured::lint::Diagnostic;

pub(crate) mod guard;
mod parse;
#[cfg(test)]
mod parse_tests;
mod process;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tree_tests;

pub use parse::{MAX_DIAGNOSTICS, parse_diagnostics, parse_tool_output};

/// How long a tool may run when the caller has no setting of its own.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5);

/// Most bytes kept from each of stdout and stderr (16 MiB); the rest is dropped.
pub const OUTPUT_CAP: usize = 16 * 1024 * 1024;

/// Why an editor CLI tool is being invoked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolTrigger {
    /// The user explicitly asked to run the tool (command palette or shortcut).
    Explicit,
    /// An automatic run (open, edit, or save); permitted only in a user-trusted folder.
    Automatic,
}

/// One tool run: the absolute exe, its arguments, bytes for stdin and the file being edited.
#[derive(Debug, Clone)]
pub struct ToolRequest {
    pub exe: PathBuf,
    pub argv: Vec<String>,
    pub stdin: Vec<u8>,
    pub cwd: PathBuf,
    pub timeout: Duration,
    pub edited_file: PathBuf,
}

/// What a finished tool returned; `truncated` is true when either stream passed the cap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolOutput {
    pub status: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub truncated: bool,
}

/// Parsed result of running a configured CLI linter on an editor buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LintRun {
    pub diagnostics: Vec<Diagnostic>,
    pub status: Option<i32>,
    pub truncated: bool,
}

/// Result of running a configured CLI formatter on an editor buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormatRun {
    pub formatted: String,
}

/// Why a tool did not run or did not finish cleanly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolError {
    NotAbsolute,
    NotFound,
    RepoLocal,
    Timeout,
    Spawn(String),
    Shell,
    FolderUnresolved,
    Untrusted,
    InvalidArg,
    OutputTruncated,
    InvalidUtf8,
    NonZeroExit {
        status: Option<i32>,
        diagnostics: Vec<Diagnostic>,
    },
}

/// Returns `true` when `edited_file`'s canonical parent folder lies inside a folder the user
/// marked trusted in `editor.trusted-folders`; fails closed with `FolderUnresolved` if the
/// edited file's folder cannot be resolved.
pub fn is_trusted_folder(
    edited_file: &Path,
    trusted_folders: &[String],
) -> Result<bool, ToolError> {
    guard::is_trusted_folder(edited_file, trusted_folders)
}

/// Builds a validated [`ToolRequest`] from a configured [`EditorToolCommand`] without spawning.
/// Enforces folder trust for [`ToolTrigger::Automatic`], validates argv length/NUL bytes,
/// expands `{file}` to an absolute path, and clamps the timeout.
pub fn build_request(
    command: &EditorToolCommand,
    trusted_folders: &[String],
    edited_file: &Path,
    stdin: Vec<u8>,
    trigger: ToolTrigger,
) -> Result<ToolRequest, ToolError> {
    if trigger == ToolTrigger::Automatic && !guard::is_trusted_folder(edited_file, trusted_folders)?
    {
        return Err(ToolError::Untrusted);
    }
    let edited_dir = guard::canonical_edited_dir(edited_file)?;
    let argv = guard::checked_args(&command.args, edited_file, &edited_dir)?;
    Ok(ToolRequest {
        exe: PathBuf::from(&command.exe),
        argv,
        stdin,
        cwd: edited_dir,
        timeout: guard::clamped_timeout(command.timeout_ms),
        edited_file: edited_file.to_path_buf(),
    })
}

/// Runs the configured linter for `edited_file`'s extension (from `[editor.tools.<ext>.lint]`)
/// and parses its stdout/stderr into [`Diagnostic`] values. Returns `Ok(None)` when no linter is
/// configured for that extension.
pub fn run_configured_lint(
    editor: &Editor,
    edited_file: &Path,
    source: &str,
    trigger: ToolTrigger,
) -> Result<Option<LintRun>, ToolError> {
    let Some(command) = extension_tools(editor, edited_file).and_then(|tools| tools.lint.as_ref())
    else {
        return Ok(None);
    };
    let req = build_request(
        command,
        &editor.trusted_folders,
        edited_file,
        source.as_bytes().to_vec(),
        trigger,
    )?;
    let output = run_tool(&req)?;
    let diagnostics = parse_tool_output(&output, source, command.output);
    Ok(Some(LintRun {
        diagnostics,
        status: output.status,
        truncated: output.truncated,
    }))
}

/// Runs the configured formatter for `edited_file`'s extension (from `[editor.tools.<ext>.format]`)
/// and returns its UTF-8 formatted stdout. Refuses truncated output, non-zero exit codes (with
/// any parsed diagnostics attached), and invalid UTF-8 so a buffer is never corrupted.
pub fn run_configured_format(
    editor: &Editor,
    edited_file: &Path,
    source: &str,
    trigger: ToolTrigger,
) -> Result<Option<FormatRun>, ToolError> {
    let Some(command) =
        extension_tools(editor, edited_file).and_then(|tools| tools.format.as_ref())
    else {
        return Ok(None);
    };
    let req = build_request(
        command,
        &editor.trusted_folders,
        edited_file,
        source.as_bytes().to_vec(),
        trigger,
    )?;
    let output = run_tool(&req)?;
    if output.truncated {
        return Err(ToolError::OutputTruncated);
    }
    if output.status != Some(0) {
        let diagnostics = parse_tool_output(&output, source, command.output);
        return Err(ToolError::NonZeroExit {
            status: output.status,
            diagnostics,
        });
    }
    let formatted = String::from_utf8(output.stdout).map_err(|_| ToolError::InvalidUtf8)?;
    Ok(Some(FormatRun { formatted }))
}

fn extension_tools<'a>(
    editor: &'a Editor,
    edited_file: &Path,
) -> Option<&'a navo_store::EditorTools> {
    let ext = edited_file.extension()?.to_str()?;
    editor.tools_for_extension(ext)
}

/// Checks and runs the tool in `req`, keeping at most [`OUTPUT_CAP`] bytes per stream.
/// Fails before spawning when the exe is relative, missing, a shell or script, inside the
/// edited file's repository, or when that file's folder cannot be resolved (`FolderUnresolved`);
/// fails with `Timeout` after killing a tool that ran past `req.timeout`.
pub fn run_tool(req: &ToolRequest) -> Result<ToolOutput, ToolError> {
    run_tool_capped(req, OUTPUT_CAP)
}

/// [`run_tool`] with a chosen per-stream cap in bytes, so tests need not write 16 MiB.
pub(crate) fn run_tool_capped(req: &ToolRequest, cap: usize) -> Result<ToolOutput, ToolError> {
    let exe = guard::checked_exe(&req.exe, &req.edited_file)?;
    process::run(&exe, req, cap)
}
