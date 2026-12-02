use std::collections::HashSet;

use gpui_kit::{App, TestAppContext};
use navo_l10n::{FILES, catalog, tr};

use super::{
    GLOBAL, Keymap, all, by_name, entries, for_action, for_menu, is_within, key_bindings, registry,
};
use crate::app_menu::MenuCommand;
use crate::host_os::HOST_OS;

const NAMESPACES: [&str; 27] = [
    "activity_strip",
    "app_menu",
    "clip_palette",
    "command_center",
    "compare",
    "confirm_dialog",
    "context_menu",
    "dialog_focus",
    "drive_menu",
    "find_results",
    "navo_tabs",
    "navo_window",
    "file_list",
    "multi_rename",
    "path_input",
    "popup_menu",
    "preview",
    "prompt_dialog",
    "settings_sheet",
    "shortcuts",
    "side_sheet",
    "terminal",
    "viewer",
    "viewer_markdown",
    "viewer_pdf",
    "viewer_table",
    "viewer_tree",
];

/// Action namespaces owned by optional module crates (e.g. `navo-ui-automotive`).
const MODULE_NAMESPACES: [&str; 5] = [
    "can_trace",
    "elf_view",
    "map_view",
    "memory_image",
    "space_view",
];

fn is_module_action(action: &str) -> bool {
    action
        .split_once("::")
        .is_some_and(|(space, _)| MODULE_NAMESPACES.contains(&space))
}
/// Kit widget actions that Navo's keymap binds (editor cursors); their names must still exist.
const WIDGET_ACTIONS: [&str; 2] = ["input::AddCursorAbove", "input::AddCursorBelow"];

struct Bound {
    action: &'static str,
    context: String,
}

fn bound(cx: &mut TestAppContext) -> Vec<Bound> {
    cx.update(|cx: &mut App| {
        crate::window_view::bind_app_keys(cx);
        let keymap = cx.key_bindings();
        let keymap = keymap.borrow();
        keymap
            .bindings()
            .map(|binding| Bound {
                action: binding.action().name(),
                context: binding
                    .predicate()
                    .map_or_else(|| GLOBAL.to_owned(), |predicate| predicate.to_string()),
            })
            .collect()
    })
}

fn triples(cx: &mut TestAppContext, bind: impl FnOnce(&mut App)) -> Vec<String> {
    let mut lines: Vec<String> = cx.update(|cx: &mut App| {
        bind(cx);
        let keymap = cx.key_bindings();
        let keymap = keymap.borrow();
        keymap
            .bindings()
            .filter(|binding| !is_alias(binding))
            .map(|binding| {
                let name = for_action(binding.action().name()).map_or("?", |spec| spec.name);
                let keys: Vec<String> = binding
                    .keystrokes()
                    .iter()
                    .map(|key| key.inner().unparse(HOST_OS))
                    .collect();
                let context = binding
                    .predicate()
                    .map_or_else(|| GLOBAL.to_owned(), |predicate| predicate.to_string());
                format!("{name} | {} | {context}", keys.join(" "))
            })
            .collect()
    });
    lines.sort();
    lines.dedup();
    lines
}

fn is_alias(binding: &gpui_kit::KeyBinding) -> bool {
    let keys: Vec<String> = binding
        .keystrokes()
        .iter()
        .map(|key| key.inner().unparse(HOST_OS))
        .collect();
    super::bind::is_shifted_digit_alias(&keys.join(" "))
}

fn ours(cx: &mut TestAppContext) -> Vec<&'static str> {
    cx.update(|cx: &mut App| {
        cx.all_action_names()
            .iter()
            .copied()
            .filter(|name| {
                name.split_once("::")
                    .is_some_and(|(space, _)| NAMESPACES.contains(&space))
            })
            .collect()
    })
}

fn is_word(part: &str) -> bool {
    part.split('_')
        .all(|word| !word.is_empty() && word.chars().all(|c| c.is_ascii_lowercase()))
}

fn is_area_verb(name: &str) -> bool {
    name.split_once('.')
        .is_some_and(|(area, verb)| is_word(area) && is_word(verb))
}

#[gpui_kit::test]
fn every_bound_action_has_exactly_one_command(cx: &mut TestAppContext) {
    let missing: Vec<&str> = bound(cx)
        .iter()
        .map(|binding| binding.action)
        .filter(|&action| all().filter(|spec| spec.action == Some(action)).count() != 1)
        .collect();
    assert_eq!(missing, Vec::<&str>::new());
}

#[gpui_kit::test]
fn every_navo_action_has_a_command(cx: &mut TestAppContext) {
    let missing: Vec<&str> = ours(cx)
        .into_iter()
        .filter(|action| for_action(action).is_none())
        .filter(|action| cfg!(feature = "tester") || !TESTER_ACTIONS.contains(action))
        .collect();
    assert_eq!(missing, Vec::<&str>::new());
}

#[gpui_kit::test]
fn every_command_action_exists(cx: &mut TestAppContext) {
    let mut known = ours(cx);
    let names = cx.update(|cx: &mut App| cx.all_action_names().to_vec());
    known.extend(WIDGET_ACTIONS.iter().filter(|name| names.contains(name)));
    let unknown: Vec<&str> = all()
        .filter_map(|spec| spec.action)
        .filter(|action| !is_module_action(action) && !known.contains(action))
        .collect();
    assert_eq!(unknown, Vec::<&str>::new());
}

#[gpui_kit::test]
fn bindings_sit_in_their_command_context(cx: &mut TestAppContext) {
    let wrong: Vec<String> = bound(cx)
        .iter()
        .filter_map(|binding| {
            let spec = for_action(binding.action)?;
            let fits = if spec.context == GLOBAL {
                binding.context == GLOBAL
                    || (spec.name == "clipboard.open" && binding.context == "!Viewer && !Terminal")
                    || (matches!(
                        spec.name,
                        "app_menu.toggle" | "help.key_map" | "help.user_guide"
                    ) && binding.context == "!Terminal")
            } else {
                is_within(&binding.context, spec.context)
                    || super::keymap::also_in(spec.name, &binding.context)
            };
            (!fits).then(|| format!("{} in {}", spec.name, binding.context))
        })
        .collect();
    assert_eq!(wrong, Vec::<String>::new());
}

#[test]
fn names_are_unique() {
    let mut seen = HashSet::new();
    let doubled: Vec<&str> = all()
        .map(|spec| spec.name)
        .filter(|name| !seen.insert(*name))
        .collect();
    assert_eq!(doubled, Vec::<&str>::new());
}

#[test]
fn names_are_area_dot_verb_in_snake_case() {
    let bad: Vec<&str> = all()
        .map(|spec| spec.name)
        .filter(|name| !is_area_verb(name))
        .collect();
    assert_eq!(bad, Vec::<&str>::new());
}

#[test]
fn the_name_check_rejects_other_shapes() {
    let shapes = [
        "tree.expand_all",
        "tree",
        "Tree.open",
        "pane.open-tab",
        "tab.go_to_1",
    ];
    let accepted: Vec<bool> = shapes.iter().map(|name| is_area_verb(name)).collect();
    assert_eq!(accepted, [true, false, false, false, false]);
}

#[test]
fn every_command_has_a_label_and_a_context() {
    let empty: Vec<&str> = all()
        .filter(|spec| tr(spec.label).trim().is_empty() || spec.context.trim().is_empty())
        .map(|spec| spec.name)
        .collect();
    assert_eq!(empty, Vec::<&str>::new());
}

#[test]
fn nested_contexts_fall_inside_their_parent() {
    assert!(is_within("Tree", "Viewer"));
    assert!(is_within("ContextMenu > Input", "ContextMenu"));
    assert!(is_within("ViewerFind > Input", "Viewer"));
    assert!(is_within("DialogButton", "Dialog"));
    assert!(!is_within("PreviewBrowse", "NavoPane"));
    assert!(!is_within("Viewer", "Tree"));
}

#[test]
fn every_menu_row_names_a_registered_command() {
    let rows = [
        MenuCommand::CommandPalette,
        MenuCommand::NewWindow,
        MenuCommand::Workspaces,
        MenuCommand::Help,
        MenuCommand::Quit,
        MenuCommand::AllSettings,
    ];
    let names: Vec<Option<&str>> = rows
        .into_iter()
        .map(|row| by_name(for_menu(row)).map(|spec| spec.name))
        .collect();
    assert_eq!(
        names,
        [
            Some("app.command_palette"),
            Some("window.new"),
            Some("workspace.list"),
            Some("help.key_map"),
            Some("app.quit"),
            Some("settings.toggle"),
        ]
    );
}

#[test]
fn all_settings_shares_the_toggle_settings_command() {
    let toggle = for_action("settings_sheet::ToggleSettings").map(|spec| spec.name);
    assert_eq!(toggle, Some(for_menu(MenuCommand::AllSettings)));
}

#[test]
fn no_command_toggles_the_preview() {
    let names: Vec<&str> = all().map(|spec| spec.name).collect();
    assert!(!names.contains(&"pane.toggle_preview"));
    assert!(!names.contains(&"preview.toggle"));
}

#[test]
fn the_command_list_matches_the_snapshot() {
    let lines: Vec<String> = all()
        .filter(|spec| !TESTER_ONLY.contains(&spec.name))
        .map(|spec| {
            let label = tr(spec.label).replace("Trash", "Recycle Bin");
            format!("{} | {} | {}", spec.name, label, spec.context)
        })
        .collect();
    insta::with_settings!({ prepend_module_to_snapshot => false }, {
        insta::assert_snapshot!("command_registry", lines.join("\n"));
    });
}

#[gpui_kit::test]
fn the_bound_keys_match_the_snapshot(cx: &mut TestAppContext) {
    let lines = triples(cx, crate::window_view::bind_app_keys);
    insta::with_settings!({ prepend_module_to_snapshot => false }, {
        insta::assert_snapshot!("bound_keys", lines.join("\n"));
    });
}

fn in_bound_order(cx: &mut TestAppContext) -> Vec<String> {
    let bound: Vec<(String, String)> = cx.update(|cx: &mut App| {
        crate::window_view::bind_app_keys(cx);
        let keymap = cx.key_bindings();
        let keymap = keymap.borrow();
        keymap
            .bindings()
            .filter(|binding| !is_alias(binding))
            .map(|binding| {
                let action = binding.action().name();
                let space = action.split_once("::").map_or(action, |(space, _)| space);
                let name = for_action(action).map_or("?", |spec| spec.name);
                let keys: Vec<String> = binding
                    .keystrokes()
                    .iter()
                    .map(|key| key.inner().unparse(HOST_OS))
                    .collect();
                let context = binding
                    .predicate()
                    .map_or_else(|| GLOBAL.to_owned(), |predicate| predicate.to_string());
                (
                    space.to_owned(),
                    format!("{name} | {} | {context}", keys.join(" ")),
                )
            })
            .collect()
    });
    let mut spaces: Vec<&str> = Vec::new();
    for (space, _) in &bound {
        if !spaces.contains(&space.as_str()) {
            spaces.push(space);
        }
    }
    let mut lines = Vec::new();
    for space in spaces {
        lines.push(format!("[{space}]"));
        lines.extend(
            bound
                .iter()
                .filter(|(of, _)| of == space)
                .map(|(_, line)| line.clone()),
        );
    }
    lines
}

#[gpui_kit::test]
fn the_bound_keys_keep_their_order(cx: &mut TestAppContext) {
    let lines = in_bound_order(cx);
    insta::with_settings!({ prepend_module_to_snapshot => false }, {
        insta::assert_snapshot!("bound_order", lines.join("\n"));
    });
}

#[gpui_kit::test]
fn the_built_in_keymap_builds_the_snapshot_set(cx: &mut TestAppContext) {
    let lines = triples(cx, |cx| {
        let bindings = key_bindings(Keymap::builtin(), cx, None);
        cx.bind_keys(bindings);
    });
    insta::with_settings!({ prepend_module_to_snapshot => false }, {
        insta::assert_snapshot!("bound_keys", lines.join("\n"));
    });
}

#[gpui_kit::test]
fn a_module_binds_only_its_own_commands(cx: &mut TestAppContext) {
    let actions: Vec<&'static str> = cx.update(|cx: &mut App| {
        crate::file_list::bind_keys(cx);
        let keymap = cx.key_bindings();
        let keymap = keymap.borrow();
        keymap
            .bindings()
            .map(|binding| binding.action().name())
            .collect()
    });
    let foreign: Vec<&str> = actions
        .iter()
        .copied()
        .filter(|action| !action.starts_with("file_list::"))
        .collect();
    assert_eq!((actions.len(), foreign), (68, Vec::<&str>::new()));
}

#[gpui_kit::test]
fn every_keymap_command_with_an_action_builds(cx: &mut TestAppContext) {
    let broken: Vec<&str> = cx.update(|cx: &mut App| {
        Keymap::builtin()
            .binds()
            .iter()
            .filter_map(|bind| bind.spec.action)
            .filter(|action| !is_module_action(action) && cx.build_action(action, None).is_err())
            .collect()
    });
    assert_eq!(broken, Vec::<&str>::new());
}

#[test]
fn pdf_keys_shadow_only_link_follow() {
    let binds = Keymap::builtin().binds();
    let in_context = |context: &str| -> Vec<(String, &'static str)> {
        binds
            .iter()
            .filter(|bind| bind.context == context)
            .flat_map(|bind| {
                bind.keys
                    .iter()
                    .map(|key| (super::normal_key(key).unwrap_or_default(), bind.spec.name))
            })
            .collect()
    };
    let viewer = in_context("Viewer");
    let shadowed: Vec<(String, &str, &str)> = in_context("Pdf")
        .into_iter()
        .filter_map(|(key, pdf)| {
            let (_, under) = viewer.iter().find(|(used, _)| *used == key)?;
            Some((key, *under, pdf))
        })
        .collect();
    assert_eq!(
        shadowed,
        [("enter".to_owned(), "lister.find_next", "pdf.link_follow"),]
    );
}

#[test]
fn drawer_keys_belong_to_the_shared_view_commands_in_every_viewer() {
    let binds = Keymap::builtin().binds();
    let keyed = |key: &str| -> Vec<(String, &str)> {
        binds
            .iter()
            .filter(|bind| bind.keys.iter().any(|used| used == key))
            .map(|bind| (bind.context.clone(), bind.spec.name))
            .collect()
    };
    let compare = |key: &str, name| (key.to_owned(), name);
    assert_eq!(
        keyed("ctrl-b"),
        [
            ("Viewer".to_owned(), "view.left_drawer"),
            compare("CompareView", "compare.changes")
        ]
    );
    assert_eq!(
        keyed("ctrl-i"),
        [
            ("Viewer".to_owned(), "view.right_drawer"),
            compare("CompareView", "compare.details")
        ]
    );
}

#[test]
fn every_command_label_is_the_cmd_id_of_its_name() {
    let wrong: Vec<&str> = all()
        .filter(|spec| spec.label != format!("cmd-{}", spec.name.replace(['.', '_'], "-")))
        .map(|spec| spec.name)
        .collect();
    assert_eq!(wrong, Vec::<&str>::new());
}

#[test]
fn every_command_label_exists_in_the_bundle() {
    let missing: Vec<&str> = all()
        .filter(|spec| !catalog().has(spec.label))
        .map(|spec| spec.label)
        .collect();
    assert_eq!(missing, Vec::<&str>::new());
}

#[test]
fn every_cmd_message_in_the_files_belongs_to_a_command() {
    let labels: HashSet<&str> = registry().map(|spec| spec.label).collect();
    let orphans: Vec<&str> = FILES
        .iter()
        .flat_map(|(_, source)| source.lines())
        .filter_map(|line| line.split(" =").next())
        .filter(|id| {
            let base = ["-short", "-fkey"]
                .iter()
                .find_map(|suffix| id.strip_suffix(suffix))
                .unwrap_or(id);
            id.starts_with("cmd-") && !labels.contains(base)
        })
        .filter(|id| cfg!(feature = "tester") || !TESTER_LABELS.contains(id))
        .filter(|id| !WINDOW_ENTRY_LABELS.contains(id))
        .collect();
    assert_eq!(orphans, Vec::<&str>::new());
}

#[test]
fn entries_cover_every_command_in_order() {
    let names: Vec<&str> = entries().iter().map(|entry| entry.spec.name).collect();
    let all: Vec<&str> = all().map(|spec| spec.name).collect();
    assert_eq!(names[..all.len()], all);
}

#[test]
fn every_entry_is_enabled_and_only_the_asking_ones_take_an_argument() {
    let entries = entries();
    let disabled = entries.iter().filter(|entry| !entry.enabled).count();
    let asking: Vec<&str> = entries
        .iter()
        .filter(|entry| entry.arg.is_some())
        .map(|entry| entry.spec.name)
        .collect();
    assert_eq!(disabled, 0);
    assert_eq!(
        asking,
        [
            "pane.navigate",
            "pane.open_tab",
            "tab.rename",
            "selection.add_pattern",
            "selection.remove_pattern"
        ]
    );
}

#[test]
fn the_command_center_toggle_is_a_hidden_global_command() {
    let toggle = by_name("app.command_palette");
    assert_eq!(
        toggle.map(|spec| (spec.action, spec.context)),
        Some((Some("command_center::Toggle"), GLOBAL))
    );
    let entry = entries()
        .into_iter()
        .find(|entry| entry.spec.name == "app.command_palette");
    assert_eq!(entry.map(|entry| entry.in_palette), Some(false));
}

#[test]
fn every_hidden_name_is_a_registered_command() {
    let known: HashSet<&str> = registry().map(|spec| spec.name).collect();
    let unknown: Vec<&str> = super::palette_hidden::HIDDEN
        .iter()
        .copied()
        .filter(|name| !known.contains(name))
        .collect();
    assert_eq!(unknown, Vec::<&str>::new());
}

#[test]
fn the_palette_entries_match_the_snapshot() {
    let lines: Vec<String> = entries()
        .iter()
        .filter(|entry| !TESTER_ONLY.contains(&entry.spec.name))
        .map(|entry| {
            format!(
                "{} | {} | {}",
                entry.spec.name, entry.spec.context, entry.in_palette
            )
        })
        .collect();
    insta::with_settings!({ prepend_module_to_snapshot => false }, {
        insta::assert_snapshot!("palette_entries", lines.join("\n"));
    });
}

#[test]
fn the_command_box_copy_path_key_stays_out_of_the_palette() {
    let hidden = entries()
        .into_iter()
        .find(|entry| entry.spec.name == "command_center.copy_path")
        .map(|entry| entry.in_palette);
    let shown = entries()
        .into_iter()
        .find(|entry| entry.spec.name == "files.copy_path")
        .map(|entry| entry.in_palette);
    assert_eq!((hidden, shown), (Some(false), Some(true)));
}

const TESTER_ONLY: [&str; 3] = ["app.save_diagnostic_report", "perf.record", "perf.stop"];
const TESTER_ACTIONS: [&str; 3] = [
    "settings_sheet::SaveDiagnosticReport",
    "navo_window::RecordPerformance",
    "navo_window::StopRecording",
];
/// Palette entries the window builds itself, so the registry has no command for them.
const WINDOW_ENTRY_LABELS: [&str; 1] = ["cmd-app-restart-update"];
const TESTER_LABELS: [&str; 3] = [
    "cmd-app-save-diagnostic-report",
    "cmd-perf-record",
    "cmd-perf-stop",
];

#[test]
fn tester_commands_exist_only_in_a_tester_build() {
    let present = all().any(|spec| TESTER_ONLY.contains(&spec.name));
    assert_eq!(present, cfg!(feature = "tester"));
}

#[test]
fn find_results_commands_and_focus_root_are_registered() {
    let focus = by_name("find_results.focus");
    assert_eq!(
        focus.map(|spec| (spec.action, spec.context, spec.label)),
        Some((
            Some("navo_window::FocusFindResults"),
            GLOBAL,
            "cmd-find-results-focus",
        ))
    );
    assert!(
        catalog().has("cmd-find-results-focus") && !tr("cmd-find-results-focus").trim().is_empty()
    );

    let in_find_results: Vec<_> = all().filter(|spec| spec.context == "FindResults").collect();
    assert_eq!(in_find_results.len(), 27);
    for spec in &in_find_results {
        assert!(
            spec.action
                .is_some_and(|action| action.starts_with("find_results::")),
            "unexpected action for {}",
            spec.name
        );
        assert!(
            catalog().has(spec.label) && !tr(spec.label).trim().is_empty(),
            "missing or empty Fluent label for {}",
            spec.name
        );
    }
    assert!(super::focus_paths::knows("FindResults"));
}

#[cfg(feature = "tester")]
#[gpui_kit::test]
fn diagnostic_report_is_in_the_palette_without_a_default_key(cx: &mut TestAppContext) {
    let entry = entries()
        .into_iter()
        .find(|entry| entry.spec.name == "app.save_diagnostic_report")
        .unwrap();
    assert!(entry.enabled && entry.in_palette);
    assert!(
        !bound(cx)
            .iter()
            .any(|binding| Some(binding.action) == entry.spec.action)
    );
}
