//! Pure JSON-RPC 2.0 and LSP 3.17 message builders and response parsers (`initialize`,
//! `didOpen`, `didChange`, `publishDiagnostics`, `hover`, `definition`, `shutdown`, `exit`).

use std::path::{Path, PathBuf};

use navo_ui::window_view::{
    LspDiagnostic, LspHover, LspLocation, LspPosition, LspRange, LspSeverity,
};
use serde_json::{Value, json};

/// Maximum diagnostics accepted from one `textDocument/publishDiagnostics` notification.
pub const MAX_DIAGNOSTICS: usize = 2048;

/// Maximum definition locations accepted from one `textDocument/definition` response.
const MAX_DEFINITIONS: usize = 128;

/// Converts a local filesystem `path` to an RFC 8089 `file://` URI suitable for LSP messages.
/// Handles POSIX paths (`/a/b`) and Windows drive paths (`C:\a\b` -> `file:///C:/a/b`).
#[must_use]
pub fn path_to_file_uri(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let stripped = raw
        .strip_prefix(r"\\?\UNC\")
        .map(|rest| format!("//{rest}"))
        .or_else(|| raw.strip_prefix(r"\\?\").map(str::to_owned))
        .unwrap_or_else(|| raw.into_owned());
    let slashes = stripped.replace('\\', "/");
    let mut uri = String::with_capacity(slashes.len() + 10);
    uri.push_str("file://");
    if !slashes.starts_with('/') {
        uri.push('/');
    }
    for byte in slashes.bytes() {
        if is_uri_path_safe(byte) {
            uri.push(byte as char);
        } else {
            uri.push('%');
            uri.push(hex_digit(byte >> 4));
            uri.push(hex_digit(byte & 0x0f));
        }
    }
    uri
}

/// Converts a `file://` URI back into a [`PathBuf`], percent-decoding UTF-8 segments.
#[must_use]
pub fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    if !rest.starts_with('/') {
        return None;
    }
    let decoded = percent_decode(rest)?;
    // On Windows-style `file:///C:/foo`, strip the leading `/` before the drive letter.
    let bytes = decoded.as_bytes();
    if bytes.len() >= 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b':' {
        return Some(PathBuf::from(&decoded[1..]));
    }
    Some(PathBuf::from(decoded))
}

/// Maps a file extension (or explicit config override) to an LSP `languageId`.
#[must_use]
pub fn language_id_for(ext: &str, configured: Option<&str>) -> String {
    if let Some(id) = configured.map(str::trim).filter(|id| !id.is_empty()) {
        return id.to_owned();
    }
    let ext = ext.trim_start_matches('.').to_ascii_lowercase();
    match ext.as_str() {
        "rs" => "rust",
        "py" => "python",
        "ts" => "typescript",
        "tsx" => "typescriptreact",
        "js" | "mjs" | "cjs" => "javascript",
        "jsx" => "javascriptreact",
        "go" => "go",
        "c" | "h" => "c",
        "cpp" | "cc" | "cxx" | "hpp" | "hh" => "cpp",
        "cs" => "csharp",
        "java" => "java",
        "kt" | "kts" => "kotlin",
        "rb" => "ruby",
        "sh" | "bash" | "zsh" => "shellscript",
        "yaml" | "yml" => "yaml",
        "md" | "markdown" => "markdown",
        other => other,
    }
    .to_owned()
}

/// Builds the LSP `initialize` request advertising UTF-16 positions, diagnostics, hover and
/// go-to-definition support.
#[must_use]
pub fn initialize_request(id: u64, root_uri: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "initialize",
        "params": {
            "processId": std::process::id(),
            "rootUri": root_uri,
            "capabilities": {
                "general": {
                    "positionEncodings": ["utf-16"]
                },
                "textDocument": {
                    "synchronization": {
                        "dynamicRegistration": false,
                        "willSave": false,
                        "didSave": false
                    },
                    "publishDiagnostics": {},
                    "hover": {
                        "contentFormat": ["markdown", "plaintext"]
                    },
                    "definition": {
                        "linkSupport": true
                    }
                }
            }
        }
    })
}

/// Builds the LSP `initialized` notification.
#[must_use]
pub fn initialized_notification() -> Value {
    json!({
        "jsonrpc": "2.0",
        "method": "initialized",
        "params": {}
    })
}

/// Builds `textDocument/didOpen`.
#[must_use]
pub fn did_open_notification(uri: &str, language_id: &str, version: i32, text: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didOpen",
        "params": {
            "textDocument": {
                "uri": uri,
                "languageId": language_id,
                "version": version,
                "text": text
            }
        }
    })
}

/// Builds full-text `textDocument/didChange`.
#[must_use]
pub fn did_change_notification(uri: &str, version: i32, text: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didChange",
        "params": {
            "textDocument": {
                "uri": uri,
                "version": version
            },
            "contentChanges": [{ "text": text }]
        }
    })
}

/// Builds `textDocument/didClose`.
#[must_use]
pub fn did_close_notification(uri: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "method": "textDocument/didClose",
        "params": {
            "textDocument": { "uri": uri }
        }
    })
}

/// Builds `textDocument/hover` at `pos`.
#[must_use]
pub fn hover_request(id: u64, uri: &str, pos: LspPosition) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "textDocument/hover",
        "params": {
            "textDocument": { "uri": uri },
            "position": { "line": pos.line, "character": pos.character }
        }
    })
}

/// Builds `textDocument/definition` at `pos`.
#[must_use]
pub fn definition_request(id: u64, uri: &str, pos: LspPosition) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "textDocument/definition",
        "params": {
            "textDocument": { "uri": uri },
            "position": { "line": pos.line, "character": pos.character }
        }
    })
}

/// Builds the LSP `shutdown` request.
#[must_use]
pub fn shutdown_request(id: u64) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "shutdown",
        "params": Value::Null
    })
}

/// Builds the LSP `exit` notification.
#[must_use]
pub fn exit_notification() -> Value {
    json!({
        "jsonrpc": "2.0",
        "method": "exit",
        "params": Value::Null
    })
}

/// Builds a benign `null` response for server-initiated requests (such as `client/registerCapability`).
#[must_use]
pub fn null_response(id: &Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": Value::Null
    })
}

/// Parses `textDocument/publishDiagnostics` params if they target `expected_uri`, capping the
/// returned list at [`MAX_DIAGNOSTICS`].
#[must_use]
pub fn parse_publish_diagnostics(params: &Value, expected_uri: &str) -> Option<Vec<LspDiagnostic>> {
    let uri = params.get("uri")?.as_str()?;
    if !uris_match(uri, expected_uri) {
        return None;
    }
    let items = params.get("diagnostics")?.as_array()?;
    let diagnostics = items
        .iter()
        .take(MAX_DIAGNOSTICS)
        .filter_map(parse_diagnostic)
        .collect();
    Some(diagnostics)
}

/// Parses a `textDocument/hover` response `result` into [`LspHover`].
#[must_use]
pub fn parse_hover_result(result: &Value) -> Option<LspHover> {
    if result.is_null() {
        return None;
    }
    let contents = result.get("contents")?;
    let markdown = extract_hover_markdown(contents)?;
    if markdown.trim().is_empty() {
        return None;
    }
    let range = result.get("range").and_then(parse_range);
    Some(LspHover { markdown, range })
}

/// Parses a `textDocument/definition` response `result` (null, `Location`, `Location[]` or
/// `LocationLink[]`), capped at [`MAX_DEFINITIONS`].
#[must_use]
pub fn parse_definition_result(result: &Value) -> Vec<LspLocation> {
    if result.is_null() {
        return Vec::new();
    }
    if let Some(items) = result.as_array() {
        return items
            .iter()
            .take(MAX_DEFINITIONS)
            .filter_map(parse_location_or_link)
            .collect();
    }
    parse_location_or_link(result).into_iter().collect()
}

fn parse_diagnostic(value: &Value) -> Option<LspDiagnostic> {
    let range = parse_range(value.get("range")?)?;
    let message = value.get("message")?.as_str()?.to_owned();
    let severity = match value.get("severity").and_then(Value::as_u64) {
        Some(1) | None => LspSeverity::Error,
        Some(2) => LspSeverity::Warning,
        Some(3) => LspSeverity::Information,
        Some(_) => LspSeverity::Hint,
    };
    Some(LspDiagnostic {
        range,
        severity,
        message,
    })
}

fn parse_range(value: &Value) -> Option<LspRange> {
    Some(LspRange {
        start: parse_position(value.get("start")?)?,
        end: parse_position(value.get("end")?)?,
    })
}

fn parse_position(value: &Value) -> Option<LspPosition> {
    let line = u32::try_from(value.get("line")?.as_u64()?).ok()?;
    let character = u32::try_from(value.get("character")?.as_u64()?).ok()?;
    Some(LspPosition { line, character })
}

fn parse_location_or_link(value: &Value) -> Option<LspLocation> {
    if let Some(uri) = value.get("targetUri").and_then(Value::as_str) {
        let range = parse_range(value.get("targetRange")?)?;
        let selection_range = value
            .get("targetSelectionRange")
            .and_then(parse_range)
            .unwrap_or(range);
        let origin_range = value.get("originSelectionRange").and_then(parse_range);
        return Some(LspLocation {
            uri: uri.to_owned(),
            range,
            selection_range,
            origin_range,
        });
    }
    let uri = value.get("uri")?.as_str()?;
    let range = parse_range(value.get("range")?)?;
    Some(LspLocation {
        uri: uri.to_owned(),
        range,
        selection_range: range,
        origin_range: None,
    })
}

fn extract_hover_markdown(contents: &Value) -> Option<String> {
    if let Some(text) = contents.as_str() {
        return Some(text.to_owned());
    }
    if let Some(items) = contents.as_array() {
        let parts: Vec<String> = items.iter().filter_map(format_marked_string).collect();
        return (!parts.is_empty()).then(|| parts.join("\n\n"));
    }
    format_marked_string(contents)
}

fn format_marked_string(value: &Value) -> Option<String> {
    if let Some(text) = value.as_str() {
        return Some(text.to_owned());
    }
    let body = value.get("value")?.as_str()?;
    if let Some(language) = value.get("language").and_then(Value::as_str) {
        return Some(format!("```{language}\n{body}\n```"));
    }
    Some(body.to_owned())
}

fn uris_match(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    match (file_uri_to_path(a), file_uri_to_path(b)) {
        (Some(pa), Some(pb)) => {
            if cfg!(windows) {
                pa.to_string_lossy()
                    .eq_ignore_ascii_case(&pb.to_string_lossy())
            } else {
                pa == pb
            }
        }
        _ => false,
    }
}

fn is_uri_path_safe(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b':' | b'-' | b'_' | b'.' | b'~')
}

fn hex_digit(nibble: u8) -> char {
    match nibble {
        0..=9 => (b'0' + nibble) as char,
        _ => (b'A' + (nibble - 10)) as char,
    }
}

fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let hi = decode_hex(*bytes.get(index + 1)?)?;
            let lo = decode_hex(*bytes.get(index + 2)?)?;
            out.push((hi << 4) | lo);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn decode_hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}
