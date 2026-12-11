//! Localized native item-menu groups and snapshot-bound command dispatch.

use gpui_kit::ClipboardItem;
use navo_core::shell_menu::{Group, ItemId, MenuItem, NavoAction};
use navo_core::{Command, Location, OpKind, PaneId};
use navo_l10n::tr;

use super::super::clipboard::ClipboardEffect;
use super::NavoWindow;
use super::compress::{ACTION_COMPRESS, compress_item};
use super::direct::{ACTION_CREATE_SHORTCUT, create_shortcut_item, properties_item};
use super::extract::{ACTION_EXTRACT, extract_item};
use super::run::ShellCall;
use super::targets::{ItemCaps, MenuCaps, MenuSnapshot};
use super::windows_child::windows_options_item;
use crate::commands::Keymap;
use crate::file_list::SortBy;
use crate::prelude::*;
use crate::status_bar::StatusNotice;

const UNKNOWN_ACTION: &str = "This menu item has no command";

pub(super) const ACTION_CLIPBOARD_CUT: &str = "file_list::ClipboardCut";
pub(super) const ACTION_CLIPBOARD_COPY: &str = "file_list::ClipboardCopy";
pub(super) const ACTION_OPEN_IN_EDITOR: &str = "file_list::ChooseEditor";
pub(super) const ACTION_OPEN_TERMINAL: &str = "navo_window::OpenTerminal";
pub(super) const ACTION_COMPARE: &str = "compare::WithOtherPane";
pub(super) const ACTION_DELETE_PERMANENT: &str = "file_list::DeleteItems";

fn with_key(label: String, command: &str, keys: &Keymap) -> String {
    match keys.shown_in(command, "FileList") {
        Some(key) => format!("{label}\t{key}"),
        None => label,
    }
}

fn navo_item(action: NavoAction, raw: &str, key: char, enabled: bool) -> MenuItem {
    MenuItem {
        access_key: Some(key),
        enabled,
        ..MenuItem::new(ItemId::Navo(action), raw, Group::Navo)
    }
}

fn action_item(id: &'static str, raw: &str, key: Option<char>, enabled: bool) -> MenuItem {
    MenuItem {
        access_key: key,
        enabled,
        ..MenuItem::new(ItemId::Action(id), raw, Group::Navo)
    }
}

/// Builds Navo's localized, capability-gated native file/selection action groups.
pub(super) fn file_own(
    caps: &ItemCaps,
    keys: &Keymap,
    open_with: Option<MenuItem>,
) -> Vec<MenuItem> {
    let mut top = open_group(caps, keys, open_with);
    top.push(MenuItem::separator(Group::Navo));
    top.extend(clipboard_group(caps, keys));
    top.push(MenuItem::separator(Group::Navo));
    top.extend(transfer_group(caps, keys));
    top.push(MenuItem::separator(Group::Navo));
    top.extend(manage_group(caps, keys));
    if caps.has_shell {
        top.push(MenuItem::separator(Group::Navo));
        top.push(properties_item(caps.can_properties));
    }
    if caps.has_shell && caps.can_shell {
        top.push(MenuItem::separator(Group::Navo));
        top.push(windows_options_item());
    }
    top
}

fn open_group(caps: &ItemCaps, keys: &Keymap, open_with: Option<MenuItem>) -> Vec<MenuItem> {
    let mut items = vec![navo_item(
        NavoAction::Open,
        &with_key(tr("cmd-files-open"), "files.open", keys),
        'O',
        caps.can_open,
    )];
    if let Some(open_with) = open_with {
        items.push(open_with);
    }
    items.extend([
        navo_item(
            NavoAction::View,
            &with_key(tr("cmd-files-view"), "files.view", keys),
            'V',
            caps.can_view,
        ),
        navo_item(
            NavoAction::Edit,
            &with_key(tr("cmd-files-edit"), "files.edit", keys),
            'E',
            caps.can_edit,
        ),
        action_item(
            ACTION_OPEN_IN_EDITOR,
            &with_key(tr("shell-menu-open-in-editor"), "files.edit_with", keys),
            Some('N'),
            caps.can_open_in_editor,
        ),
        action_item(
            ACTION_OPEN_TERMINAL,
            &tr("cmd-files-open-terminal"),
            None,
            caps.can_open_terminal,
        ),
    ]);
    if caps.can_compare {
        items.push(action_item(
            ACTION_COMPARE,
            &tr("cmd-compare-with-other-pane"),
            None,
            true,
        ));
    }
    items
}

fn clipboard_group(caps: &ItemCaps, keys: &Keymap) -> [MenuItem; 3] {
    [
        action_item(
            ACTION_CLIPBOARD_CUT,
            &with_key(tr("shell-menu-cut"), "files.clipboard_cut", keys),
            Some('T'),
            caps.can_clipboard_cut,
        ),
        action_item(
            ACTION_CLIPBOARD_COPY,
            &with_key(tr("shell-menu-copy"), "files.clipboard_copy", keys),
            Some('C'),
            caps.can_clipboard_copy,
        ),
        navo_item(
            NavoAction::Paste,
            &with_key(tr("cmd-files-paste"), "files.paste", keys),
            'P',
            caps.can_paste,
        ),
    ]
}

fn transfer_group(caps: &ItemCaps, keys: &Keymap) -> Vec<MenuItem> {
    let mut items = vec![
        navo_item(
            NavoAction::Copy,
            &with_key(tr("shell-menu-copy-to-other-pane"), "files.copy", keys),
            'Y',
            caps.can_copy_to_other_pane,
        ),
        navo_item(
            NavoAction::Move,
            &with_key(tr("shell-menu-move-to-other-pane"), "files.move", keys),
            'M',
            caps.can_move_to_other_pane,
        ),
        compress_item(caps.can_compress),
    ];
    if caps.can_extract {
        items.push(extract_item(true));
    }
    items
}

fn manage_group(caps: &ItemCaps, keys: &Keymap) -> [MenuItem; 4] {
    [
        create_shortcut_item(caps.can_create_shortcut),
        navo_item(
            NavoAction::CopyPath,
            &tr("shell-menu-copy-path"),
            'A',
            caps.can_copy_path,
        ),
        navo_item(
            NavoAction::Rename,
            &with_key(tr("cmd-files-rename"), "files.rename", keys),
            'R',
            caps.can_rename,
        ),
        delete_item(caps, keys),
    ]
}

fn delete_item(caps: &ItemCaps, keys: &Keymap) -> MenuItem {
    if caps.show_delete_permanent {
        action_item(
            ACTION_DELETE_PERMANENT,
            &with_key(tr("shell-menu-delete-permanently"), "files.delete", keys),
            Some('D'),
            caps.can_delete_permanent,
        )
    } else {
        navo_item(
            NavoAction::Delete,
            &with_key(tr("shell-menu-delete"), "files.recycle", keys),
            'D',
            caps.can_recycle,
        )
    }
}

impl NavoWindow {
    pub(super) fn run_navo(
        &mut self,
        action: NavoAction,
        (snapshot, caps): (&MenuSnapshot, MenuCaps),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            NavoAction::Open => self.menu_open_item(snapshot, caps, cx),
            NavoAction::View => self.menu_view_item(snapshot, caps, window, cx),
            NavoAction::Edit => self.menu_edit_item(snapshot, caps, false, window, cx),
            NavoAction::Copy if matches!(caps, MenuCaps::Item(ic) if ic.can_copy_to_other_pane) => {
                self.prepare_operation(OpKind::Copy);
            }
            NavoAction::Move if matches!(caps, MenuCaps::Item(ic) if ic.can_move_to_other_pane) => {
                self.prepare_operation(OpKind::Move);
            }
            NavoAction::Rename => self.menu_rename_item(snapshot, caps),
            NavoAction::Delete if matches!(caps, MenuCaps::Item(ic) if ic.can_recycle) => {
                self.prepare_operation(OpKind::Recycle);
            }
            NavoAction::NewFolder if matches!(caps, MenuCaps::Background(bc) if bc.can_create) => {
                self.ask_new_folder();
            }
            NavoAction::NewFile if matches!(caps, MenuCaps::Background(bc) if bc.can_create) => {
                self.ask_new_file();
            }
            NavoAction::Paste if caps.can_paste() => self.paste(),
            NavoAction::Refresh => self.apply(&Command::PaneRefresh, window, cx),
            NavoAction::CopyPath => self.copy_snapshot_paths(snapshot, cx),
            NavoAction::Properties if caps.can_properties() => {
                self.invoke_properties(snapshot, caps);
            }
            NavoAction::ClassicMenu if caps.can_shell() => {
                self.start_shell_call(ShellCall::Classic);
            }
            _ => {}
        }
    }

    pub(super) fn run_named(
        &mut self,
        name: &str,
        (snapshot, caps): (&MenuSnapshot, MenuCaps),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match name {
            ACTION_CLIPBOARD_CUT if matches!(caps, MenuCaps::Item(ic) if ic.can_clipboard_cut) => {
                self.put_on_clipboard(ClipboardEffect::Move);
            }
            ACTION_CLIPBOARD_COPY if matches!(caps, MenuCaps::Item(ic) if ic.can_clipboard_copy) => {
                self.put_on_clipboard(ClipboardEffect::Copy);
            }
            ACTION_OPEN_IN_EDITOR => self.menu_open_in_editor(snapshot, caps, window, cx),
            ACTION_OPEN_TERMINAL => self.menu_open_terminal(snapshot, caps, window, cx),
            ACTION_COMPARE if caps.can_compare() => self.menu_compare(window, cx),
            ACTION_CREATE_SHORTCUT => self.ask_create_shortcut(snapshot, caps),
            ACTION_COMPRESS => self.ask_compress(snapshot, caps),
            ACTION_EXTRACT => self.ask_extract(snapshot, caps),
            ACTION_DELETE_PERMANENT if matches!(caps, MenuCaps::Item(ic) if ic.can_delete_permanent) =>
            {
                self.prepare_operation(OpKind::Delete);
            }
            "file_list::SortName" => {
                self.browser.sort_by(SortBy::Name);
            }
            "file_list::SortExt" => {
                self.browser.sort_by(SortBy::Ext);
            }
            "file_list::SortDate" => {
                self.browser.sort_by(SortBy::Date);
            }
            "file_list::SortSize" => {
                self.browser.sort_by(SortBy::Size);
            }
            ACTION_CLIPBOARD_CUT
            | ACTION_CLIPBOARD_COPY
            | ACTION_COMPARE
            | ACTION_DELETE_PERMANENT => {}
            _ => self.dispatch_fallback_action(name, snapshot.pane, window, cx),
        }
    }

    fn menu_open_item(&mut self, snapshot: &MenuSnapshot, caps: MenuCaps, cx: &mut Context<Self>) {
        let MenuCaps::Item(ic) = caps else { return };
        let Some(items) = &snapshot.items else { return };
        if ic.can_open
            && let [row] = items.rows.as_slice()
        {
            self.browser.open_row(*row);
            self.note_seen(cx);
        }
    }

    fn menu_view_item(
        &mut self,
        snapshot: &MenuSnapshot,
        caps: MenuCaps,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let MenuCaps::Item(ic) = caps else { return };
        let Some(items) = &snapshot.items else { return };
        if !ic.can_view {
            return;
        }
        if let [row] = items.rows.as_slice() {
            if items.single_folder {
                self.view_or_preview(*row, window, cx);
            } else {
                self.view_row(*row, window, cx);
            }
        }
    }

    fn menu_edit_item(
        &mut self,
        snapshot: &MenuSnapshot,
        caps: MenuCaps,
        choose: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let MenuCaps::Item(ic) = caps else { return };
        let allowed = if choose {
            ic.can_open_in_editor
        } else {
            ic.can_edit
        };
        if !allowed {
            return;
        }
        if let Some(items) = &snapshot.items
            && let [target] = items.items.as_slice()
        {
            self.open_for_edit((target.clone(), choose), window, cx);
        }
    }

    fn menu_open_in_editor(
        &mut self,
        snapshot: &MenuSnapshot,
        caps: MenuCaps,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match caps {
            MenuCaps::Item(_) => self.menu_edit_item(snapshot, caps, true, window, cx),
            MenuCaps::Background(bc) if bc.can_open_in_editor => {
                self.open_for_edit((snapshot.folder.clone(), false), window, cx);
            }
            MenuCaps::Background(_) => {}
        }
    }

    fn menu_rename_item(&mut self, snapshot: &MenuSnapshot, caps: MenuCaps) {
        let MenuCaps::Item(ic) = caps else { return };
        let Some(items) = &snapshot.items else { return };
        if ic.can_rename
            && let [row] = items.rows.as_slice()
        {
            self.ask_rename(*row);
        }
    }

    fn menu_open_terminal(
        &mut self,
        snapshot: &MenuSnapshot,
        caps: MenuCaps,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let folder = match (caps, &snapshot.items) {
            (MenuCaps::Item(ic), Some(items)) if ic.can_open_terminal => {
                items.terminal_folder(&snapshot.folder)
            }
            (MenuCaps::Background(bc), None) if bc.can_open_terminal => {
                Some(snapshot.folder.clone())
            }
            _ => None,
        };
        let Some(folder) = folder.filter(Location::is_local) else {
            return;
        };
        let pane = snapshot.pane;
        let open = self.terminal.open.clone();
        self.run_off_thread(
            Box::new(move || {
                let opened = open(&folder);
                Box::new(move |view, _, _| view.menu_terminal_done(pane, opened))
            }),
            window,
            cx,
        );
    }

    fn menu_terminal_done(&mut self, pane: PaneId, opened: Result<(), String>) {
        if let Err(error) = opened {
            self.report_pane_error(pane, error.into());
        }
    }

    fn menu_compare(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(refused) = self.browser.compare_with_other_pane(&self.values) {
            self.show_notice(StatusNotice {
                text: tr(refused.fluent_id()).into(),
                is_error: true,
            });
        }
        self.focus_core_pane(window, cx);
    }

    fn dispatch_fallback_action(
        &mut self,
        name: &str,
        pane: PaneId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match cx.build_action(name, None) {
            Ok(action) => window.dispatch_action(action, cx),
            Err(error) => {
                debug_assert!(false, "menu item {name}: {error}");
                self.report_pane_error(pane, format!("{UNKNOWN_ACTION} ({name})").into());
            }
        }
    }

    fn copy_snapshot_paths(&mut self, snapshot: &MenuSnapshot, _: &mut Context<Self>) {
        let items = match &snapshot.items {
            Some(items) => items.items.clone(),
            None => vec![snapshot.folder.clone()],
        };
        if items.is_empty() {
            return;
        }
        self.lane.push(Box::new(move || {
            Box::new(move |_, _, cx| put_paths_on_clipboard(&items, cx))
        }));
    }
}

/// Puts the paths of `items` on the text clipboard, one per line; an archive entry reads as a
/// plain path such as `C:\work\a.zip\docs`.
pub(in crate::window_view) fn put_paths_on_clipboard(items: &[Location], cx: &mut App) {
    let shown = |item: &Location| {
        navo_fs::archive::shown_path(item).unwrap_or_else(|| item.as_str().to_owned())
    };
    let text: Vec<String> = items.iter().map(shown).collect();
    let line_break = if cfg!(windows) { "\r\n" } else { "\n" };
    cx.write_to_clipboard(ClipboardItem::new_string(text.join(line_break)));
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use navo_core::shell_menu::MenuItem;

    use super::file_own;
    use crate::commands::Keymap;
    use crate::file_list::SortKey;
    use crate::window_view::shell_menu::background::{BackgroundLook, background_own};
    use crate::window_view::shell_menu::open_with;
    use crate::window_view::shell_menu::targets::{BackgroundCaps, ItemCaps};

    fn assert_unique_keys(label: &str, items: &[MenuItem]) {
        let mut seen = HashSet::new();
        for item in items {
            if let Some(key) = item.access_key {
                assert!(
                    seen.insert(key),
                    "{label}: duplicate access key '{key}' on {:?}",
                    item.text
                );
            }
            if let Some(children) = item.children() {
                assert_unique_keys(&format!("{label} > {}", item.text), children);
            }
        }
    }

    #[test]
    fn file_and_background_root_menus_have_unique_access_keys() {
        let file_caps = ItemCaps {
            can_open: true,
            can_view: true,
            can_edit: true,
            can_open_in_editor: true,
            can_open_terminal: true,
            can_compare: true,
            can_clipboard_cut: true,
            can_clipboard_copy: true,
            can_paste: true,
            can_copy_to_other_pane: true,
            can_move_to_other_pane: true,
            can_compress: true,
            can_extract: true,
            can_copy_path: true,
            can_create_shortcut: true,
            can_rename: true,
            can_recycle: true,
            can_delete_permanent: true,
            show_delete_permanent: false,
            can_properties: true,
            has_shell: true,
            can_shell: true,
        };
        let file_items = file_own(
            &file_caps,
            Keymap::builtin(),
            Some(open_with::menu_item(None)),
        );
        assert_unique_keys("file_own", &file_items);

        let bg_look = BackgroundLook {
            sort: SortKey::default(),
            can_paste: true,
            has_properties: true,
            can_compare: true,
        };
        let bg_caps = BackgroundCaps {
            can_create: true,
            can_paste: true,
            can_open_terminal: true,
            can_open_in_editor: true,
            can_compare: true,
            can_properties: true,
            has_shell: true,
            can_shell: true,
        };
        let bg_items = background_own(&bg_look, &bg_caps, Keymap::builtin());
        assert_unique_keys("background_own", &bg_items);
    }
}
