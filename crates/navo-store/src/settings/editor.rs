//! Editor settings stored under `[editor]` in `navo.toml`, including per-extension
//! allowlisted CLI lint/format tools (`[editor.tools.<ext>]`), opt-in LSP servers
//! (`[editor.lsp.<ext>]`), and trusted folders.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};

/// Maximum number of argv elements allowed in one configured CLI tool command.
pub const MAX_TOOL_ARGS: usize = 64;

/// Maximum byte length allowed for a single tool executable path, argument, or folder entry.
pub const MAX_TOOL_ARG_LEN: usize = 4096;

/// Maximum number of per-extension tool tables allowed under `[editor.tools]`.
pub const MAX_EDITOR_TOOLS: usize = 128;

/// Maximum number of trusted folder entries allowed under `editor.trusted-folders`.
pub const MAX_TRUSTED_FOLDERS: usize = 128;

/// Minimum allowed tool timeout in milliseconds.
pub const MIN_TOOL_TIMEOUT_MS: u64 = 100;

/// Maximum allowed tool timeout in milliseconds.
pub const MAX_TOOL_TIMEOUT_MS: u64 = 60_000;

/// Maximum byte length allowed for a file extension key under `[editor.tools.<ext>]`.
const MAX_EXTENSION_LEN: usize = 32;

/// One opt-in language server configured under `[editor.lsp.<ext>]` in `navo.toml`.
/// Disabled by default (`enabled = false`); Navo spawns no server unless explicitly enabled.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct LspServerConfig {
    pub enabled: bool,
    pub command: String,
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "deserialize_args"
    )]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language_id: Option<String>,
}

/// Editor settings stored under `[editor]` in `navo.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Editor {
    /// External editor executable for F4.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Absolute folders where configured CLI tools may run automatically.
    #[serde(
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "deserialize_trusted_folders"
    )]
    pub trusted_folders: Vec<String>,
    /// Per-extension CLI lint and format tools (`[editor.tools.<ext>]`).
    #[serde(
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "deserialize_tools_map"
    )]
    pub tools: BTreeMap<String, EditorTools>,
    /// Opt-in per-extension stdio language servers (`[editor.lsp.<ext>]`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub lsp: BTreeMap<String, LspServerConfig>,
}

impl Editor {
    /// Returns the configured tools for file extension `ext` (case-insensitive, leading dot ignored).
    #[must_use]
    pub fn tools_for_extension(&self, ext: &str) -> Option<&EditorTools> {
        let ext = ext.trim_start_matches('.');
        if ext.is_empty() {
            return None;
        }
        let lower = ext.to_ascii_lowercase();
        if let Some(found) = self.tools.get(&lower) {
            return Some(found);
        }
        self.tools
            .iter()
            .find_map(|(key, value)| key.eq_ignore_ascii_case(ext).then_some(value))
    }

    /// Returns the enabled LSP server config for `extension` (case-insensitive, ignoring a
    /// leading `.`), or `None` when not configured, disabled, or missing a command.
    #[must_use]
    pub fn lsp_for_extension(&self, extension: &str) -> Option<&LspServerConfig> {
        let ext = extension.trim_start_matches('.').trim();
        if ext.is_empty() {
            return None;
        }
        let config = self
            .lsp
            .iter()
            .find(|(key, _)| key.trim_start_matches('.').eq_ignore_ascii_case(ext))
            .map(|(_, config)| config)?;
        (config.enabled && !config.command.trim().is_empty()).then_some(config)
    }
}

/// Configured CLI tools for one file extension (`[editor.tools.<ext>]`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct EditorTools {
    /// Linter command whose stdout/stderr is parsed into editor diagnostics.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lint: Option<EditorToolCommand>,
    /// Formatter command that reads source on stdin and writes formatted text to stdout.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<EditorToolCommand>,
}

/// How a CLI linter's output is parsed into diagnostics.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ToolOutputFormat {
    /// Detect JSON first, then fall back to `file:line:col: severity: message`.
    #[default]
    Auto,
    /// Parse JSON diagnostics (object, array, or newline-delimited JSON).
    Json,
    /// Parse `file:line:col: severity: message` lines.
    Line,
}

impl ToolOutputFormat {
    fn is_default(&self) -> bool {
        *self == Self::Auto
    }
}

/// One external CLI tool specification: absolute executable, explicit argv list,
/// diagnostic output format, and optional timeout override.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct EditorToolCommand {
    /// Absolute path to the executable (never a shell or script; checked before spawn).
    #[serde(deserialize_with = "deserialize_non_empty_path")]
    pub exe: String,
    /// Explicit argument list passed directly without a shell.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "deserialize_args"
    )]
    pub args: Vec<String>,
    /// How linter output is parsed into diagnostics (`auto`, `json`, or `line`).
    #[serde(default, skip_serializing_if = "ToolOutputFormat::is_default")]
    pub output: ToolOutputFormat,
    /// Optional timeout override in milliseconds (`100..=60_000`; defaults to 5,000 ms).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_timeout_ms"
    )]
    pub timeout_ms: Option<u64>,
}

fn validate_path_entry(value: &str, field: &str) -> Result<(), String> {
    if value.trim().is_empty() {
        return Err(format!("{field} must not be empty"));
    }
    if value.len() > MAX_TOOL_ARG_LEN {
        return Err(format!("{field} exceeds the {MAX_TOOL_ARG_LEN}-byte limit"));
    }
    if value.bytes().any(|b| matches!(b, b'\0' | b'\r' | b'\n')) {
        return Err(format!(
            "{field} must not contain NUL or newline characters"
        ));
    }
    Ok(())
}

fn validate_extension_key(key: &str) -> Result<(), String> {
    if key.is_empty() || key.len() > MAX_EXTENSION_LEN {
        return Err(format!(
            "editor.tools extension key {key:?} must be 1–{MAX_EXTENSION_LEN} characters"
        ));
    }
    let valid = key
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'+' | b'#'));
    if !valid {
        return Err(format!(
            "editor.tools extension key {key:?} may only use ASCII letters, digits, '-', '_', '+', or '#'"
        ));
    }
    Ok(())
}

fn deserialize_non_empty_path<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<String, D::Error> {
    let value = String::deserialize(deserializer)?;
    validate_path_entry(&value, "editor.tools exe").map_err(serde::de::Error::custom)?;
    Ok(value)
}

fn deserialize_args<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<String>, D::Error> {
    let args = Vec::<String>::deserialize(deserializer)?;
    if args.len() > MAX_TOOL_ARGS {
        return Err(serde::de::Error::custom(format!(
            "editor.tools args may contain at most {MAX_TOOL_ARGS} entries"
        )));
    }
    for arg in &args {
        if arg.len() > MAX_TOOL_ARG_LEN {
            return Err(serde::de::Error::custom(format!(
                "editor.tools arg exceeds the {MAX_TOOL_ARG_LEN}-byte limit"
            )));
        }
        if arg.contains('\0') {
            return Err(serde::de::Error::custom(
                "editor.tools args must not contain NUL bytes",
            ));
        }
    }
    Ok(args)
}

fn deserialize_timeout_ms<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<u64>, D::Error> {
    let value = Option::<u64>::deserialize(deserializer)?;
    if let Some(ms) = value
        && !(MIN_TOOL_TIMEOUT_MS..=MAX_TOOL_TIMEOUT_MS).contains(&ms)
    {
        return Err(serde::de::Error::custom(format!(
            "editor.tools timeout-ms must be from {MIN_TOOL_TIMEOUT_MS} to {MAX_TOOL_TIMEOUT_MS}"
        )));
    }
    Ok(value)
}

fn deserialize_trusted_folders<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<String>, D::Error> {
    let folders = Vec::<String>::deserialize(deserializer)?;
    if folders.len() > MAX_TRUSTED_FOLDERS {
        return Err(serde::de::Error::custom(format!(
            "editor.trusted-folders may contain at most {MAX_TRUSTED_FOLDERS} entries"
        )));
    }
    for folder in &folders {
        validate_path_entry(folder, "editor.trusted-folders").map_err(serde::de::Error::custom)?;
    }
    Ok(folders)
}

fn deserialize_tools_map<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, EditorTools>, D::Error> {
    let tools = BTreeMap::<String, EditorTools>::deserialize(deserializer)?;
    if tools.len() > MAX_EDITOR_TOOLS {
        return Err(serde::de::Error::custom(format!(
            "editor.tools may configure at most {MAX_EDITOR_TOOLS} extensions"
        )));
    }
    for key in tools.keys() {
        validate_extension_key(key).map_err(serde::de::Error::custom)?;
    }
    Ok(tools)
}
