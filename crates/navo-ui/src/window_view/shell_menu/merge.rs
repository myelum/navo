use navo_core::shell_menu::{
    Group, ItemId, ItemKind, MenuItem, NavoAction, ShellMenu, Submenu, navo_actions,
};

pub(super) const PROPERTIES_VERB: &str = "properties";

/// Sample file menu for the UI gallery.
#[must_use]
pub fn merged_file_menu(shell: &[MenuItem]) -> ShellMenu {
    let is_shell_only = |item: &MenuItem| {
        matches!(
            item.id,
            ItemId::Navo(NavoAction::Properties | NavoAction::ClassicMenu)
        )
    };
    let (hidden, top): (Vec<_>, Vec<_>) = navo_actions().into_iter().partition(is_shell_only);
    merge(
        shell,
        &Own {
            top,
            hidden,
            ..Own::default()
        },
    )
}

/// Gallery-only merge helper and shared lazy-submenu path collector.
#[derive(Clone, Default)]
pub(super) struct Own {
    pub top: Vec<MenuItem>,
    pub after_new: Vec<MenuItem>,
    pub hidden: Vec<MenuItem>,
}

pub(super) fn merge(shell: &[MenuItem], own: &Own) -> ShellMenu {
    let mut menu = ShellMenu::default();
    menu.items.extend(own.top.iter().cloned());
    if !own.top.is_empty() {
        menu.items.push(MenuItem::separator(Group::Navo));
    }
    let has_native_properties = own
        .top
        .iter()
        .any(|item| item.id == ItemId::Navo(NavoAction::Properties));
    let new_at = new_spot(shell);
    for (index, item) in shell.iter().enumerate() {
        if index == new_at {
            menu.items.extend(own.after_new.iter().cloned());
        }
        if has_native_properties && is_properties(item) {
            continue;
        }
        menu.items.push(item.clone());
    }
    if new_at >= shell.len() {
        menu.items.extend(own.after_new.iter().cloned());
    }
    for item in &own.hidden {
        if already_in_shell(item, shell) {
            continue;
        }
        menu.items.push(MenuItem {
            hidden: true,
            ..item.clone()
        });
    }
    menu
}

fn already_in_shell(item: &MenuItem, shell: &[MenuItem]) -> bool {
    if item.id == ItemId::Navo(NavoAction::Properties) && shell.iter().any(is_properties) {
        return true;
    }
    shell.iter().any(|existing| existing.id == item.id)
}

/// Explorer lists New ▸ just above the separator that leads to Properties.
fn new_spot(shell: &[MenuItem]) -> usize {
    let Some(properties) = shell.iter().position(is_properties) else {
        return shell.len();
    };
    shell[..properties]
        .iter()
        .rposition(MenuItem::is_separator)
        .unwrap_or(properties)
}

fn is_properties(item: &MenuItem) -> bool {
    matches!(&item.id, ItemId::Shell { verb: Some(verb), .. } if verb.eq_ignore_ascii_case(PROPERTIES_VERB))
}

/// The paths of submenus the shell has yet to fill, in `items` and the filled submenus below them.
pub(super) fn lazy_paths(items: &[MenuItem], parent: &[usize]) -> Vec<Vec<usize>> {
    let mut lazy = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let path = [parent, &[index]].concat();
        match &item.kind {
            ItemKind::Submenu(Submenu::Lazy) => lazy.push(path),
            ItemKind::Submenu(Submenu::Filled(children)) => {
                lazy.extend(lazy_paths(children, &path));
            }
            _ => {}
        }
    }
    lazy
}
