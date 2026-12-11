//! `Open with` submenu state, single local-file eligibility, and snapshot-bound launch.

use std::path::{Path, PathBuf};

use navo_core::Location;
use navo_core::shell_menu::{Group, ItemId, ItemKind, MenuItem, Submenu};
use navo_l10n::tr;

use super::NavoWindow;
use super::provider::{OpenWithApp, OpenWithProvider, Reply};
use super::targets::{ItemSnapshot, MenuSnapshot, is_archive, is_local_fs, is_sftp};
use crate::prelude::*;

pub(super) const ACTION_OPEN_WITH: &str = "shell_menu.open_with";
const LOADING_NOTE: &str = "shell_menu.open_with.loading";
const EMPTY_NOTE: &str = "shell_menu.open_with.empty";
const VERB_PREFIX: &str = "navo.open_with:";

pub(super) struct OpenWithSeed {
    pub ext: String,
    pub cached: Option<Vec<OpenWithApp>>,
}

pub(super) enum OpenWithPhase {
    Lazy,
    Loading(Reply<Vec<OpenWithApp>>),
    Ready,
    Failed,
}

pub(super) struct OpenWithState {
    pub ext: String,
    pub phase: OpenWithPhase,
}

impl OpenWithState {
    pub(super) fn from_seed(seed: OpenWithSeed) -> (Self, MenuItem) {
        let item = menu_item(seed.cached.as_deref());
        let phase = if seed.cached.is_some() {
            OpenWithPhase::Ready
        } else {
            OpenWithPhase::Lazy
        };
        (
            Self {
                ext: seed.ext,
                phase,
            },
            item,
        )
    }

    pub(super) fn is_loading(&self) -> bool {
        matches!(self.phase, OpenWithPhase::Loading(_))
    }

    /// Starts the off-thread lookup when the submenu is lazy or failed; returns `true` if started.
    pub(super) fn start_lookup(&mut self, provider: &dyn OpenWithProvider) -> bool {
        if !matches!(self.phase, OpenWithPhase::Lazy | OpenWithPhase::Failed) {
            return false;
        }
        self.phase = OpenWithPhase::Loading(provider.lookup_open_with(&self.ext));
        true
    }

    /// Polls an in-flight lookup without blocking; returns the replacement submenu once finished.
    pub(super) fn poll(&mut self) -> Option<Submenu> {
        let OpenWithPhase::Loading(reply) = &self.phase else {
            return None;
        };
        let answer = reply()?;
        match answer {
            Ok(apps) => {
                self.phase = OpenWithPhase::Ready;
                Some(filled_submenu(&apps))
            }
            Err(_) => {
                self.phase = OpenWithPhase::Failed;
                Some(Submenu::Failed)
            }
        }
    }
}

/// Returns the normalized lowercase extension (e.g. `".txt"`) iff the selection is a single
/// local regular file (no multi-select, folders, archives, SFTP, or extensionless files).
pub(super) fn eligible_extension(snapshot: &ItemSnapshot, has_open_with: bool) -> Option<String> {
    if !has_open_with || snapshot.any_folder {
        return None;
    }
    let [location] = snapshot.items.as_slice() else {
        return None;
    };
    if !is_local_fs(location) || is_archive(location) || is_sftp(location) {
        return None;
    }
    normalized_extension(location)
}

fn normalized_extension(location: &Location) -> Option<String> {
    let text = location.path().to_text();
    let name = text.rsplit(['/', '\\']).next()?;
    let ext = Path::new(name).extension()?.to_str()?;
    if ext.is_empty() || ext.contains(char::is_whitespace) {
        return None;
    }
    Some(format!(".{}", ext.to_ascii_lowercase()))
}

pub(super) fn menu_item(cached: Option<&[OpenWithApp]>) -> MenuItem {
    let submenu = match cached {
        Some(apps) => filled_submenu(apps),
        None => Submenu::Lazy,
    };
    MenuItem {
        access_key: Some('H'),
        kind: ItemKind::Submenu(submenu),
        ..MenuItem::new(
            ItemId::Action(ACTION_OPEN_WITH),
            &tr("shell-menu-open-with"),
            Group::Navo,
        )
    }
}

pub(super) fn loading_submenu() -> Submenu {
    Submenu::Filled(vec![note(
        LOADING_NOTE,
        &tr("shell-menu-open-with-loading"),
    )])
}

pub(super) fn filled_submenu(apps: &[OpenWithApp]) -> Submenu {
    if apps.is_empty() {
        return Submenu::Filled(vec![note(EMPTY_NOTE, &tr("shell-menu-open-with-empty"))]);
    }
    Submenu::Filled(apps.iter().map(app_item).collect())
}

fn app_item(app: &OpenWithApp) -> MenuItem {
    let id = ItemId::Shell {
        command: 0,
        verb: Some(format!("{VERB_PREFIX}{}", app.id)),
    };
    MenuItem {
        text: app.name.clone(),
        access_key: None,
        accelerator: None,
        ..MenuItem::new(id, "", Group::Navo)
    }
}

fn note(id: &'static str, text: &str) -> MenuItem {
    MenuItem {
        enabled: false,
        ..MenuItem::new(ItemId::Action(id), text, Group::Other)
    }
}

pub(super) fn extract_app_id(id: &ItemId) -> Option<&str> {
    match id {
        ItemId::Shell {
            verb: Some(verb), ..
        } => verb.strip_prefix(VERB_PREFIX),
        _ => None,
    }
}

pub(super) fn path_in(items: &[MenuItem]) -> Option<Vec<usize>> {
    items
        .iter()
        .position(|item| item.id == ItemId::Action(ACTION_OPEN_WITH))
        .map(|index| vec![index])
}

pub(super) fn sync_submenu(items: &mut [MenuItem], submenu: &Submenu) {
    if let Some(item) = items
        .iter_mut()
        .find(|item| item.id == ItemId::Action(ACTION_OPEN_WITH))
    {
        item.kind = ItemKind::Submenu(submenu.clone());
    }
}

fn target_paths(snapshot: &MenuSnapshot) -> Option<Vec<PathBuf>> {
    let items = snapshot.items.as_ref()?;
    let [loc] = items.items.as_slice() else {
        return None;
    };
    let path = if loc.is_local() {
        navo_fs::os_path(loc).ok()?
    } else {
        #[cfg(test)]
        if loc.provider().as_str() == "fake" {
            return Some(vec![PathBuf::from(loc.path().to_text())]);
        }
        return None;
    };
    Some(vec![path])
}

impl NavoWindow {
    /// Checks the O(1) in-memory `Open with` cache for eligible local targets (zero I/O).
    pub(super) fn open_with_seed(&self, snapshot: &ItemSnapshot) -> Option<OpenWithSeed> {
        let open_with = self.shell_menus.as_deref()?.open_with()?;
        let ext = eligible_extension(snapshot, true)?;
        let cached = open_with.cached_open_with(&ext);
        Some(OpenWithSeed { ext, cached })
    }

    /// Handles `OpenSubmenu` when it targets `Open with`: paints the inline loading note on frame 1
    /// and starts the off-thread registry lookup. Returns `true` if handled.
    pub(super) fn handle_open_with_submenu(
        &mut self,
        path: &[usize],
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(run) = &mut self.menu_run else {
            return false;
        };
        let Some(submenu) = run.open_with_submenu(path) else {
            return false;
        };
        if let Some((view, _)) = &run.view {
            let path = path.to_vec();
            view.update(cx, |menu, cx| {
                menu.set_submenu(&path, submenu, cx);
            });
        }
        true
    }

    /// Launches a chosen `Open with` application against the validated fresh snapshot.
    pub(super) fn invoke_open_with(&mut self, id: &ItemId, app_id: &str, cx: &mut Context<Self>) {
        let Some((snapshot, _)) = self.fresh_snapshot() else {
            return;
        };
        let label = self
            .shell_menu_view()
            .and_then(|view| super::label_of(view.read(cx).menu(), id))
            .unwrap_or_else(|| app_id.to_owned());
        self.close_shell_menu();
        let Some(targets) = target_paths(&snapshot) else {
            return;
        };
        if let Some(run) = &mut self.menu_run
            && let Some(error) = run.start_open_with_launch(app_id, &label, &targets)
        {
            let pane = run.pane;
            self.report_pane_error(pane, error.into());
        }
    }
}
