//! Localized folder-background context menu with zero-I/O capability gating.

use navo_core::shell_menu::{Group, ItemId, ItemKind, MenuItem, NavoAction, ShellMenu, Submenu};
use navo_l10n::tr;

use super::actions::{ACTION_COMPARE, ACTION_OPEN_IN_EDITOR, ACTION_OPEN_TERMINAL};
use super::merge::{self, Own};
use super::targets::BackgroundCaps;
use super::windows_child::windows_options_item;

use crate::commands::Keymap;
use crate::file_list::{SortBy, SortKey};

/// Public folder-background display inputs used by the window and UI gallery.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackgroundLook {
    pub sort: SortKey,
    pub can_paste: bool,
    pub has_properties: bool,
    /// A compare with the other pane can start from here.
    pub can_compare: bool,
}

const SORTS: [(SortBy, &str, &str, &str, char); 4] = [
    (
        SortBy::Name,
        "file_list::SortName",
        "shell-menu-sort-name",
        "files.sort_by_name",
        'N',
    ),
    (
        SortBy::Ext,
        "file_list::SortExt",
        "shell-menu-sort-ext",
        "files.sort_by_extension",
        'E',
    ),
    (
        SortBy::Date,
        "file_list::SortDate",
        "shell-menu-sort-date",
        "files.sort_by_date",
        'D',
    ),
    (
        SortBy::Size,
        "file_list::SortSize",
        "shell-menu-sort-size",
        "files.sort_by_size",
        'S',
    ),
];

fn with_key(label: String, command: &str, keys: &Keymap) -> String {
    match keys.shown_in(command, "FileList") {
        Some(key) => format!("{label}\t{key}"),
        None => label,
    }
}

fn navo(action: NavoAction, raw: &str, key: char, enabled: bool) -> MenuItem {
    MenuItem {
        access_key: Some(key),
        enabled,
        ..MenuItem::new(ItemId::Navo(action), raw, Group::Navo)
    }
}

fn sort_label(name: &str, current: Option<SortKey>) -> String {
    match current {
        Some(SortKey {
            descending: false, ..
        }) => format!("{name} ↑"),
        Some(SortKey {
            descending: true, ..
        }) => format!("{name} ↓"),
        None => name.to_owned(),
    }
}

fn sort_menu(current: SortKey, keys: &Keymap) -> MenuItem {
    let children = SORTS
        .into_iter()
        .map(|(by, action, label_key, command, key)| {
            let shown = (by == current.by).then_some(current);
            let label = sort_label(&tr(label_key), shown);
            let raw = with_key(label, command, keys);
            MenuItem {
                access_key: Some(key),
                checked: shown.is_some(),
                ..MenuItem::new(ItemId::Action(action), &raw, Group::Navo)
            }
        })
        .collect();
    MenuItem {
        kind: ItemKind::Submenu(Submenu::Filled(children)),
        ..navo(NavoAction::SortBy, &tr("shell-menu-sort-by"), 'S', true)
    }
}

fn new_folder(enabled: bool, keys: &Keymap) -> MenuItem {
    let raw = with_key(tr("cmd-files-new-folder"), "files.new_folder", keys);
    navo(NavoAction::NewFolder, &raw, 'N', enabled)
}

fn new_file(enabled: bool, keys: &Keymap) -> MenuItem {
    let raw = with_key(tr("shell-menu-new-file"), "files.new_file", keys);
    navo(NavoAction::NewFile, &raw, 'F', enabled)
}

fn paste(enabled: bool, keys: &Keymap) -> MenuItem {
    let raw = with_key(tr("cmd-files-paste"), "files.paste", keys);
    navo(NavoAction::Paste, &raw, 'P', enabled)
}

fn refresh(keys: &Keymap) -> MenuItem {
    let raw = with_key(tr("cmd-files-refresh"), "files.refresh", keys);
    navo(NavoAction::Refresh, &raw, 'R', true)
}

fn open_terminal(enabled: bool) -> MenuItem {
    MenuItem {
        enabled,
        ..MenuItem::new(
            ItemId::Action(ACTION_OPEN_TERMINAL),
            &tr("cmd-files-open-terminal"),
            Group::Navo,
        )
    }
}

fn open_in_editor(enabled: bool) -> MenuItem {
    MenuItem {
        enabled,
        ..MenuItem::new(
            ItemId::Action(ACTION_OPEN_IN_EDITOR),
            &tr("shell-menu-open-in-editor"),
            Group::Navo,
        )
    }
}

fn compare_with_other_pane() -> MenuItem {
    MenuItem::new(
        ItemId::Action(ACTION_COMPARE),
        &tr("cmd-compare-with-other-pane"),
        Group::Navo,
    )
}

fn copy_folder_path() -> MenuItem {
    navo(
        NavoAction::CopyPath,
        &tr("shell-menu-copy-folder-path"),
        'C',
        true,
    )
}

/// Builds Navo's native folder-background menu with `Windows options` last when available.
pub(super) fn background_own(
    look: &BackgroundLook,
    caps: &BackgroundCaps,
    keys: &Keymap,
) -> Vec<MenuItem> {
    let mut top = vec![
        new_folder(caps.can_create, keys),
        new_file(caps.can_create, keys),
        paste(caps.can_paste, keys),
        refresh(keys),
        sort_menu(look.sort, keys),
        copy_folder_path(),
        open_terminal(caps.can_open_terminal),
        open_in_editor(caps.can_open_in_editor),
    ];
    top.extend(caps.can_compare.then(compare_with_other_pane));
    if caps.has_shell || look.has_properties {
        let enabled = caps.can_properties || (look.has_properties && caps.can_shell);
        top.push(navo(
            NavoAction::Properties,
            &tr("shell-menu-properties"),
            'I',
            enabled,
        ));
    }
    if caps.has_shell && caps.can_shell {
        top.push(MenuItem::separator(Group::Navo));
        top.push(windows_options_item());
    }
    top
}

fn gallery_background_own(look: &BackgroundLook, keys: &Keymap) -> Own {
    let mut top = vec![
        sort_menu(look.sort, keys),
        refresh(keys),
        copy_folder_path(),
        open_terminal(true),
    ];
    top.extend(look.can_compare.then(compare_with_other_pane));
    Own {
        top,
        after_new: vec![new_file(true, keys)],
        hidden: vec![
            new_folder(true, keys),
            paste(look.can_paste, keys),
            open_in_editor(true),
        ],
    }
}

/// Sample folder menu for the UI gallery.
#[must_use]
pub fn merged_background_menu(shell: &[MenuItem], look: &BackgroundLook) -> ShellMenu {
    merge::merge(shell, &gallery_background_own(look, Keymap::builtin()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(can_compare: bool) -> (BackgroundLook, BackgroundCaps) {
        let look = BackgroundLook {
            sort: SortKey::default(),
            can_paste: false,
            has_properties: false,
            can_compare,
        };
        let caps = BackgroundCaps {
            can_create: true,
            can_paste: false,
            can_open_terminal: true,
            can_open_in_editor: true,
            can_compare,
            can_properties: true,
            has_shell: true,
            can_shell: true,
        };
        (look, caps)
    }

    fn offers_compare(items: &[MenuItem]) -> bool {
        let id = ItemId::Action(ACTION_COMPARE);
        items.iter().any(|item| item.id == id)
    }

    #[test]
    fn the_folder_menu_offers_compare_only_when_one_can_start() {
        let (yes_look, yes_caps) = look(true);
        let (no_look, no_caps) = look(false);
        assert!(offers_compare(&background_own(
            &yes_look,
            &yes_caps,
            Keymap::builtin()
        )));
        assert!(!offers_compare(&background_own(
            &no_look,
            &no_caps,
            Keymap::builtin()
        )));
    }

    #[test]
    fn the_sort_items_show_the_keys_of_the_keymap() {
        let text = "[[bind]]\ncommand = \"files.sort_by_date\"\nkeys = [\"ctrl-alt-d\"]\n";
        let keys = Keymap::builtin().overlay(text).expect("keymap").keymap;
        let accelerator = |keys: &Keymap, at: usize| match sort_menu(SortKey::default(), keys).kind
        {
            ItemKind::Submenu(Submenu::Filled(items)) => items[at].accelerator.clone(),
            _ => None,
        };
        assert_eq!(accelerator(&keys, 2).as_deref(), Some("Ctrl+Alt+D"));
        assert_eq!(
            accelerator(Keymap::builtin(), 0).as_deref(),
            Some("Ctrl+F3")
        );
    }
}
