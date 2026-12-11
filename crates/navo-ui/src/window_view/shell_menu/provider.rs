use std::path::PathBuf;

use navo_core::Location;
use navo_core::shell_menu::{ItemId, ShellMenu, Submenu};

/// Answers `None` while the shell is still working; never blocks.
pub type Reply<T> = Box<dyn Fn() -> Option<Result<T, String>>>;

/// A validated executable association resolved for the `Open with` submenu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenWithApp {
    /// Stable registered application identity used to authorize launch.
    pub id: String,
    /// Human-readable application name shown in the menu.
    pub name: String,
    /// Validated absolute `.exe` path (never a shell command string).
    pub exe: PathBuf,
}

/// Asynchronous file-association cache and safe direct launcher for `Open with`.
pub trait OpenWithProvider {
    /// Returns cached associations for a normalized extension (e.g. `".txt"`) without I/O.
    fn cached_open_with(&self, ext: &str) -> Option<Vec<OpenWithApp>>;
    /// Starts an off-thread lookup for `ext` and returns a non-blocking reply handle.
    fn lookup_open_with(&self, ext: &str) -> Reply<Vec<OpenWithApp>>;
    /// Clears cached associations after an OS file-association change.
    fn invalidate_open_with(&self);
    /// Launches a previously resolved `app_id` with `targets` passed as raw argv (never via shell).
    fn launch_open_with(&self, app_id: &str, targets: &[PathBuf]) -> Reply<()>;
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ScreenSpot {
    pub window: Option<isize>,
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuTarget {
    Items(Vec<Location>),
    Background(Location),
}

impl MenuTarget {
    #[must_use]
    pub fn locations(&self) -> &[Location] {
        match self {
            Self::Items(items) => items,
            Self::Background(folder) => std::slice::from_ref(folder),
        }
    }
}

/// How the shell threads are doing: menus are read ahead only while `can_read_ahead`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShellHealth {
    /// Changes each time a hung shell thread is replaced; a read sent before may never answer.
    pub replaced: u64,
    pub can_read_ahead: bool,
}

pub trait ShellMenuProvider {
    /// `extended` asks for the verbs Explorer adds while Shift is held.
    fn open(&self, target: &MenuTarget, extended: bool) -> Reply<Box<dyn ShellMenuSession>>;
    /// The native menu at `at`, read and shown in one go, for when no session could open.
    fn classic_for(&self, target: &MenuTarget, extended: bool, at: ScreenSpot) -> Reply<()>;
    fn health(&self) -> ShellHealth;

    /// Optional `Open with` association provider (no shell extensions).
    fn open_with(&self) -> Option<&dyn OpenWithProvider> {
        None
    }

    /// Dispatches the OS Properties dialog for `target` directly without enumerating extensions.
    fn open_properties(&self, target: &Location, hwnd: Option<isize>) -> Reply<()> {
        let _ = (target, hwnd);
        Box::new(|| Some(Err(navo_l10n::tr("shell-menu-properties-unavailable"))))
    }
}

pub trait ShellMenuSession {
    fn menu(&self) -> &ShellMenu;
    fn fill(&self, path: &[usize]) -> Reply<Submenu>;
    /// Like `fill`, at the lowest priority; a later `fill` of the same path moves it to the front.
    fn prefill(&self, path: &[usize]) -> Reply<Submenu>;
    fn invoke(&self, id: &ItemId, at: ScreenSpot) -> Reply<()>;
    fn classic(&self, at: ScreenSpot) -> Reply<()>;
}
