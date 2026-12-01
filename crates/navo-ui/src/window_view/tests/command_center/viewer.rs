//! E9: F3 power-editor commands registered in Command Center (`Ctrl+K`) under the viewer/editor
//! context (D135d: one command surface, no second palette).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::{AppContext as _, TestAppContext};

use super::{Rig, rig};
use crate::window_view::StartOptions;
use crate::window_view::tests::{fake, open_options, options_for, press, settle, two_panes};
use crate::window_view::viewer::{FileHooks, FileText, Head, Kinds, Saved};

fn viewer_rig(cx: &mut TestAppContext, name: &str, text: &str) -> (Rig, Arc<Mutex<Vec<u8>>>) {
    let saved = Arc::new(Mutex::new(text.as_bytes().to_vec()));
    let head_buf = saved.clone();
    let read_buf = saved.clone();
    let write_buf = saved.clone();
    let files = FileHooks {
        head: Arc::new(move |_| {
            let bytes = head_buf.lock().expect("buf");
            Ok(Head {
                len: bytes.len() as u64,
                bytes: bytes.clone(),
            })
        }),
        read: Arc::new(move |_| {
            let bytes = read_buf.lock().expect("buf");
            Ok(FileText::plain(
                String::from_utf8(bytes.clone()).expect("utf8"),
            ))
        }),
        write: Arc::new(move |_, save| {
            let out = if save.crlf {
                save.text.replace("\r\n", "\n").replace('\n', "\r\n")
            } else {
                save.text.replace("\r\n", "\n")
            };
            *write_buf.lock().expect("buf") = out.into_bytes();
            Ok(Saved {
                stamp: None,
                ends: None,
            })
        }),
        ..FileHooks::none()
    };
    let fs = fake();
    fs.add_file(&format!("home/{name}"), text.len() as u64);
    let loc = fs.location(&format!("home/{name}"));
    let state = two_panes(&fs);
    let mut options = options_for(fs, state);
    options = StartOptions {
        files,
        kinds: Kinds::builtin(),
        ..options
    };
    let (window, view) = open_options(cx, options);
    let _ = cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| view.view_location(loc, window, cx));
    });
    settle(cx, &view);
    let rig = Rig { window, view };
    rig.read(cx, |_| {});
    (rig, saved)
}

fn editor_text(cx: &mut TestAppContext, rig: &Rig) -> String {
    rig.view.read_with(cx, |view, cx| {
        view.viewer_editor(cx)
            .expect("editor body")
            .read(cx)
            .value()
            .to_string()
    })
}

fn header_message(cx: &mut TestAppContext, rig: &Rig) -> String {
    rig.label(cx, "viewer-message").unwrap_or_default()
}

fn run_palette_command(cx: &mut TestAppContext, rig: &Rig, query: &str) {
    rig.press(cx, "ctrl-k");
    assert!(rig.is_open(cx), "Ctrl+K must open command center");
    rig.type_query(cx, &format!(">{query}"));
    rig.press(cx, "enter");
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(50));
    settle(cx, &rig.view);
    rig.read(cx, |_| {});
}

fn palette_matches(cx: &mut TestAppContext, rig: &Rig, query: &str) -> Vec<String> {
    rig.press(cx, "ctrl-k");
    assert!(rig.is_open(cx));
    rig.type_query(cx, &format!(">{query}"));
    let rows = rig.rows(cx);
    rig.press(cx, "ctrl-k");
    assert!(!rig.is_open(cx));
    rows
}

#[gpui_kit::test]
fn ctrl_k_in_f3_editor_sort_sorts_the_lines_in_one_undo(cx: &mut TestAppContext) {
    let (rig, _) = viewer_rig(cx, "list.txt", "cherry\napple\nbanana\n");
    rig.press(cx, "ctrl-e");
    run_palette_command(cx, &rig, "sort lines (a");
    assert_eq!(editor_text(cx, &rig), "apple\nbanana\ncherry\n");
    rig.press(cx, "ctrl-z");
    assert_eq!(editor_text(cx, &rig), "cherry\napple\nbanana\n");
}

#[gpui_kit::test]
fn ctrl_k_in_f3_editor_surfaces_all_power_editor_command_families_and_not_in_pane(
    cx: &mut TestAppContext,
) {
    let pane_rig = rig(cx);
    let pane_sort = palette_matches(cx, &pane_rig, "sort lines");
    assert!(
        !pane_sort.iter().any(|row| row.contains("Sort lines")),
        "editor commands must not appear in file-list context: {pane_sort:?}"
    );

    let (rig, _) = viewer_rig(cx, "config.json", "{\"b\":1,\"a\":2}\n");
    rig.press(cx, "1");
    rig.press(cx, "ctrl-e");

    for (query, expected) in [
        ("sort lines", "Sort lines"),
        ("duplicate lines", "Remove duplicate lines"),
        ("join lines", "Join lines"),
        ("trim trailing", "Trim trailing whitespace"),
        ("snake_case", "Convert to snake_case"),
        ("encode base64", "Encode Base64"),
        ("encode url", "Encode URL"),
        ("escape json", "Escape JSON string"),
        ("invisible", "Scan invisible characters"),
        ("regex", "Regular expression"),
        ("replace all", "Replace all"),
        ("keep matching", "Keep matching lines"),
        ("next problem", "Next problem"),
        ("format document", "Format document"),
        ("line endings to lf", "Convert line endings to LF"),
        ("line endings to crlf", "Convert line endings to CRLF"),
        ("move line up", "Move line up"),
        ("toggle line comment", "Toggle line comment"),
    ] {
        let rows = palette_matches(cx, &rig, query);
        assert!(
            rows.iter().any(|row| row.contains(expected)),
            "query '{query}' should find '{expected}', got: {rows:?}"
        );
    }
}

#[gpui_kit::test]
fn ctrl_k_format_document_formats_json_and_codecs_transform_selection(cx: &mut TestAppContext) {
    let (rig, _) = viewer_rig(cx, "data.json", "{\"b\":1,\"a\":2}");
    rig.press(cx, "1");
    rig.press(cx, "ctrl-e");
    run_palette_command(cx, &rig, "format document");
    assert_eq!(editor_text(cx, &rig), "{\n  \"b\": 1,\n  \"a\": 2\n}\n");

    let (rig, _) = viewer_rig(cx, "codec.txt", "prefix hello suffix");
    rig.press(cx, "ctrl-e");
    rig.view.update(cx, |view, cx| {
        view.viewer_editor(cx)
            .expect("editor")
            .update(cx, |state, cx| state.set_selected_range(7..12, cx));
    });
    run_palette_command(cx, &rig, "encode base64");
    assert_eq!(editor_text(cx, &rig), "prefix aGVsbG8= suffix");
    run_palette_command(cx, &rig, "decode base64");
    assert_eq!(editor_text(cx, &rig), "prefix hello suffix");
}

#[gpui_kit::test]
fn ctrl_k_scan_invisible_works_in_read_only_and_mutating_transforms_ask_for_edit_mode(
    cx: &mut TestAppContext,
) {
    let (rig, _) = viewer_rig(cx, "clean.txt", "b\na\u{200B}\n");
    run_palette_command(cx, &rig, "sort lines (a");
    assert_eq!(
        editor_text(cx, &rig),
        "b\na\u{200B}\n",
        "read-only mode must not mutate buffer"
    );
    let note = header_message(cx, &rig);
    assert!(
        note.contains("Ctrl+E"),
        "expected edit-first note, got: {note}"
    );

    run_palette_command(cx, &rig, "scan invisible");
    let note = header_message(cx, &rig);
    assert!(
        note.contains("1") && note.contains("line 2"),
        "expected invisible character report on line 2, got: {note}"
    );
}

#[gpui_kit::test]
fn ctrl_k_convert_eol_to_crlf_arms_conversion_for_ctrl_s(cx: &mut TestAppContext) {
    let (rig, saved) = viewer_rig(cx, "eol.txt", "one\ntwo\n");
    rig.press(cx, "ctrl-e");
    run_palette_command(cx, &rig, "convert line endings to crlf");
    press(cx, rig.window, &rig.view, "ctrl-s");
    settle(cx, &rig.view);
    assert_eq!(&*saved.lock().expect("saved"), b"one\r\ntwo\r\n");
}
