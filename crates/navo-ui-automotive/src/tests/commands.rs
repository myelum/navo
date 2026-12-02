//! Registration, command/keymap parity, and cross-crate headless GPUI test seam checks.

use gpui_kit::{App, TestAppContext};
use navo_ui::commands::{GLOBAL, Keymap, all, for_action, is_within};
use navo_ui::test_support::{
    Log, Setup, fake_with, hooks, press, redraw, text_of, viewer_open, visible, window_with,
};
use navo_ui::viewer_sdk::CONTEXT;
use navo_ui::window_view::{Kinds, Sniff, ViewerKind};

use crate::kinds::{elf::ElfKind, map::MapKind, toggles};
use crate::{bind_keys, register};

const MODULE_NAMESPACES: [&str; 5] = [
    "can_trace",
    "elf_view",
    "map_view",
    "memory_image",
    "space_view",
];

const TASKING_HEAD: &[u8] =
    b"TASKING VX-toolset for TriCore linker map file\n* Link Result\n* Locate Result\n";

fn sniff_ids(kinds: &Kinds, name: &str, head: &[u8]) -> Vec<&'static str> {
    let sniff = Sniff {
        head,
        name,
        len: head.len() as u64,
    };
    kinds.choose(&sniff).into_iter().map(|k| k.id()).collect()
}

fn map_kinds(name: &str, head: &[u8]) -> Vec<&'static str> {
    let enabled = register(Kinds::builtin(), true);
    sniff_ids(&enabled, name, head)
}

fn is_module_action(action: &str) -> bool {
    action
        .split_once("::")
        .is_some_and(|(space, _)| MODULE_NAMESPACES.contains(&space))
}

#[test]
fn register_disabled_leaves_kinds_untouched() {
    let elf = navo_automotive::elf_sample::demo().expect("demo elf");
    let base = Kinds::builtin();
    let disabled = register(Kinds::builtin(), false);
    assert_eq!(
        sniff_ids(&disabled, "notes.txt", b"hello\n"),
        sniff_ids(&base, "notes.txt", b"hello\n")
    );
    assert!(!sniff_ids(&base, "app.elf", &elf).contains(&"elf"));
    assert!(!sniff_ids(&disabled, "app.elf", &elf).contains(&"elf"));
    assert!(!sniff_ids(&base, "app.map", TASKING_HEAD).contains(&"linker-map"));
    assert!(!sniff_ids(&disabled, "app.map", TASKING_HEAD).contains(&"linker-map"));
}

#[test]
fn register_enabled_registers_elf_and_map_and_preserves_builtin_kinds() {
    let elf = navo_automotive::elf_sample::demo().expect("demo elf");
    let enabled = register(Kinds::builtin(), true);
    assert_eq!(
        sniff_ids(&enabled, "notes.txt", b"hello\n"),
        ["text", "hex"]
    );
    assert_eq!(sniff_ids(&enabled, "app.elf", &elf).first(), Some(&"elf"));
    assert_eq!(
        sniff_ids(&enabled, "app.map", TASKING_HEAD).first(),
        Some(&"linker-map")
    );
}

#[test]
fn a_map_file_with_tasking_tables_opens_the_linker_map_view_first() {
    let ids = map_kinds("app.map", TASKING_HEAD);
    assert_eq!(ids.first(), Some(&"linker-map"));
    assert!(ids.contains(&"text"), "{ids:?}");
    assert_eq!(
        map_kinds("APP.MAP", TASKING_HEAD).first(),
        Some(&"linker-map")
    );
}

#[test]
fn a_map_file_without_tasking_tables_stays_text() {
    let gnu = b"Memory Configuration\n\nName Origin Length Attributes\nFLASH 0x0 0x1000 xr\n";
    assert!(!map_kinds("app.map", gnu).contains(&"linker-map"));
    assert!(!map_kinds("app.map", b"* Link Result\n").contains(&"linker-map"));
    assert!(!map_kinds("app.map", b"").contains(&"linker-map"));
}

#[test]
fn tasking_text_in_a_file_not_named_map_stays_text() {
    assert!(!map_kinds("notes.txt", TASKING_HEAD).contains(&"linker-map"));
    assert!(!map_kinds("app.map.bak", TASKING_HEAD).contains(&"linker-map"));
}

#[test]
fn layout_viewers_own_the_toggles_their_view_menu_shows() {
    let layout = [
        "view.opens_inspector",
        "view.memory_strip",
        "view.usage_bars",
        "view.who_uses",
        "view.row_bars",
    ];
    let listed = |kind: &dyn ViewerKind| -> Vec<&'static str> {
        kind.commands().iter().map(|spec| spec.name).collect()
    };
    assert_eq!(listed(&MapKind), layout);
    assert_eq!(listed(&ElfKind), layout);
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
fn module_actions_build_bind_and_match_registry_contexts(cx: &mut TestAppContext) {
    let (registered, broken, bound): (Vec<&str>, Vec<&str>, Vec<(&str, String)>) =
        cx.update(|cx: &mut App| {
            bind_keys(cx);
            let registered: Vec<&str> = cx
                .all_action_names()
                .iter()
                .copied()
                .filter(|name| is_module_action(name))
                .collect();
            let broken: Vec<&str> = Keymap::builtin()
                .binds()
                .iter()
                .filter_map(|bind| bind.spec.action)
                .filter(|action| is_module_action(action) && cx.build_action(action, None).is_err())
                .collect();
            let keymap = cx.key_bindings();
            let keymap = keymap.borrow();
            let bound = keymap
                .bindings()
                .map(|binding| {
                    let context = binding
                        .predicate()
                        .map_or_else(|| GLOBAL.to_owned(), |predicate| predicate.to_string());
                    (binding.action().name(), context)
                })
                .collect();
            (registered, broken, bound)
        });

    assert_eq!(broken, Vec::<&str>::new());

    let missing_commands: Vec<&str> = registered
        .iter()
        .copied()
        .filter(|action| for_action(action).is_none())
        .collect();
    assert_eq!(missing_commands, Vec::<&str>::new());

    let missing_actions: Vec<&str> = all()
        .filter_map(|spec| spec.action)
        .filter(|action| is_module_action(action) && !registered.contains(action))
        .collect();
    assert_eq!(missing_actions, Vec::<&str>::new());

    let expected_bound: Vec<&str> = Keymap::builtin()
        .binds()
        .iter()
        .filter_map(|bind| bind.spec.action)
        .filter(|action| is_module_action(action))
        .collect();
    assert!(!expected_bound.is_empty());
    for action in expected_bound {
        assert!(
            bound
                .iter()
                .any(|(bound_action, _)| *bound_action == action),
            "module action {action} was not bound by navo_ui_automotive::bind_keys"
        );
    }

    for (action, context) in &bound {
        assert!(
            is_module_action(action),
            "bind_keys bound non-module action {action}"
        );
        let spec = for_action(action).expect("bound module action must have a command spec");
        assert!(
            is_within(context, spec.context),
            "module binding {} in {context} outside command context {}",
            spec.name,
            spec.context
        );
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
