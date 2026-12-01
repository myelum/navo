//! E7d: diff gutter against the saved file on disk in the F3 editor — Sidewise diff engine,
//! added/modified/deleted indicators in the widget's gutter strip, revert-to-saved clearing,
//! baseline refresh on save, theme-token colours, and per-frame caching.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::{AnyWindowHandle, Entity, TestAppContext};

use super::{Setup, editor_text, hooks, redraw, text_window, window_with};
use crate::tokens::{self, Mode, Theme};
use crate::window_view::NavoWindow;
use crate::window_view::tests::{fake, press, settle, type_in};
use crate::window_view::viewer::editor::diff::{
    DIFF_AFTER, DiffMark, DiffMarkKind, compute_diff_marks, gutter_color,
};
use crate::window_view::viewer::editor::{EditorBody, EditorView};
use crate::window_view::viewer::{FileHooks, FileStamp, FileText, Head, Kinds, SaveError, Saved};

fn editor_view_of(cx: &mut TestAppContext, view: &Entity<NavoWindow>) -> Entity<EditorView> {
    view.read_with(cx, |view, _| {
        let body = view.viewer.as_ref()?.body.as_ref()?;
        let editor = body.as_any().downcast_ref::<EditorBody>()?;
        Some(editor.0.clone())
    })
    .expect("the text editor is open")
}

fn after_diff_debounce(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    view: &Entity<NavoWindow>,
) {
    cx.executor()
        .advance_clock(DIFF_AFTER + Duration::from_millis(50));
    settle(cx, view);
    redraw(cx, window);
}

fn open_editable(
    cx: &mut TestAppContext,
    initial: &str,
) -> (AnyWindowHandle, Entity<NavoWindow>, Entity<EditorView>) {
    let (window, view, _) = text_window(cx, Setup::new(initial.as_bytes().to_vec()));
    press(cx, window, &view, "ctrl-e");
    let editor = editor_view_of(cx, &view);
    (window, view, editor)
}

#[test]
fn compute_diff_marks_is_empty_for_identical_buffers() {
    assert!(compute_diff_marks("", "").is_empty());
    assert!(compute_diff_marks("alpha\nbeta\n", "alpha\nbeta\n").is_empty());
    assert!(compute_diff_marks("café\n🚀\n", "café\n🚀\n").is_empty());
}

#[test]
fn compute_diff_marks_classifies_added_modified_and_deleted_hunks() {
    let saved = "one\ntwo\nthree\nkeep\nfour\nfive\n";
    // Line 0 ("one") unchanged
    // Line 1 ("two") -> "TWO" (modified)
    // Line 2 ("three") unchanged
    // Inserted "inserted\n" before "keep" (added)
    // Line "keep" unchanged
    // Line "four" deleted before "five" (deleted)
    let current = "one\nTWO\nthree\ninserted\nkeep\nfive\n";
    let marks = compute_diff_marks(saved, current);
    assert_eq!(
        marks,
        vec![
            DiffMark {
                kind: DiffMarkKind::Modified,
                range: 4..8,
                line: 1,
            },
            DiffMark {
                kind: DiffMarkKind::Added,
                range: 14..23,
                line: 3,
            },
            DiffMark {
                kind: DiffMarkKind::Deleted,
                range: 28..28,
                line: 5,
            },
        ]
    );
    assert_eq!(&current[4..8], "TWO\n");
    assert_eq!(&current[14..23], "inserted\n");
}

#[test]
fn compute_diff_marks_treats_unrelated_replacement_as_modified_not_delete_plus_add() {
    let saved = "alpha\nfoo\nomega\n";
    let current = "alpha\ncompletely unrelated replacement line\nomega\n";
    let marks = compute_diff_marks(saved, current);
    assert_eq!(marks.len(), 1);
    assert_eq!(marks[0].kind, DiffMarkKind::Modified);
    assert_eq!(marks[0].line, 1);
    assert_eq!(
        &current[marks[0].range.clone()],
        "completely unrelated replacement line\n"
    );
}

#[test]
fn compute_diff_marks_places_deleted_boundaries_at_top_middle_bottom_and_empty() {
    let top = compute_diff_marks("first\nsecond\n", "second\n");
    assert_eq!(
        top,
        vec![DiffMark {
            kind: DiffMarkKind::Deleted,
            range: 0..0,
            line: 0,
        }]
    );

    let middle = compute_diff_marks("a\nb\nc\n", "a\nc\n");
    assert_eq!(
        middle,
        vec![DiffMark {
            kind: DiffMarkKind::Deleted,
            range: 2..2,
            line: 1,
        }]
    );

    let bottom = compute_diff_marks("a\nb\n", "a\n");
    assert_eq!(
        bottom,
        vec![DiffMark {
            kind: DiffMarkKind::Deleted,
            range: 2..2,
            line: 1,
        }]
    );

    let emptied = compute_diff_marks("a\nb\n", "");
    assert_eq!(
        emptied,
        vec![DiffMark {
            kind: DiffMarkKind::Deleted,
            range: 0..0,
            line: 0,
        }]
    );
}

#[test]
fn compute_diff_marks_handles_empty_to_added_and_multibyte_utf8() {
    let from_empty = compute_diff_marks("", "hello\n");
    assert_eq!(
        from_empty,
        vec![DiffMark {
            kind: DiffMarkKind::Added,
            range: 0..6,
            line: 0,
        }]
    );

    let saved = "αβγ\n🦀 rust\nend\n";
    let current = "αβγ\n🦀 navo\nnew 🎉\nend\n";
    let marks = compute_diff_marks(saved, current);
    assert_eq!(marks.len(), 1);
    assert_eq!(marks[0].kind, DiffMarkKind::Modified);
    assert!(current.is_char_boundary(marks[0].range.start));
    assert!(current.is_char_boundary(marks[0].range.end));
    assert_eq!(&current[marks[0].range.clone()], "🦀 navo\nnew 🎉\n");
}

#[test]
fn gutter_colors_read_diff_theme_tokens_in_light_and_dark_modes() {
    for mode in [Mode::Light, Mode::Dark] {
        let theme = Theme::new(mode);
        assert_eq!(
            gutter_color(DiffMarkKind::Added, &theme),
            theme.diff.add.mark
        );
        assert_eq!(
            gutter_color(DiffMarkKind::Modified, &theme),
            theme.diff.change.mark
        );
        assert_eq!(
            gutter_color(DiffMarkKind::Deleted, &theme),
            theme.diff.delete.mark
        );
    }
}

#[gpui_kit::test]
fn editing_adding_and_deleting_lines_updates_widget_gutter_decorations(cx: &mut TestAppContext) {
    let (window, view, editor) = open_editable(cx, "one\ntwo\nthree\n");
    // Unedited buffer starts clean.
    editor.read_with(cx, |view, cx| {
        assert!(view.diff_marks().is_empty());
        assert!(view.diff_gutter_ranges(cx).is_empty());
    });

    // Modify line 0 ("one" -> "Xone").
    type_in(cx, window, &view, "X");
    after_diff_debounce(cx, window, &view);
    assert_eq!(editor_text(cx, &view), "Xone\ntwo\nthree\n");
    editor.read_with(cx, |view, cx| {
        assert_eq!(
            view.diff_marks(),
            &[DiffMark {
                kind: DiffMarkKind::Modified,
                range: 0..5,
                line: 0,
            }]
        );
        assert_eq!(view.diff_gutter_ranges(cx), vec![0..5]);
    });

    // Add a new line at the end ("four\n").
    press(cx, window, &view, "ctrl-end");
    type_in(cx, window, &view, "four");
    press(cx, window, &view, "enter");
    after_diff_debounce(cx, window, &view);
    assert_eq!(editor_text(cx, &view), "Xone\ntwo\nthree\nfour\n");
    editor.read_with(cx, |view, cx| {
        assert_eq!(
            view.diff_marks(),
            &[
                DiffMark {
                    kind: DiffMarkKind::Modified,
                    range: 0..5,
                    line: 0,
                },
                DiffMark {
                    kind: DiffMarkKind::Added,
                    range: 15..20,
                    line: 3,
                },
            ]
        );
        assert_eq!(view.diff_gutter_ranges(cx), vec![0..5, 15..20]);
    });

    // Delete line 1 ("two\n") while keeping line 0 untouched by reverting line 0 first.
    let (window, view, editor) = open_editable(cx, "alpha\nbeta\ngamma\n");
    press(cx, window, &view, "down");
    for _ in 0..5 {
        press(cx, window, &view, "delete");
    }
    after_diff_debounce(cx, window, &view);
    assert_eq!(editor_text(cx, &view), "alpha\ngamma\n");
    editor.read_with(cx, |view, cx| {
        assert_eq!(
            view.diff_marks(),
            &[DiffMark {
                kind: DiffMarkKind::Deleted,
                range: 6..6,
                line: 1,
            }]
        );
        assert_eq!(view.diff_gutter_ranges(cx), vec![6..6]);
    });
}

#[gpui_kit::test]
fn reverting_to_saved_text_clears_all_gutter_marks(cx: &mut TestAppContext) {
    let (window, view, editor) = open_editable(cx, "hello\nworld\n");
    type_in(cx, window, &view, "!");
    after_diff_debounce(cx, window, &view);
    editor.read_with(cx, |view, cx| {
        assert_eq!(view.diff_marks().len(), 1);
        assert_eq!(view.diff_gutter_ranges(cx).len(), 1);
    });

    // Reverting via Backspace restores exact saved content and clears marks.
    press(cx, window, &view, "backspace");
    after_diff_debounce(cx, window, &view);
    assert_eq!(editor_text(cx, &view), "hello\nworld\n");
    editor.read_with(cx, |view, cx| {
        assert!(view.diff_marks().is_empty());
        assert!(view.diff_gutter_ranges(cx).is_empty());
    });

    // Reverting via Undo (Ctrl+Z) also clears marks.
    type_in(cx, window, &view, "Z");
    after_diff_debounce(cx, window, &view);
    editor.read_with(cx, |view, _| assert_eq!(view.diff_marks().len(), 1));

    press(cx, window, &view, "ctrl-z");
    after_diff_debounce(cx, window, &view);
    assert_eq!(editor_text(cx, &view), "hello\nworld\n");
    editor.read_with(cx, |view, cx| {
        assert!(view.diff_marks().is_empty());
        assert!(view.diff_gutter_ranges(cx).is_empty());
    });
}

#[gpui_kit::test]
fn save_updates_baseline_clears_marks_and_diffs_future_edits_against_saved(
    cx: &mut TestAppContext,
) {
    let (window, view, editor) = open_editable(cx, "first\nsecond\nthird\n");
    type_in(cx, window, &view, "1-");
    after_diff_debounce(cx, window, &view);
    editor.read_with(cx, |view, _| {
        assert_eq!(view.diff_marks().len(), 1);
        assert_eq!(view.diff_marks()[0].line, 0);
    });

    // Save updates the baseline and clears the gutter immediately.
    press(cx, window, &view, "ctrl-s");
    settle(cx, &view);
    redraw(cx, window);
    editor.read_with(cx, |view, cx| {
        assert!(view.diff_marks().is_empty());
        assert!(view.diff_gutter_ranges(cx).is_empty());
    });

    // A subsequent edit on line 2 marks ONLY line 2, not the previously saved line 0.
    press(cx, window, &view, "down");
    press(cx, window, &view, "down");
    type_in(cx, window, &view, "3-");
    after_diff_debounce(cx, window, &view);
    editor.read_with(cx, |view, cx| {
        assert_eq!(view.diff_marks().len(), 1);
        assert_eq!(view.diff_marks()[0].kind, DiffMarkKind::Modified);
        assert_eq!(view.diff_marks()[0].line, 2);
        assert_eq!(
            view.diff_gutter_ranges(cx),
            vec![view.diff_marks()[0].range.clone()]
        );
    });
}

#[gpui_kit::test]
fn failed_save_keeps_original_baseline_and_preserves_diff_marks(cx: &mut TestAppContext) {
    let fail = Arc::new(Mutex::new(true));
    let fail_write = fail.clone();
    let initial = "alpha\nbeta\n".to_owned();
    let read_text = initial.clone();
    let head_bytes = initial.as_bytes().to_vec();
    let stamp = FileStamp {
        len: initial.len() as u64,
        modified_ms: 100,
    };
    let custom_hooks = FileHooks {
        head: Arc::new(move |_| {
            Ok(Head {
                bytes: head_bytes.clone(),
                len: head_bytes.len() as u64,
            })
        }),
        read: Arc::new(move |_| {
            Ok(FileText {
                stamp: Some(stamp),
                ..FileText::plain(read_text.clone())
            })
        }),
        write: Arc::new(move |_, _| {
            if *fail_write.lock().expect("flag") {
                Err(SaveError::Changed)
            } else {
                Ok(Saved {
                    stamp: Some(FileStamp {
                        len: 12,
                        modified_ms: 200,
                    }),
                    ends: None,
                })
            }
        }),
        ..hooks(Setup::new(initial.into_bytes()), &super::Log::default())
    };
    let (window, view) = window_with(cx, fake(), custom_hooks, Kinds::builtin());
    press(cx, window, &view, "down");
    press(cx, window, &view, "f3");
    redraw(cx, window);
    press(cx, window, &view, "ctrl-e");
    let editor = editor_view_of(cx, &view);

    type_in(cx, window, &view, "!");
    after_diff_debounce(cx, window, &view);
    editor.read_with(cx, |view, _| assert_eq!(view.diff_marks().len(), 1));

    // Failed save (Changed on disk) must NOT clear the diff gutter or overwrite baseline.
    press(cx, window, &view, "ctrl-s");
    settle(cx, &view);
    redraw(cx, window);
    editor.read_with(cx, |view, cx| {
        assert_eq!(view.diff_marks().len(), 1);
        assert_eq!(view.diff_gutter_ranges(cx).len(), 1);
    });
}

#[gpui_kit::test]
fn repeated_renders_and_theme_switches_never_recompute_diff_per_frame(cx: &mut TestAppContext) {
    let (window, view, editor) = open_editable(cx, "line1\nline2\n");
    // Rapid edits within the debounce window coalesce into one diff run.
    type_in(cx, window, &view, "a");
    cx.executor().advance_clock(Duration::from_millis(40));
    type_in(cx, window, &view, "b");
    cx.executor().advance_clock(Duration::from_millis(40));
    type_in(cx, window, &view, "c");
    after_diff_debounce(cx, window, &view);

    let (computes_after_edit, syncs_after_edit) =
        editor.read_with(cx, |view, _| (view.diff_computes(), view.diff_syncs()));
    assert_eq!(
        computes_after_edit, 1,
        "rapid keystrokes within debounce must coalesce into one diff run"
    );

    // Ten redundant render frames must perform zero diff recomputations and zero gutter re-syncs.
    for _ in 0..10 {
        redraw(cx, window);
    }
    editor.read_with(cx, |view, _| {
        assert_eq!(view.diff_computes(), computes_after_edit);
        assert_eq!(view.diff_syncs(), syncs_after_edit);
    });

    // Switching theme mode re-syncs gutter colours without recomputing the diff.
    cx.update(|cx| tokens::apply(Mode::Dark, cx));
    redraw(cx, window);
    editor.read_with(cx, |view, _| {
        assert_eq!(view.diff_computes(), computes_after_edit);
        assert_eq!(view.diff_syncs(), syncs_after_edit + 1);
    });
}
