//! Context-menu target snapshots and zero-I/O capability gating.

use gpui_kit::{Pixels, Point, Window};
use navo_core::{Location, PaneId, Tab, TabId};
use navo_fs::view::Rows;
use navo_fs::{Capabilities, EntryKind, FileStamp, FsEntry, ProviderOps};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use super::provider::ScreenSpot;
use crate::format;

pub(in crate::window_view) struct Targets {
    pub items: Vec<Location>,
    pub rows: Vec<u64>,
    pub single_folder: bool,
    pub any_folder: bool,
    pub any_readonly: bool,
    pub single_stamp: Option<FileStamp>,
    pub context: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::window_view) struct ItemSnapshot {
    pub rows: Vec<u64>,
    pub items: Vec<Location>,
    pub single_folder: bool,
    pub any_folder: bool,
    pub single_stamp: Option<FileStamp>,
}

impl ItemSnapshot {
    /// Local folder to launch an external terminal in: the selected folder itself when single,
    /// otherwise the containing folder (or parent of a single search-result item).
    pub(super) fn terminal_folder(&self, pane_folder: &Location) -> Option<Location> {
        if self.single_folder {
            return self.items.first().cloned();
        }
        if !is_results(pane_folder) {
            return Some(pane_folder.clone());
        }
        (self.items.len() == 1)
            .then(|| self.items.first().and_then(Location::parent))
            .flatten()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MenuSnapshot {
    pub pane: PaneId,
    pub tab: TabId,
    pub folder: Location,
    pub items: Option<ItemSnapshot>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::window_view) struct ItemCaps {
    pub can_open: bool,
    pub can_view: bool,
    pub can_edit: bool,
    pub can_open_in_editor: bool,
    pub can_open_terminal: bool,
    pub can_compare: bool,
    pub can_clipboard_cut: bool,
    pub can_clipboard_copy: bool,
    pub can_paste: bool,
    pub can_copy_to_other_pane: bool,
    pub can_move_to_other_pane: bool,
    pub can_compress: bool,
    pub can_extract: bool,
    pub can_copy_path: bool,
    pub can_create_shortcut: bool,
    pub can_rename: bool,
    pub can_recycle: bool,
    pub can_delete_permanent: bool,
    pub show_delete_permanent: bool,
    pub can_properties: bool,
    pub has_shell: bool,
    pub can_shell: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct BackgroundCaps {
    pub can_create: bool,
    pub can_paste: bool,
    pub can_open_terminal: bool,
    pub can_open_in_editor: bool,
    pub can_compare: bool,
    pub can_properties: bool,
    pub has_shell: bool,
    pub can_shell: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MenuCaps {
    Item(ItemCaps),
    Background(BackgroundCaps),
}

impl MenuCaps {
    pub(super) fn can_shell(&self) -> bool {
        match self {
            Self::Item(caps) => caps.can_shell,
            Self::Background(caps) => caps.can_shell,
        }
    }

    pub(super) fn can_properties(&self) -> bool {
        match self {
            Self::Item(caps) => caps.can_properties,
            Self::Background(caps) => caps.can_properties,
        }
    }

    pub(super) fn can_compare(&self) -> bool {
        match self {
            Self::Item(caps) => caps.can_compare,
            Self::Background(caps) => caps.can_compare,
        }
    }

    pub(super) fn can_paste(&self) -> bool {
        match self {
            Self::Item(caps) => caps.can_paste,
            Self::Background(caps) => caps.can_paste,
        }
    }
}

pub(in crate::window_view) struct ItemCapContext<'a> {
    pub provider: &'a dyn ProviderOps,
    pub pane_folder: &'a Location,
    pub other_folder: Option<&'a Location>,
    pub has_files_to_paste: bool,
    pub can_compare: bool,
    pub has_shell: bool,
}

pub(super) fn is_archive(location: &Location) -> bool {
    location.provider() == &navo_fs::archive::provider_id()
}

pub(super) fn is_sftp(location: &Location) -> bool {
    location.provider() == &navo_fs::remote::provider_id()
}

pub(super) fn is_results(location: &Location) -> bool {
    location.provider().as_str() == "find"
}

/// True for OS-local filesystems (plus `FakeFs` in unit tests so local-mode tests exercise OS verbs).
pub(super) fn is_local_fs(location: &Location) -> bool {
    #[cfg(test)]
    {
        location.is_local() || location.provider().as_str() == "fake"
    }
    #[cfg(not(test))]
    {
        location.is_local()
    }
}

fn provider_caps(provider: &dyn ProviderOps, location: &Location) -> Capabilities {
    if is_archive(location) {
        return Capabilities::default();
    }
    let caps = provider.capabilities();
    if location.is_local() && provider.id() == navo_core::ProviderId::local() {
        Capabilities {
            write: true,
            rename: true,
            recycle: true,
            ..caps
        }
    } else {
        caps
    }
}

fn folder_is_writable(provider: &dyn ProviderOps, folder: &Location) -> bool {
    provider_caps(provider, folder).write && !is_archive(folder) && !is_results(folder)
}

/// Computes item-menu capabilities strictly from cached pane state and provider metadata (zero I/O).
pub(in crate::window_view) fn item_caps(
    snapshot: &ItemSnapshot,
    any_readonly: bool,
    ctx: &ItemCapContext<'_>,
) -> ItemCaps {
    let single = snapshot.items.len() == 1;
    let all_local = !snapshot.items.is_empty() && snapshot.items.iter().all(is_local_fs);
    let any_archive = snapshot.items.iter().any(is_archive);
    let any_sftp = snapshot.items.iter().any(is_sftp);
    let item_provider = match snapshot.items.first() {
        Some(first) if !any_archive => provider_caps(ctx.provider, first),
        _ => Capabilities::default(),
    };
    let folder_writable = folder_is_writable(ctx.provider, ctx.pane_folder);
    let other_writable = ctx
        .other_folder
        .is_some_and(|dest| folder_is_writable(ctx.provider, dest));
    let can_edit = single && all_local && item_provider.write && !any_readonly;
    let show_delete_permanent = !item_provider.recycle && !any_archive;
    ItemCaps {
        can_open: single && (all_local || snapshot.single_folder),
        can_view: single,
        can_edit,
        can_open_in_editor: can_edit,
        can_open_terminal: snapshot
            .terminal_folder(ctx.pane_folder)
            .is_some_and(|folder| folder.is_local()),
        can_compare: ctx.can_compare,
        can_clipboard_cut: all_local
            && item_provider.write
            && !any_readonly
            && !any_archive
            && !any_sftp,
        can_clipboard_copy: all_local && !any_archive && !any_sftp,
        can_paste: ctx.has_files_to_paste
            && folder_writable
            && is_local_fs(ctx.pane_folder)
            && !is_sftp(ctx.pane_folder),
        can_copy_to_other_pane: other_writable,
        can_move_to_other_pane: other_writable
            && item_provider.write
            && !any_readonly
            && !any_archive,
        can_compress: all_local
            && !any_archive
            && !any_sftp
            && folder_writable
            && is_local_fs(ctx.pane_folder)
            && !is_sftp(ctx.pane_folder),
        can_extract: single
            && !snapshot.single_folder
            && !snapshot.any_folder
            && snapshot
                .items
                .first()
                .is_some_and(|item| navo_fs::archive::archive_root(item).is_some()),
        can_copy_path: !snapshot.items.is_empty(),
        can_create_shortcut: single && all_local && !any_archive && !any_sftp && folder_writable,
        can_rename: single && item_provider.rename && !any_readonly && !any_archive,
        can_recycle: item_provider.recycle && item_provider.write && !any_readonly && !any_archive,
        can_delete_permanent: show_delete_permanent && item_provider.write && !any_readonly,
        show_delete_permanent,
        can_properties: ctx.has_shell && single && all_local && !any_archive && !any_sftp,
        has_shell: ctx.has_shell,
        can_shell: ctx.has_shell && all_local && !any_archive && !any_sftp,
    }
}

/// Computes folder-background capabilities strictly from cached pane state (zero I/O).
pub(super) fn background_caps(
    provider: &dyn ProviderOps,
    folder: &Location,
    (has_files_to_paste, can_compare, has_shell): (bool, bool, bool),
) -> BackgroundCaps {
    let writable = folder_is_writable(provider, folder);
    let local = is_local_fs(folder);
    let virtual_folder = is_archive(folder) || is_results(folder) || is_sftp(folder);
    BackgroundCaps {
        can_create: writable,
        can_paste: has_files_to_paste && writable && local && !virtual_folder,
        can_open_terminal: folder.is_local() && !virtual_folder,
        can_open_in_editor: writable && local && !virtual_folder,
        can_compare,
        can_properties: has_shell && local && !virtual_folder,
        has_shell,
        can_shell: has_shell && local && !virtual_folder,
    }
}

pub(super) fn targets(tab: &Tab, details: &Rows) -> Targets {
    let mut rows = tab.selection().marked();
    if rows.is_empty() {
        rows.push(tab.view().cursor);
    }
    let chosen: Vec<(u64, Location, &FsEntry)> = rows
        .into_iter()
        .filter_map(|row| {
            let entry = details.get(usize::try_from(row).ok()?)?;
            if entry.name.as_str() == Some("..") {
                return None;
            }
            let location = tab.entry_location(&entry.name.to_text()).ok()?;
            Some((row, location, entry))
        })
        .collect();
    let bytes = chosen.iter().map(|(_, _, entry)| entry.size).sum();
    let is_folder = |entry: &FsEntry| {
        entry.kind == EntryKind::Folder
            || (entry.kind == EntryKind::Link && entry.attributes.link_to_folder)
    };
    let single_folder = matches!(chosen.as_slice(), [(_, _, entry)] if is_folder(entry));
    let any_folder = chosen.iter().any(|(_, _, entry)| is_folder(entry));
    let any_readonly = chosen.iter().any(|(_, _, entry)| entry.attributes.readonly);
    let single_stamp = match chosen.as_slice() {
        [(_, _, entry)] if !is_folder(entry) => Some(FileStamp {
            size: entry.size,
            modified_ms: entry.modified_ms,
        }),
        _ => None,
    };
    let context = match chosen.as_slice() {
        [(_, _, entry)] => format!("{} · {}", entry.name.display(), format::size(bytes)),
        many => {
            let count = u64::try_from(many.len()).unwrap_or(u64::MAX);
            let items = format::count(count, "item", "items");
            format!("{items} · {}", format::size(bytes))
        }
    };
    let rows = chosen.iter().map(|(row, _, _)| *row).collect();
    let items = chosen
        .into_iter()
        .map(|(_, location, _)| location)
        .collect();
    Targets {
        items,
        rows,
        single_folder,
        any_folder,
        any_readonly,
        single_stamp,
        context,
    }
}

pub(super) fn screen_spot(window: &Window, anchor: Point<Pixels>) -> ScreenSpot {
    let origin = window.bounds().origin;
    let scale = window.scale_factor();
    let to_screen = |logical: Pixels| (f32::from(logical) * scale).round() as i32;
    ScreenSpot {
        window: native_handle(window),
        x: to_screen(origin.x + anchor.x),
        y: to_screen(origin.y + anchor.y),
    }
}

fn native_handle(window: &Window) -> Option<isize> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use navo_core::{AppState, Location, ProviderPath};
    use navo_fs::view::Rows;
    use navo_fs::{Attributes, EntryKind, FsEntry};

    #[test]
    fn context_menu_resolves_a_results_entry_under_its_base() {
        let state = AppState::new(Location::new(r"C:\shown").unwrap());
        let mut tab = state.active_tab().clone();
        tab.set_base(Some(Location::new(r"C:\base").unwrap()));
        let entry = FsEntry {
            name: ProviderPath::from_text(r"sub\a.txt"),
            kind: EntryKind::File,
            size: 1,
            modified_ms: None,
            attributes: Attributes::default(),
        };
        assert_eq!(
            super::targets(&tab, &Rows::from(vec![entry])).items,
            [Location::new(r"C:\base\sub\a.txt").unwrap()]
        );
    }

    #[test]
    fn context_menu_excludes_the_parent_row() {
        use navo_core::{Command, Entry, Event, Listing, apply, apply_event, list_missing};

        let location = Location::new(r"C:\work\sub").unwrap();
        let mut state = AppState::new(location.clone());
        list_missing(&mut state);
        let tab = state.active_tab().id();
        let request = state.active_tab().pending_request().unwrap();
        apply_event(
            &mut state,
            Event::ListingLoaded {
                tab,
                request,
                location,
                listing: Listing::new(vec![
                    Entry {
                        name: "..".to_owned(),
                        is_folder: true,
                    },
                    Entry {
                        name: "a.txt".to_owned(),
                        is_folder: false,
                    },
                ]),
            },
        );
        let parent = FsEntry {
            name: ProviderPath::from_text(".."),
            kind: EntryKind::Folder,
            size: 0,
            modified_ms: None,
            attributes: Attributes::default(),
        };
        let file = FsEntry {
            name: ProviderPath::from_text("a.txt"),
            kind: EntryKind::File,
            size: 5,
            modified_ms: None,
            attributes: Attributes::default(),
        };
        let rows = Rows::from(vec![parent, file]);
        assert!(super::targets(state.active_tab(), &rows).items.is_empty());
        apply(&mut state, &Command::SelectionToggleDown).unwrap();
        apply(&mut state, &Command::SelectionToggle).unwrap();
        assert_eq!(
            super::targets(state.active_tab(), &rows).items,
            [Location::new(r"C:\work\sub\a.txt").unwrap()]
        );
    }
}
