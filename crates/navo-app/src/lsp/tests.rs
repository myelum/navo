//! Unit and integration tests for the opt-in stdio JSON-RPC LSP bridge (E15a):
//! bounded framing, URI/protocol parsing, full in-process stdio pipe lifecycle,
//! strict opt-in + executable guards, and guaranteed child process termination on drop.

use std::io::{BufReader, Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use navo_core::Location;
use navo_store::{Editor as EditorSettings, LspServerConfig};
use navo_ui::window_view::{LspDiagnostic, LspOpen, LspPosition, LspRange, LspSeverity};
use serde_json::{Value, json};

use super::LiveLsp;
use super::client::{LspClient, LspDocumentInit, LspError, LspTimeouts};
use super::framing::{self, FrameError, MAX_MESSAGE_BYTES};
use super::process::LspProcess;
use super::protocol;

fn fast_timeouts() -> LspTimeouts {
    LspTimeouts {
        initialize: Duration::from_secs(2),
        request: Duration::from_secs(2),
        shutdown: Duration::from_millis(400),
        exit_grace: Duration::from_millis(150),
    }
}

fn pipe_pair() -> (
    std::io::PipeWriter,
    std::io::PipeReader,
    std::io::PipeWriter,
    std::io::PipeReader,
) {
    let (server_rx, client_tx) = std::io::pipe().expect("c2s pipe");
    let (client_rx, server_tx) = std::io::pipe().expect("s2c pipe");
    (client_tx, client_rx, server_tx, server_rx)
}

#[test]
fn framing_round_trips_multiple_json_messages_with_extra_headers() {
    let mut wire = Vec::new();
    let first = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize"});
    let second = json!({"jsonrpc": "2.0", "method": "initialized", "params": {}});
    let body_one = serde_json::to_vec(&first).unwrap();
    write!(
        wire,
        "Content-Type: application/vscode-jsonrpc; charset=utf-8\r\ncontent-length: {}\r\n\r\n",
        body_one.len()
    )
    .unwrap();
    wire.extend_from_slice(&body_one);
    framing::write_json(&mut wire, &second).unwrap();

    let mut reader = BufReader::new(Cursor::new(wire));
    assert_eq!(
        framing::read_json(&mut reader, MAX_MESSAGE_BYTES).unwrap(),
        Some(first)
    );
    assert_eq!(
        framing::read_json(&mut reader, MAX_MESSAGE_BYTES).unwrap(),
        Some(second)
    );
    assert_eq!(
        framing::read_json(&mut reader, MAX_MESSAGE_BYTES).unwrap(),
        None
    );
}

#[test]
fn framing_rejects_oversized_content_length_without_allocating() {
    let raw = format!("Content-Length: {}\r\n\r\n{{}}", usize::MAX / 2);
    let mut reader = BufReader::new(Cursor::new(raw.into_bytes()));
    let err = framing::read_frame(&mut reader, 1024).unwrap_err();
    assert!(
        matches!(err, FrameError::MessageTooLarge { cap: 1024, .. }),
        "{err:?}"
    );
}

#[test]
fn framing_rejects_missing_duplicate_and_invalid_content_length() {
    let missing = b"Content-Type: application/json\r\n\r\n{}";
    let err = framing::read_frame(&mut BufReader::new(Cursor::new(missing)), 1024).unwrap_err();
    assert!(matches!(err, FrameError::MissingContentLength), "{err:?}");

    let dup = b"Content-Length: 2\r\nContent-Length: 2\r\n\r\n{}";
    let err = framing::read_frame(&mut BufReader::new(Cursor::new(dup)), 1024).unwrap_err();
    assert!(matches!(err, FrameError::DuplicateContentLength), "{err:?}");

    let bad = b"Content-Length: -5\r\n\r\n";
    let err = framing::read_frame(&mut BufReader::new(Cursor::new(bad)), 1024).unwrap_err();
    assert!(
        matches!(err, FrameError::InvalidContentLength(_)),
        "{err:?}"
    );
}

#[test]
fn framing_rejects_header_line_over_cap_and_too_many_headers() {
    let huge_line = vec![b'X'; 5000];
    let err = framing::read_frame(&mut BufReader::new(Cursor::new(huge_line)), 1024).unwrap_err();
    assert!(matches!(err, FrameError::HeaderTooLong), "{err:?}");

    let many = "X-Pad: 1\r\n".repeat(40) + "\r\n";
    let err =
        framing::read_frame(&mut BufReader::new(Cursor::new(many.into_bytes())), 1024).unwrap_err();
    assert!(matches!(err, FrameError::TooManyHeaders), "{err:?}");
}

#[test]
fn framing_reports_truncated_body_as_unexpected_eof() {
    let raw = b"Content-Length: 100\r\n\r\n{\"a\":1}";
    let err = framing::read_frame(&mut BufReader::new(Cursor::new(raw)), 1024).unwrap_err();
    assert!(matches!(err, FrameError::UnexpectedEof), "{err:?}");
}

#[test]
fn file_uri_round_trips_unix_windows_and_percent_encoded_paths() {
    let unix = Path::new("/tmp/my project/hello #1%.rs");
    let uri = protocol::path_to_file_uri(unix);
    assert_eq!(uri, "file:///tmp/my%20project/hello%20%231%25.rs");
    assert_eq!(protocol::file_uri_to_path(&uri), Some(unix.to_path_buf()));

    let win = Path::new(r"C:\Users\admin\my code\main.rs");
    let win_uri = protocol::path_to_file_uri(win);
    assert_eq!(win_uri, "file:///C:/Users/admin/my%20code/main.rs");
    assert_eq!(
        protocol::file_uri_to_path(&win_uri),
        Some(PathBuf::from("C:/Users/admin/my code/main.rs"))
    );
}

#[test]
fn parse_publish_diagnostics_maps_severities_filters_uri_and_enforces_cap() {
    let uri = "file:///work/main.rs";
    let mismatched = json!({ "uri": "file:///work/other.rs", "diagnostics": [] });
    assert!(protocol::parse_publish_diagnostics(&mismatched, uri).is_none());

    let params = json!({
        "uri": uri,
        "diagnostics": [
            { "range": { "start": { "line": 1, "character": 2 }, "end": { "line": 1, "character": 5 } }, "severity": 1, "message": "err" },
            { "range": { "start": { "line": 2, "character": 0 }, "end": { "line": 2, "character": 3 } }, "severity": 2, "message": "warn" },
            { "range": { "start": { "line": 3, "character": 0 }, "end": { "line": 3, "character": 1 } }, "severity": 3, "message": "info" },
            { "range": { "start": { "line": 4, "character": 0 }, "end": { "line": 4, "character": 1 } }, "severity": 4, "message": "hint" }
        ]
    });
    let diags = protocol::parse_publish_diagnostics(&params, uri).unwrap();
    assert_eq!(diags.len(), 4);
    assert_eq!(diags[0].severity, LspSeverity::Error);
    assert_eq!(diags[1].severity, LspSeverity::Warning);
    assert_eq!(diags[2].severity, LspSeverity::Information);
    assert_eq!(diags[3].severity, LspSeverity::Hint);

    let flood_item = json!({
        "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 1 } },
        "severity": 1,
        "message": "x"
    });
    let flood = json!({
        "uri": uri,
        "diagnostics": vec![flood_item; protocol::MAX_DIAGNOSTICS + 50]
    });
    let capped = protocol::parse_publish_diagnostics(&flood, uri).unwrap();
    assert_eq!(capped.len(), protocol::MAX_DIAGNOSTICS);
}

#[test]
fn parse_hover_supports_markup_marked_string_and_array_shapes() {
    assert!(protocol::parse_hover_result(&Value::Null).is_none());

    let markup = json!({
        "contents": { "kind": "markdown", "value": "**fn foo()**" },
        "range": { "start": { "line": 0, "character": 3 }, "end": { "line": 0, "character": 6 } }
    });
    let parsed = protocol::parse_hover_result(&markup).unwrap();
    assert_eq!(parsed.markdown, "**fn foo()**");
    assert_eq!(
        parsed.range,
        Some(LspRange {
            start: LspPosition {
                line: 0,
                character: 3
            },
            end: LspPosition {
                line: 0,
                character: 6
            },
        })
    );

    let array = json!({
        "contents": [
            { "language": "rust", "value": "let x: i32" },
            "A local binding."
        ]
    });
    let parsed = protocol::parse_hover_result(&array).unwrap();
    assert_eq!(
        parsed.markdown,
        "```rust\nlet x: i32\n```\n\nA local binding."
    );
}

#[test]
fn parse_definition_supports_null_location_array_and_location_links() {
    assert!(protocol::parse_definition_result(&Value::Null).is_empty());

    let single = json!({
        "uri": "file:///work/lib.rs",
        "range": { "start": { "line": 10, "character": 0 }, "end": { "line": 10, "character": 4 } }
    });
    let locs = protocol::parse_definition_result(&single);
    assert_eq!(locs.len(), 1);
    assert_eq!(locs[0].uri, "file:///work/lib.rs");
    assert_eq!(locs[0].selection_range.start.line, 10);

    let links = json!([
        {
            "originSelectionRange": { "start": { "line": 1, "character": 4 }, "end": { "line": 1, "character": 7 } },
            "targetUri": "file:///work/def.rs",
            "targetRange": { "start": { "line": 20, "character": 0 }, "end": { "line": 25, "character": 1 } },
            "targetSelectionRange": { "start": { "line": 20, "character": 3 }, "end": { "line": 20, "character": 6 } }
        }
    ]);
    let locs = protocol::parse_definition_result(&links);
    assert_eq!(locs.len(), 1);
    assert_eq!(locs[0].uri, "file:///work/def.rs");
    assert_eq!(locs[0].selection_range.start.character, 3);
    assert!(locs[0].origin_range.is_some());
}

fn handle_mock_server_method(
    method: &str,
    msg: &Value,
    server_doc: &str,
    server_tx: &mut std::io::PipeWriter,
) -> bool {
    match method {
        "initialize" => {
            let reply =
                json!({ "jsonrpc": "2.0", "id": msg["id"], "result": { "capabilities": {} } });
            framing::write_json(server_tx, &reply).unwrap();
        }
        "textDocument/didOpen" => {
            let reg = json!({
                "jsonrpc": "2.0",
                "id": 99,
                "method": "client/registerCapability",
                "params": {}
            });
            framing::write_json(server_tx, &reg).unwrap();
            let diags = json!({
                "jsonrpc": "2.0",
                "method": "textDocument/publishDiagnostics",
                "params": {
                    "uri": server_doc,
                    "diagnostics": [{
                        "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 3 } },
                        "severity": 1,
                        "message": "open error"
                    }]
                }
            });
            framing::write_json(server_tx, &diags).unwrap();
        }
        "textDocument/didChange" => {
            let text = msg["params"]["contentChanges"][0]["text"]
                .as_str()
                .unwrap_or_default();
            let list = if text.contains("fixed") {
                json!([])
            } else {
                json!([{
                    "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 1 } },
                    "severity": 2,
                    "message": "still broken"
                }])
            };
            let note = json!({
                "jsonrpc": "2.0",
                "method": "textDocument/publishDiagnostics",
                "params": { "uri": server_doc, "diagnostics": list }
            });
            framing::write_json(server_tx, &note).unwrap();
        }
        "textDocument/hover" => {
            let line = msg["params"]["position"]["line"].as_u64().unwrap();
            let reply = json!({
                "jsonrpc": "2.0",
                "id": msg["id"],
                "result": {
                    "contents": { "kind": "markdown", "value": format!("hover line {line}") }
                }
            });
            framing::write_json(server_tx, &reply).unwrap();
        }
        "textDocument/definition" => {
            let reply = json!({
                "jsonrpc": "2.0",
                "id": msg["id"],
                "result": [{
                    "uri": server_doc,
                    "range": { "start": { "line": 5, "character": 0 }, "end": { "line": 5, "character": 4 } }
                }]
            });
            framing::write_json(server_tx, &reply).unwrap();
        }
        "shutdown" => {
            let reply = json!({ "jsonrpc": "2.0", "id": msg["id"], "result": Value::Null });
            framing::write_json(server_tx, &reply).unwrap();
        }
        "exit" => return true,
        _ => {}
    }
    false
}

fn spawn_mock_lsp_server(
    mut server_tx: std::io::PipeWriter,
    server_rx: std::io::PipeReader,
    server_doc: String,
    seen_methods: Arc<Mutex<Vec<String>>>,
    reg_flag: Arc<AtomicBool>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mut reader = BufReader::new(server_rx);
        while let Ok(Some(msg)) = framing::read_json(&mut reader, MAX_MESSAGE_BYTES) {
            if msg.get("method").is_none() && msg.get("id") == Some(&json!(99)) {
                reg_flag.store(true, Ordering::SeqCst);
                continue;
            }
            let Some(method) = msg.get("method").and_then(Value::as_str) else {
                continue;
            };
            seen_methods.lock().unwrap().push(method.to_owned());
            if handle_mock_server_method(method, &msg, &server_doc, &mut server_tx) {
                break;
            }
        }
    })
}

#[test]
fn stdio_client_full_lifecycle_open_change_diagnostics_hover_definition_and_shutdown() {
    let (client_tx, client_rx, server_tx, server_rx) = pipe_pair();
    let doc_uri = "file:///work/main.rs".to_owned();
    let seen_methods = Arc::new(Mutex::new(Vec::<String>::new()));
    let server_replied_to_reg = Arc::new(AtomicBool::new(false));
    let server = spawn_mock_lsp_server(
        server_tx,
        server_rx,
        doc_uri.clone(),
        Arc::clone(&seen_methods),
        Arc::clone(&server_replied_to_reg),
    );

    let (diag_tx, diag_rx) = mpsc::sync_channel::<Vec<LspDiagnostic>>(8);
    let init = LspDocumentInit {
        root_uri: "file:///work".to_owned(),
        doc_uri: doc_uri.clone(),
        language_id: "rust".to_owned(),
        text: "let x = bad;".to_owned(),
        on_diagnostics: Arc::new(move |diags| {
            let _ = diag_tx.send(diags);
        }),
    };
    let client = LspClient::from_io(client_tx, client_rx, None, init, fast_timeouts()).unwrap();

    let first_diags = diag_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(first_diags.len(), 1);
    assert_eq!(first_diags[0].message, "open error");

    client.notify_change(2, "let x = fixed;").unwrap();
    let second_diags = diag_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(second_diags.is_empty(), "{second_diags:?}");

    let hover = client
        .hover(LspPosition {
            line: 3,
            character: 2,
        })
        .unwrap()
        .expect("hover payload");
    assert_eq!(hover.markdown, "hover line 3");

    let defs = client
        .definition(LspPosition {
            line: 0,
            character: 4,
        })
        .unwrap();
    assert_eq!(defs.len(), 1);
    assert_eq!(defs[0].uri, doc_uri);
    assert_eq!(defs[0].selection_range.start.line, 5);

    drop(client);
    server.join().unwrap();

    assert!(server_replied_to_reg.load(Ordering::SeqCst));
    let log = seen_methods.lock().unwrap().clone();
    for expected in [
        "initialize",
        "initialized",
        "textDocument/didOpen",
        "textDocument/didChange",
        "textDocument/hover",
        "textDocument/definition",
        "textDocument/didClose",
        "shutdown",
        "exit",
    ] {
        assert!(
            log.iter().any(|m| m == expected),
            "missing {expected}: {log:?}"
        );
    }
}

#[test]
fn stdio_client_times_out_stalled_request_and_handles_server_error() {
    let (client_tx, client_rx, mut server_tx, server_rx) = pipe_pair();
    let server = thread::spawn(move || {
        let mut reader = BufReader::new(server_rx);
        while let Ok(Some(msg)) = framing::read_json(&mut reader, MAX_MESSAGE_BYTES) {
            match msg.get("method").and_then(Value::as_str) {
                Some("initialize") => {
                    let id = msg["id"].clone();
                    framing::write_json(
                        &mut server_tx,
                        &json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
                    )
                    .unwrap();
                }
                // Intentionally never reply to hover -> forces timeout.
                Some("textDocument/hover") => {}
                Some("textDocument/definition") => {
                    let id = msg["id"].clone();
                    framing::write_json(
                        &mut server_tx,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": { "code": -32601, "message": "method not found" }
                        }),
                    )
                    .unwrap();
                }
                Some("shutdown") => {
                    let id = msg["id"].clone();
                    let _ = framing::write_json(
                        &mut server_tx,
                        &json!({ "jsonrpc": "2.0", "id": id, "result": Value::Null }),
                    );
                }
                Some("exit") => break,
                _ => {}
            }
        }
    });

    let timeouts = LspTimeouts {
        initialize: Duration::from_secs(2),
        request: Duration::from_millis(120),
        shutdown: Duration::from_millis(300),
        exit_grace: Duration::from_millis(100),
    };
    let init = LspDocumentInit {
        root_uri: "file:///work".to_owned(),
        doc_uri: "file:///work/a.rs".to_owned(),
        language_id: "rust".to_owned(),
        text: String::new(),
        on_diagnostics: Arc::new(|_| {}),
    };
    let client = LspClient::from_io(client_tx, client_rx, None, init, timeouts).unwrap();

    let started = Instant::now();
    let hover_err = client.hover(LspPosition::default()).unwrap_err();
    assert!(
        matches!(hover_err, LspError::Timeout("textDocument/hover")),
        "{hover_err:?}"
    );
    assert!(started.elapsed() < Duration::from_secs(2));

    let def_err = client.definition(LspPosition::default()).unwrap_err();
    assert!(
        matches!(def_err, LspError::Server { code: -32601, .. }),
        "{def_err:?}"
    );

    drop(client);
    server.join().unwrap();
}

#[test]
fn stdio_client_wakes_pending_request_immediately_on_server_eof() {
    let (client_tx, client_rx, mut server_tx, server_rx) = pipe_pair();
    let server = thread::spawn(move || {
        let mut reader = BufReader::new(server_rx);
        while let Ok(Some(msg)) = framing::read_json(&mut reader, MAX_MESSAGE_BYTES) {
            match msg.get("method").and_then(Value::as_str) {
                Some("initialize") => {
                    let id = msg["id"].clone();
                    framing::write_json(
                        &mut server_tx,
                        &json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
                    )
                    .unwrap();
                }
                Some("textDocument/hover") => {
                    // Simulate server crash: drop stdout immediately without replying.
                    drop(server_tx);
                    return;
                }
                _ => {}
            }
        }
    });

    let init = LspDocumentInit {
        root_uri: "file:///work".to_owned(),
        doc_uri: "file:///work/a.rs".to_owned(),
        language_id: "rust".to_owned(),
        text: String::new(),
        on_diagnostics: Arc::new(|_| {}),
    };
    let client = LspClient::from_io(client_tx, client_rx, None, init, fast_timeouts()).unwrap();
    let started = Instant::now();
    let err = client.hover(LspPosition::default()).unwrap_err();
    assert!(matches!(err, LspError::Closed), "{err:?}");
    assert!(started.elapsed() < Duration::from_secs(1));
    drop(client);
    server.join().unwrap();
}

#[test]
fn live_lsp_spawns_nothing_by_default_or_when_disabled() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("main.rs");
    std::fs::write(&file, "fn main() {}\n").unwrap();
    let loc = Location::new(file.to_str().unwrap()).unwrap();

    // Default: no config -> Ok(None), zero processes spawned.
    let live = LiveLsp::default();
    let hook = live.open_hook();
    let open = || LspOpen {
        location: loc.clone(),
        language_id: "rust".to_owned(),
        text: "fn main() {}\n".to_owned(),
        on_diagnostics: Arc::new(|_| {}),
    };
    assert!(hook(open()).unwrap().is_none());

    // Configured with enabled = false -> still Ok(None), even if command is invalid!
    let mut editor = EditorSettings::default();
    editor.lsp.insert(
        "rs".to_owned(),
        LspServerConfig {
            enabled: false,
            command: "/nonexistent/does-not-exist".to_owned(),
            args: Vec::new(),
            language_id: None,
        },
    );
    live.apply(&editor);
    assert!(hook(open()).unwrap().is_none());
}

#[test]
fn live_lsp_refuses_relative_missing_shell_and_repo_local_commands() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    let file = dir.path().join("main.rs");
    std::fs::write(&file, "fn main() {}\n").unwrap();
    let loc = Location::new(file.to_str().unwrap()).unwrap();

    let live = LiveLsp::default();
    let hook = live.open_hook_with_timeouts(fast_timeouts());

    let try_cmd = |command: &str| {
        let mut editor = EditorSettings::default();
        editor.lsp.insert(
            "rs".to_owned(),
            LspServerConfig {
                enabled: true,
                command: command.to_owned(),
                args: Vec::new(),
                language_id: None,
            },
        );
        live.apply(&editor);
        hook(LspOpen {
            location: loc.clone(),
            language_id: "rust".to_owned(),
            text: String::new(),
            on_diagnostics: Arc::new(|_| {}),
        })
    };

    // Relative command refused.
    assert!(try_cmd("rust-analyzer").is_err());
    // Missing absolute path refused.
    assert!(try_cmd(dir.path().join("no-such-lsp").to_str().unwrap()).is_err());
    // Shell refused on Unix.
    #[cfg(unix)]
    assert!(try_cmd("/bin/sh").is_err());
    // Repo-local binary refused.
    #[cfg(unix)]
    {
        let planted = dir.path().join("fake-lsp");
        std::fs::copy("/bin/cat", &planted).unwrap();
        assert!(try_cmd(planted.to_str().unwrap()).is_err());
    }
}

#[cfg(unix)]
fn sleeper_cmd() -> (PathBuf, Vec<String>) {
    (PathBuf::from("/bin/sleep"), vec!["30".to_owned()])
}

#[cfg(windows)]
fn sleeper_cmd() -> (PathBuf, Vec<String>) {
    (
        PathBuf::from(r"C:\Windows\System32\PING.EXE"),
        ["-n", "30", "127.0.0.1"].map(str::to_owned).to_vec(),
    )
}

#[cfg(unix)]
fn is_process_gone(pid: u32) -> bool {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return false;
    };
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        // SAFETY: kill with signal 0 checks process existence without delivering a signal.
        let alive = unsafe { libc::kill(pid, 0) } == 0;
        if !alive && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
            return true;
        }
        thread::yield_now();
    }
    false
}

#[test]
fn lsp_process_drop_kills_stubborn_child_so_server_never_outlives_viewer() {
    let dir = tempfile::tempdir().unwrap();
    let (exe, args) = sleeper_cmd();
    let (process, stdin, stdout) = LspProcess::spawn(&exe, &args, dir.path()).unwrap();
    let pid = process.id();

    // Ensure the pipes are real and open while the process lives.
    drop(stdin);
    let mut stdout = stdout;
    let mut probe = [0_u8; 1];
    drop(process);
    // After Drop, the process is killed and stdout hits EOF immediately.
    assert_eq!(stdout.read(&mut probe).unwrap(), 0);
    #[cfg(unix)]
    assert!(is_process_gone(pid), "LSP child {pid} survived drop");
    let _ = pid;
}

#[test]
fn live_lsp_kills_unresponsive_server_when_initialize_times_out() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("main.rs");
    std::fs::write(&file, "fn main() {}\n").unwrap();
    let loc = Location::new(file.to_str().unwrap()).unwrap();
    let (exe, args) = sleeper_cmd();

    let mut editor = EditorSettings::default();
    editor
        .trusted_folders
        .push(dir.path().to_str().unwrap().to_owned());
    editor.lsp.insert(
        "rs".to_owned(),
        LspServerConfig {
            enabled: true,
            command: exe.to_str().unwrap().to_owned(),
            args,
            language_id: None,
        },
    );
    let live = LiveLsp::default();
    live.apply(&editor);
    let timeouts = LspTimeouts {
        initialize: Duration::from_millis(150),
        request: Duration::from_millis(150),
        shutdown: Duration::from_millis(100),
        exit_grace: Duration::from_millis(50),
    };
    let hook = live.open_hook_with_timeouts(timeouts);
    let started = Instant::now();
    let result = hook(LspOpen {
        location: loc,
        language_id: "rust".to_owned(),
        text: "fn main() {}\n".to_owned(),
        on_diagnostics: Arc::new(|_| {}),
    });
    assert!(result.is_err());
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "handshake timeout took {:?}",
        started.elapsed()
    );
}

#[test]
fn lsp_client_spawn_records_child_pid_and_kills_on_drop() {
    // Wrap a real child process with in-process pipes via from_io to verify LspClient::drop
    // terminates the attached LspProcess even when the process ignores JSON-RPC shutdown.
    let dir = tempfile::tempdir().unwrap();
    let (exe, args) = sleeper_cmd();
    let (process, _child_stdin, _child_stdout) =
        LspProcess::spawn(&exe, &args, dir.path()).unwrap();
    let (client_tx, client_rx, mut server_tx, server_rx) = pipe_pair();
    let server = thread::spawn(move || {
        let mut reader = BufReader::new(server_rx);
        while let Ok(Some(msg)) = framing::read_json(&mut reader, MAX_MESSAGE_BYTES) {
            if msg.get("method").and_then(Value::as_str) == Some("initialize") {
                let id = msg["id"].clone();
                let _ = framing::write_json(
                    &mut server_tx,
                    &json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
                );
            }
        }
    });

    let init = LspDocumentInit {
        root_uri: "file:///work".to_owned(),
        doc_uri: "file:///work/a.rs".to_owned(),
        language_id: "rust".to_owned(),
        text: "fn main() {}".to_owned(),
        on_diagnostics: Arc::new(|_| {}),
    };
    let timeouts = LspTimeouts {
        initialize: Duration::from_secs(2),
        request: Duration::from_secs(1),
        shutdown: Duration::from_millis(80),
        exit_grace: Duration::from_millis(50),
    };
    let client = LspClient::from_io(client_tx, client_rx, Some(process), init, timeouts).unwrap();
    let pid = client.child_pid().expect("child pid");
    drop(client);
    #[cfg(unix)]
    assert!(is_process_gone(pid), "LSP child {pid} outlived client drop");
    let _ = pid;
    let _ = server.join();
}

#[cfg(unix)]
#[test]
fn lsp_process_terminate_kills_grandchildren_after_clean_leader_exit() {
    struct KillGroupGuard(u32);
    impl Drop for KillGroupGuard {
        fn drop(&mut self) {
            if let Ok(pid) = libc::pid_t::try_from(self.0) {
                // SAFETY: negative pid sends SIGKILL to the test process group on cleanup.
                unsafe { libc::kill(-pid, libc::SIGKILL) };
            }
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let (mut process, stdin, mut stdout) = LspProcess::spawn(
        Path::new("/bin/sh"),
        &["-c".to_owned(), "sleep 30 & exit 0".to_owned()],
        dir.path(),
    )
    .unwrap();
    let _cleanup = KillGroupGuard(process.id());
    drop(stdin);

    process.terminate(Duration::from_millis(200));

    let (tx, rx) = mpsc::channel();
    let reader = thread::spawn(move || {
        let mut buf = [0_u8; 1];
        let _ = tx.send(stdout.read(&mut buf));
    });
    let read_result = rx.recv_timeout(Duration::from_millis(400));
    if read_result.is_err() {
        drop(_cleanup);
        let _ = reader.join();
        panic!("grandchild kept stdout open after clean leader exit and terminate");
    }
    assert_eq!(read_result.unwrap().unwrap(), 0);
    let _ = reader.join();
}

#[test]
fn live_lsp_skips_untrusted_folder_and_spawns_only_in_trusted_folder() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("main.rs");
    std::fs::write(&file, "fn main() {}\n").unwrap();
    let loc = Location::new(file.to_str().unwrap()).unwrap();
    let (exe, args) = sleeper_cmd();

    let mut editor = EditorSettings::default();
    editor.lsp.insert(
        "rs".to_owned(),
        LspServerConfig {
            enabled: true,
            command: exe.to_str().unwrap().to_owned(),
            args,
            language_id: None,
        },
    );
    let live = LiveLsp::default();
    live.apply(&editor);

    let timeouts = LspTimeouts {
        initialize: Duration::from_millis(120),
        request: Duration::from_millis(120),
        shutdown: Duration::from_millis(80),
        exit_grace: Duration::from_millis(40),
    };
    let hook = live.open_hook_with_timeouts(timeouts);

    let untrusted = hook(LspOpen {
        location: loc.clone(),
        language_id: "rust".to_owned(),
        text: "fn main() {}\n".to_owned(),
        on_diagnostics: Arc::new(|_| {}),
    });
    assert!(
        matches!(untrusted, Ok(None)),
        "enabled LSP must not spawn outside trusted_folders, got {:?}",
        untrusted.as_ref().map(|s| s.is_some())
    );

    editor
        .trusted_folders
        .push(dir.path().to_str().unwrap().to_owned());
    live.apply(&editor);
    let trusted = hook(LspOpen {
        location: loc,
        language_id: "rust".to_owned(),
        text: "fn main() {}\n".to_owned(),
        on_diagnostics: Arc::new(|_| {}),
    });
    assert!(
        trusted.is_err(),
        "trusted folder should proceed to spawn and hit handshake timeout"
    );
}
