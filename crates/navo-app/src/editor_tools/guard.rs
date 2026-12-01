//! Refusal checks for an editor tool exe, argv, timeout, and folder trust: the exe must be
//! absolute, exist, not be a shell or script, and not live inside the edited file's repository.

use std::path::{Path, PathBuf};
use std::time::Duration;

use navo_store::{MAX_TOOL_ARG_LEN, MAX_TOOL_ARGS, MAX_TOOL_TIMEOUT_MS, MIN_TOOL_TIMEOUT_MS};

use super::{DEFAULT_TIMEOUT, ToolError};

/// File stems (lower case) of shells and script hosts; running one would let argv become a
/// command line. Trust model: the exe and argv come only from the user's own `navo.toml`, never
/// from a repo, so this list stops a mistaken setting; it is not a sandbox.
const SHELLS: [&str; 18] = [
    "cmd",
    "powershell",
    "pwsh",
    "sh",
    "bash",
    "zsh",
    "fish",
    "wsl",
    "env",
    "dash",
    "ksh",
    "csh",
    "tcsh",
    "busybox",
    "cscript",
    "wscript",
    "mshta",
    "conhost",
];

/// Script extensions (lower case) refused on every platform; Windows runs .bat and .cmd
/// through `cmd.exe /c`, which would parse argv as a command line.
const SCRIPT_EXTENSIONS: [&str; 4] = ["bat", "cmd", "ps1", "vbs"];

/// Returns the canonical exe path to spawn, or the reason it is refused.
pub(crate) fn checked_exe(exe: &Path, edited_file: &Path) -> Result<PathBuf, ToolError> {
    if !exe.is_absolute() {
        return Err(ToolError::NotAbsolute);
    }
    let canonical = std::fs::canonicalize(exe).map_err(|_| ToolError::NotFound)?;
    if !canonical.is_file() {
        return Err(ToolError::NotFound);
    }
    let windows = cfg!(windows);
    let is_script = |path: &Path| is_shell(path) || !is_allowed_extension(path, windows);
    if is_script(exe) || is_script(&canonical) {
        return Err(ToolError::Shell);
    }
    if canonical.starts_with(repo_root(edited_file)?) {
        return Err(ToolError::RepoLocal);
    }
    Ok(canonical)
}

/// Validates and expands `{file}` placeholders in `args` into direct argv entries (never a shell).
/// Fails with `InvalidArg` when `args` exceeds size limits or contains NUL bytes.
pub(super) fn checked_args(
    args: &[String],
    edited_file: &Path,
    edited_dir: &Path,
) -> Result<Vec<String>, ToolError> {
    if args.len() > MAX_TOOL_ARGS {
        return Err(ToolError::InvalidArg);
    }
    let resolved_file = edited_file
        .file_name()
        .map_or_else(|| edited_dir.to_path_buf(), |name| edited_dir.join(name));
    let file_text = resolved_file.to_string_lossy();
    let max_expanded = MAX_TOOL_ARG_LEN.saturating_mul(2);
    let mut expanded = Vec::with_capacity(args.len());
    for arg in args {
        if arg.len() > MAX_TOOL_ARG_LEN || arg.contains('\0') {
            return Err(ToolError::InvalidArg);
        }
        let value = if arg.contains("{file}") {
            arg.replace("{file}", file_text.as_ref())
        } else {
            arg.clone()
        };
        if value.len() > max_expanded || value.contains('\0') {
            return Err(ToolError::InvalidArg);
        }
        expanded.push(value);
    }
    Ok(expanded)
}

/// Returns the timeout duration clamped to the allowed range, defaulting to [`DEFAULT_TIMEOUT`].
pub(super) fn clamped_timeout(timeout_ms: Option<u64>) -> Duration {
    timeout_ms.map_or(DEFAULT_TIMEOUT, |ms| {
        Duration::from_millis(ms.clamp(MIN_TOOL_TIMEOUT_MS, MAX_TOOL_TIMEOUT_MS))
    })
}

/// Returns `true` when `edited_file`'s canonical parent folder lies inside any absolute,
/// existing, canonical directory listed in `trusted_folders`. Fails closed with
/// `FolderUnresolved` when `edited_file`'s folder cannot be canonicalised.
pub(crate) fn is_trusted_folder(
    edited_file: &Path,
    trusted_folders: &[String],
) -> Result<bool, ToolError> {
    let edited_dir = canonical_edited_dir(edited_file)?;
    for entry in trusted_folders {
        if entry.trim().is_empty() || entry.contains('\0') {
            continue;
        }
        let path = Path::new(entry);
        if !path.is_absolute() {
            continue;
        }
        let Ok(canonical) = std::fs::canonicalize(path) else {
            continue;
        };
        if canonical.is_dir() && edited_dir.starts_with(&canonical) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Canonicalises the edited file's parent folder; fails closed with `FolderUnresolved`.
pub(super) fn canonical_edited_dir(edited_file: &Path) -> Result<PathBuf, ToolError> {
    let folder = edited_file.parent().unwrap_or(edited_file);
    std::fs::canonicalize(folder).map_err(|_| ToolError::FolderUnresolved)
}

/// True when the path's file stem names a shell, ignoring case.
fn is_shell(path: &Path) -> bool {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .is_some_and(|stem| SHELLS.contains(&stem.to_ascii_lowercase().as_str()))
}

/// True when the exe's extension may run directly: on Windows only `exe` and `com` (any case);
/// elsewhere anything but a [`SCRIPT_EXTENSIONS`] entry, including no extension.
pub(super) fn is_allowed_extension(path: &Path, windows: bool) -> bool {
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase);
    match extension.as_deref() {
        Some("exe" | "com") => true,
        Some(_) if windows => false,
        Some(other) => !SCRIPT_EXTENSIONS.contains(&other),
        None => !windows,
    }
}

/// The nearest canonical ancestor of the edited file that holds `.git`, else the file's folder.
/// Fails with `FolderUnresolved` when the folder cannot be canonicalised: a raw path would not
/// match the canonical exe, so the repo check would pass without checking anything.
pub(crate) fn repo_root(edited_file: &Path) -> Result<PathBuf, ToolError> {
    let folder = canonical_edited_dir(edited_file)?;
    Ok(folder
        .ancestors()
        .find(|dir| dir.join(".git").exists())
        .unwrap_or(&folder)
        .to_path_buf())
}
