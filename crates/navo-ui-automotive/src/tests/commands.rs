//! Registration, toggle-command parity, and cross-crate headless GPUI test seam checks.

use gpui_kit::TestAppContext;
use navo_ui::test_support::{
    Log, Setup, fake_with, hooks, press, redraw, text_of, viewer_open, visible, window_with,
};
use navo_ui::viewer_sdk::CONTEXT;
use navo_ui::window_view::{Kinds, Sniff};

use crate::kinds::toggles;
use crate::{bind_keys, register};

fn sniff_ids(kinds: &Kinds, name: &str, head: &[u8]) -> Vec<&'static str> {
    let sniff = Sniff {
        head,
        name,
        len: head.len() as u64,
    };
    kinds.choose(&sniff).into_iter().map(|k| k.id()).collect()
}

#[test]
fn register_disabled_leaves_kinds_untouched() {
    let base = Kinds::builtin();
    let disabled = register(Kinds::builtin(), false);
    assert_eq!(
        sniff_ids(&disabled, "notes.txt", b"hello\n"),
        sniff_ids(&base, "notes.txt", b"hello\n")
    );
}

#[test]
fn register_enabled_succeeds_and_preserves_builtin_kinds() {
    let enabled = register(Kinds::builtin(), true);
    let ids = sniff_ids(&enabled, "notes.txt", b"hello\n");
    assert_eq!(ids, ["text", "hex"]);
}

#[test]
fn automotive_toggle_specs_use_viewer_context_and_known_names() {
    let all_sets = [toggles::LAYOUT, toggles::MEMORY, toggles::INSPECTOR_ONLY];
    for set in all_sets {
        assert!(!set.is_empty());
        for spec in set {
            assert_eq!(spec.context, CONTEXT);
            assert!(
                spec.action
                    .is_some_and(|action| action.starts_with("viewer::Toggle")),
                "unexpected toggle action: {:?}",
                spec.action
            );
            assert!(
                !spec.name.is_empty() && !spec.label.is_empty(),
                "empty toggle metadata: {spec:?}"
            );
        }
    }
}

#[gpui_kit::test]
fn headless_window_opens_viewer_across_crate_boundary(cx: &mut TestAppContext) {
    cx.update(bind_keys);
    let bytes = br#"{"module": "automotive"}"#.to_vec();
    let len = bytes.len() as u64;
    let fs = fake_with("sample.json", len);
    let log = Log::default();
    let files = hooks(Setup::new(bytes), &log);
    let kinds = register(Kinds::builtin(), true);
    let (window, view) = window_with(cx, fs, files, kinds);
    press(cx, window, &view, "down");
    press(cx, window, &view, "f3");
    redraw(cx, window);
    assert!(viewer_open(cx, &view));
    assert!(visible(cx, window, "viewer-title"));
    assert_eq!(text_of(cx, window, "viewer-title"), "sample.json");
    press(cx, window, &view, "escape");
    assert!(!viewer_open(cx, &view));
}
