mod bind;
mod button_bar;
mod clipboard;
pub(crate) mod compare;
pub(crate) use sidewise_ui::commands::compare_actions;
mod contexts;
mod find_results;
pub(crate) mod focus_paths;
pub(crate) mod git;
mod keymap;
pub mod kit_keys;
mod layout_mode;
mod marks;
mod multi_rename;
mod overlays;
mod palette_hidden;
mod paths;
mod perf;
mod popup;
mod retained;
mod settings_pages;
mod space;
mod structured;
mod tab_menu;
mod terminal;
mod user_commands;
mod user_keys;
mod viewer;
mod window;

#[cfg(test)]
mod compare_tests;
#[cfg(test)]
mod git_tests;
#[cfg(test)]
mod tests;

use gpui_kit::{App, Global};

use crate::app_menu::MenuCommand;

pub use bind::bind_namespace;
pub(crate) use bind::bind_user_keys;
#[cfg(test)]
use bind::key_bindings;
pub(crate) use compare::is_hidden;
pub use contexts::{GLOBAL, is_within};
pub use focus_paths::Reach;
pub use keymap::{
    Bind, COMPARE_KEYMAP, Keymap, KeymapError, KeymapWarning, Overlaid, UserKeymapError,
    normal_key, shown,
};
pub use layout_mode::CONTEXT as LAYOUT_MODE;
pub use layout_mode::{is_fixed_digit, is_shown_key};
pub(crate) use user_keys::{RunUserCommand, bind_user_command_keys, set_user_keys, user_keys};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CommandSpec {
    pub name: &'static str,
    pub label: &'static str,
    pub context: &'static str,
    pub action: Option<&'static str>,
}

struct Group {
    context: &'static str,
    commands: &'static [(&'static str, &'static str, &'static str)],
}

const MENU_ONLY: [(&str, &str); 3] = [
    ("window.new", "cmd-window-new"),
    ("workspace.list", "cmd-workspace-list"),
    ("app.quit", "cmd-app-quit"),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ArgKind {
    Path,
    Text,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CommandEntry {
    pub spec: CommandSpec,
    pub enabled: bool,
    pub in_palette: bool,
    pub arg: Option<ArgKind>,
}

const ARGUMENT_COMMANDS: [(&str, &str, &str, ArgKind); 5] = [
    (
        "pane.navigate",
        "command-center-arg-go-to-folder",
        "NavoPane",
        ArgKind::Path,
    ),
    (
        "pane.open_tab",
        "command-center-arg-open-folder-in-tab",
        "NavoPane",
        ArgKind::Path,
    ),
    (
        "tab.rename",
        "command-center-arg-rename-tab",
        "NavoPane",
        ArgKind::Text,
    ),
    (
        "selection.add_pattern",
        "command-center-arg-mark-by-pattern",
        "FileList",
        ArgKind::Text,
    ),
    (
        "selection.remove_pattern",
        "command-center-arg-unmark-by-pattern",
        "FileList",
        ArgKind::Text,
    ),
];

#[must_use]
pub fn entries() -> Vec<CommandEntry> {
    entries_with(true)
}

/// The entries when the clipboard commands are enabled or not (no clipboard hooks).
#[must_use]
pub fn entries_with(has_clipboard: bool) -> Vec<CommandEntry> {
    let bound = all().map(|spec| CommandEntry {
        spec,
        enabled: has_clipboard || !clipboard::needs_hooks(spec.name),
        in_palette: !palette_hidden::HIDDEN.contains(&spec.name)
            && !layout_mode::is_mode_command(spec.name),
        arg: None,
    });
    let asking = ARGUMENT_COMMANDS
        .iter()
        .map(|&(name, label, context, kind)| CommandEntry {
            spec: CommandSpec {
                name,
                label,
                context,
                action: None,
            },
            enabled: true,
            in_palette: true,
            arg: Some(kind),
        });
    bound.chain(asking).collect()
}

/// The commands a user can see: the registry without the hidden Compare commands.
pub fn all() -> impl Iterator<Item = CommandSpec> {
    registry().filter(|spec| !is_hidden(spec.name))
}

/// Every registered command, including the hidden ones.
fn registry() -> impl Iterator<Item = CommandSpec> {
    let bound = [
        window::GROUPS.as_slice(),
        tab_menu::GROUPS.as_slice(),
        popup::GROUPS.as_slice(),
        marks::GROUPS.as_slice(),
        paths::GROUPS.as_slice(),
        overlays::GROUPS.as_slice(),
        settings_pages::GROUPS.as_slice(),
        viewer::GROUPS.as_slice(),
        space::GROUPS.as_slice(),
        structured::GROUPS.as_slice(),
        multi_rename::GROUPS.as_slice(),
        perf::GROUPS.as_slice(),
        retained::GROUPS.as_slice(),
        git::GROUPS.as_slice(),
        clipboard::GROUPS.as_slice(),
        compare::GROUPS.as_slice(),
        user_commands::GROUPS.as_slice(),
        button_bar::GROUPS.as_slice(),
        terminal::GROUPS.as_slice(),
        find_results::GROUPS.as_slice(),
    ];
    let actions = bound.into_iter().flatten().flat_map(|group| {
        group
            .commands
            .iter()
            .map(|&(action, name, label)| CommandSpec {
                name,
                label,
                context: group.context,
                action: Some(action),
            })
    });
    let menu = MENU_ONLY.iter().map(|&(name, label)| CommandSpec {
        name,
        label,
        context: GLOBAL,
        action: None,
    });
    let layout_mode = layout_mode::COMMANDS
        .iter()
        .map(|&(name, label)| CommandSpec {
            name,
            label,
            context: LAYOUT_MODE,
            action: None,
        });
    actions.chain(menu).chain(layout_mode)
}

#[must_use]
pub fn for_action(action: &str) -> Option<CommandSpec> {
    registry().find(|spec| spec.action == Some(action))
}

#[must_use]
pub fn by_name(name: &str) -> Option<CommandSpec> {
    registry().find(|spec| spec.name == name)
}

#[must_use]
pub fn for_menu(command: MenuCommand) -> &'static str {
    match command {
        MenuCommand::CommandPalette => "app.command_palette",
        MenuCommand::NewWindow => "window.new",
        MenuCommand::Workspaces => "workspace.list",
        MenuCommand::Help => "help.key_map",
        MenuCommand::Quit => "app.quit",
        MenuCommand::AllSettings => "settings.toggle",
    }
}

struct Active(Keymap);

impl Global for Active {}

#[must_use]
pub fn active(cx: &App) -> &Keymap {
    cx.try_global::<Active>()
        .map_or_else(|| Keymap::builtin(), |active| &active.0)
}

pub fn set_active(cx: &mut App, keymap: Keymap) {
    cx.set_global(Active(keymap));
}
