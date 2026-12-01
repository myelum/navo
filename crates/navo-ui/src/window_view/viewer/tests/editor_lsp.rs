//! E15a headless UI tests: opt-in LSP hook wiring in `EditorView` (diagnostics, `didChange`,
//! hover, go-to-definition, and verifying the session drops immediately when the viewer closes).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::base::input::DiagnosticSeverity;
use gpui_kit::{AnyWindowHandle, AppContext as _, Entity, TestAppContext};

use super::structured::fake_with;
use super::{FileHooks, Log, Setup, editor_of, hooks, redraw, window_with};
use crate::window_view::NavoWindow;
use crate::window_view::tests::{press, settle};
use crate::window_view::viewer::lsp::{
    LspDiagnostic, LspHover, LspLocation, LspOpen, LspPosition, LspRange, LspSession, LspSeverity,
};

struct FakeLspSession {
    changes: Arc<Mutex<Vec<(i32, String)>>>,
    dropped: Arc<AtomicBool>,
    doc_uri: String,
}

impl Drop for FakeLspSession {
    fn drop(&mut self) {
        self.dropped.store(true, Ordering::SeqCst);
    }
}

impl LspSession for FakeLspSession {
    fn did_change(&self, version: i32, text: String) {
        self.changes.lock().unwrap().push((version, text));
    }

    fn hover(&self, position: LspPosition) -> Result<Option<LspHover>, String> {
        let range = LspRange {
            start: LspPosition {
                line: position.line,
                character: 0,
            },
            end: LspPosition {
                line: position.line,
                character: 2,
            },
        };
        Ok(Some(LspHover {
            markdown: format!("symbol at {}:{}", position.line, position.character),
            range: Some(range),
        }))
    }

    fn definition(&self, _position: LspPosition) -> Result<Vec<LspLocation>, String> {
        let range = LspRange {
            start: LspPosition {
                line: 0,
                character: 0,
            },
            end: LspPosition {
                line: 0,
                character: 2,
            },
        };
        Ok(vec![LspLocation {
            uri: self.doc_uri.clone(),
            range,
            selection_range: range,
            origin_range: None,
        }])
    }
}

struct LspHarness {
    window: AnyWindowHandle,
    view: Entity<NavoWindow>,
    changes: Arc<Mutex<Vec<(i32, String)>>>,
    dropped: Arc<AtomicBool>,
}

fn open_with_fake_lsp(cx: &mut TestAppContext) -> LspHarness {
    let source = b"fn main() {}\n".to_vec();
    let fs = fake_with("main.rs", source.len() as u64);
    let log = Log::default();
    let changes = Arc::new(Mutex::new(Vec::new()));
    let dropped = Arc::new(AtomicBool::new(false));
    let changes_hook = Arc::clone(&changes);
    let dropped_hook = Arc::clone(&dropped);

    let files = FileHooks {
        lsp: Arc::new(move |open: LspOpen| {
            (open.on_diagnostics)(vec![LspDiagnostic {
                range: LspRange {
                    start: LspPosition {
                        line: 0,
                        character: 3,
                    },
                    end: LspPosition {
                        line: 0,
                        character: 7,
                    },
                },
                severity: LspSeverity::Error,
                message: "unused main".to_owned(),
            }]);
            Ok(Some(Arc::new(FakeLspSession {
                changes: Arc::clone(&changes_hook),
                dropped: Arc::clone(&dropped_hook),
                doc_uri: "file:///home/main.rs".to_owned(),
            }) as Arc<dyn LspSession>))
        }),
        ..hooks(Setup::new(source), &log)
    };

    let (window, view) = window_with(cx, fs, files, super::super::Kinds::builtin());
    press(cx, window, &view, "down");
    press(cx, window, &view, "f3");
    settle(cx, &view);
    redraw(cx, window);
    LspHarness {
        window,
        view,
        changes,
        dropped,
    }
}

#[gpui_kit::test]
fn opt_in_lsp_delivers_diagnostics_hover_and_definitions(cx: &mut TestAppContext) {
    let rig = open_with_fake_lsp(cx);
    let editor = editor_of(cx, &rig.view).expect("editor open");
    let diags = editor.read_with(cx, |state, _| {
        state
            .diagnostics()
            .map(|set| {
                set.iter()
                    .map(|entry| (entry.severity, entry.diagnostic.message.to_string()))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    });
    assert_eq!(
        diags,
        vec![(DiagnosticSeverity::Error, "unused main".to_owned())]
    );

    let (hover_provider, def_provider, rope) = editor.read_with(cx, |state, _| {
        (
            state.lsp().hover_provider.clone(),
            state.lsp().definition_provider.clone(),
            state.text().clone(),
        )
    });
    let hover_task = cx
        .update_window(rig.window, |_, window, cx| {
            hover_provider
                .expect("hover provider")
                .hover(&rope, 3, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    let hover = futures::executor::block_on(hover_task)
        .unwrap()
        .expect("hover result");
    assert!(format!("{:?}", hover.contents).contains("symbol at 0:3"));

    let def_task = cx
        .update_window(rig.window, |_, window, cx| {
            def_provider
                .expect("definition provider")
                .definitions(&rope, 3, window, cx)
        })
        .unwrap();
    cx.run_until_parked();
    let defs = futures::executor::block_on(def_task).unwrap();
    assert_eq!(defs.len(), 1);
    assert_eq!(defs[0].target_uri.as_str(), "file:///home/main.rs");
}

#[gpui_kit::test]
fn opt_in_lsp_sends_did_change_and_drops_session_on_viewer_close(cx: &mut TestAppContext) {
    let rig = open_with_fake_lsp(cx);
    press(cx, rig.window, &rig.view, "ctrl-e");
    press(cx, rig.window, &rig.view, "x");
    cx.executor().advance_clock(Duration::from_millis(200));
    settle(cx, &rig.view);

    let recorded = rig.changes.lock().unwrap().clone();
    assert_eq!(recorded.len(), 1, "{recorded:?}");
    assert_eq!(recorded[0].0, 2);
    assert!(recorded[0].1.contains('x'));

    assert!(!rig.dropped.load(Ordering::SeqCst));
    press(cx, rig.window, &rig.view, "escape");
    press(cx, rig.window, &rig.view, "escape");
    settle(cx, &rig.view);
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while !rig.dropped.load(Ordering::SeqCst) && std::time::Instant::now() < deadline {
        std::thread::yield_now();
    }
    assert!(
        rig.dropped.load(Ordering::SeqCst),
        "LSP session outlived its viewer"
    );
}

#[gpui_kit::test]
fn closing_viewer_drops_slow_lsp_session_off_the_ui_thread(cx: &mut TestAppContext) {
    struct SlowDropSession {
        gate: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
        drop_thread: Arc<Mutex<Option<std::thread::ThreadId>>>,
        dropped: Arc<AtomicBool>,
    }

    impl Drop for SlowDropSession {
        fn drop(&mut self) {
            *self.drop_thread.lock().unwrap() = Some(std::thread::current().id());
            if let Some(rx) = self.gate.lock().unwrap().take() {
                let _ = rx.recv_timeout(Duration::from_secs(2));
            }
            self.dropped.store(true, Ordering::SeqCst);
        }
    }

    impl LspSession for SlowDropSession {
        fn did_change(&self, _: i32, _: String) {}
        fn hover(&self, _: LspPosition) -> Result<Option<LspHover>, String> {
            Ok(None)
        }
        fn definition(&self, _: LspPosition) -> Result<Vec<LspLocation>, String> {
            Ok(Vec::new())
        }
    }

    let (tx, rx) = std::sync::mpsc::channel();
    let rx_slot = Arc::new(Mutex::new(Some(rx)));
    let drop_thread = Arc::new(Mutex::new(None));
    let drop_thread_hook = Arc::clone(&drop_thread);
    let dropped = Arc::new(AtomicBool::new(false));
    let dropped_hook = Arc::clone(&dropped);

    let source = b"fn main() {}\n".to_vec();
    let fs = fake_with("main.rs", source.len() as u64);
    let log = Log::default();
    let files = FileHooks {
        lsp: Arc::new(move |_| {
            let rx = rx_slot.lock().unwrap().take();
            Ok(Some(Arc::new(SlowDropSession {
                gate: Mutex::new(rx),
                drop_thread: Arc::clone(&drop_thread_hook),
                dropped: Arc::clone(&dropped_hook),
            }) as Arc<dyn LspSession>))
        }),
        ..hooks(Setup::new(source), &log)
    };
    let (window, view) = window_with(cx, fs, files, super::super::Kinds::builtin());
    press(cx, window, &view, "down");
    press(cx, window, &view, "f3");
    settle(cx, &view);
    redraw(cx, window);

    let ui_thread = std::thread::current().id();
    let started = std::time::Instant::now();
    press(cx, window, &view, "escape");
    let elapsed = started.elapsed();
    assert!(
        !dropped.load(Ordering::SeqCst),
        "UI thread must return before gated LSP drop completes"
    );
    let _ = tx.send(());
    assert!(
        elapsed < Duration::from_millis(500),
        "closing viewer blocked UI thread for {elapsed:?} waiting on LSP drop"
    );
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while !dropped.load(Ordering::SeqCst) && std::time::Instant::now() < deadline {
        std::thread::yield_now();
    }
    assert!(
        dropped.load(Ordering::SeqCst),
        "slow LSP session was never dropped off-thread"
    );
    assert_ne!(
        *drop_thread.lock().unwrap(),
        Some(ui_thread),
        "LSP session must drop on a background thread, not the UI thread"
    );
}
