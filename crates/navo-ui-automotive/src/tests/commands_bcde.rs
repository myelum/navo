//! Toggle-command ownership and action/binding/context parity tests for `P3b`–`P3e` kinds.

use gpui_kit::{App, TestAppContext};
use navo_ui::commands::{GLOBAL, Keymap, all, for_action, is_within};
use navo_ui::window_view::{Kinds, ViewerKind};

use crate::kinds::description::{A2lKind, DbcKind};
use crate::kinds::mdf::MdfKind;
use crate::kinds::memory::MemoryKind;
use crate::kinds::trace::TraceKind;
use crate::{bind_keys, register};

const BCDE_NAMESPACES: &[&str] = &["can_trace", "memory_image"];

fn in_bcde(action: &str) -> bool {
    action
        .split_once("::")
        .is_some_and(|(space, _)| BCDE_NAMESPACES.contains(&space))
}

fn listed(kind: &dyn ViewerKind) -> Vec<&'static str> {
    kind.commands().iter().map(|spec| spec.name).collect()
}

#[test]
fn a_memory_image_owns_the_inspector_strip_charts_and_row_bars() {
    assert_eq!(
        listed(&MemoryKind),
        [
            "view.opens_inspector",
            "view.memory_strip",
            "view.charts",
            "view.row_bars",
        ]
    );
}

#[test]
fn table_and_outline_kinds_own_the_inspector_toggle_only() {
    for kind in [&MdfKind as &dyn ViewerKind, &TraceKind, &DbcKind, &A2lKind] {
        assert_eq!(listed(kind), ["view.opens_inspector"]);
    }
}

#[gpui_kit::test]
fn every_bcde_module_action_exists_and_builds(cx: &mut TestAppContext) {
    let registered: Vec<&'static str> = cx.update(|cx: &mut App| {
        cx.all_action_names()
            .iter()
            .copied()
            .filter(|name| in_bcde(name))
            .collect()
    });
    assert!(!registered.is_empty());

    let missing_command: Vec<&str> = registered
        .iter()
        .copied()
        .filter(|action| for_action(action).is_none())
        .collect();
    assert_eq!(missing_command, Vec::<&str>::new());

    let unknown: Vec<&str> = all()
        .filter_map(|spec| spec.action)
        .filter(|action| in_bcde(action) && !registered.contains(action))
        .collect();
    assert_eq!(unknown, Vec::<&str>::new());

    let broken: Vec<&str> = cx.update(|cx: &mut App| {
        Keymap::builtin()
            .binds()
            .iter()
            .filter_map(|bind| bind.spec.action)
            .filter(|action| in_bcde(action) && cx.build_action(action, None).is_err())
            .collect()
    });
    assert_eq!(broken, Vec::<&str>::new());
}

#[gpui_kit::test]
fn bcde_bindings_match_command_contexts_via_register_and_bind_keys(cx: &mut TestAppContext) {
    let collect_bindings =
        |cx: &mut TestAppContext, bind: fn(&mut App)| -> Vec<(&'static str, String)> {
            cx.update(|cx: &mut App| {
                cx.clear_key_bindings();
                bind(cx);
                let keymap = cx.key_bindings();
                let keymap = keymap.borrow();
                let mut items: Vec<_> = keymap
                    .bindings()
                    .map(|binding| {
                        let context = binding
                            .predicate()
                            .map_or_else(|| GLOBAL.to_owned(), |predicate| predicate.to_string());
                        (binding.action().name(), context)
                    })
                    .collect();
                items.sort();
                items
            })
        };

    let from_standalone = collect_bindings(cx, bind_keys);
    let from_kinds = collect_bindings(cx, |cx| register(Kinds::builtin(), true).bind_keys(cx));
    assert!(!from_standalone.is_empty());
    assert_eq!(from_kinds, from_standalone);

    let expected_actions: Vec<&str> = Keymap::builtin()
        .binds()
        .iter()
        .filter_map(|bind| bind.spec.action)
        .filter(|action| in_bcde(action))
        .collect();
    for action in expected_actions {
        assert!(
            from_standalone.iter().any(|(bound, _)| *bound == action),
            "missing binding for {action}"
        );
    }

    for (action, context) in &from_standalone {
        let spec = for_action(action).unwrap_or_else(|| panic!("no command for {action}"));
        assert!(
            is_within(context, spec.context),
            "{} bound in {context}, expected within {}",
            spec.name,
            spec.context
        );
    }
}
