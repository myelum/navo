mod direct;
mod open_with;
#[cfg(feature = "tester")]
mod tester;

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use navo_core::Location;
use navo_core::shell_menu::{ItemId, ShellMenu, Submenu};
use navo_shell::{
    InvokeOptions, MenuError, MenuPaths, MenuSession, Pending, ScreenPoint, ShellMenuService, Show,
    WindowHandle, WorkerHealth,
};
use navo_ui::window_view::{
    MenuTarget, OpenWithProvider, Reply, ScreenSpot, ShellHealth, ShellMenuProvider,
    ShellMenuSession,
};

const NOT_LOCAL: &str = "the Windows menu works only on local files";
const TOO_LONG: &str = "the Windows menu cannot open paths longer than 259 characters";
const RENAMED: &str = "the Windows menu cannot open names that Windows would change: \
     a trailing dot or space, or a device name such as NUL";
const SHELL_MAX: usize = 259;
const VERBATIM: &str = r"\\?\";
const VERBATIM_UNC: &str = r"\\?\UNC\";

pub fn provider() -> Option<Rc<dyn ShellMenuProvider>> {
    if !cfg!(windows) {
        return None;
    }
    started()
}

fn started() -> Option<Rc<dyn ShellMenuProvider>> {
    let service = ShellMenuService::start().ok()?;
    let provider = provider_with(Rc::new(service));
    #[cfg(feature = "tester")]
    let provider = tester::wrap(provider);
    Some(provider)
}

fn provider_with<S: ShellService>(service: Rc<S>) -> Rc<dyn ShellMenuProvider> {
    #[cfg(windows)]
    let open_with = open_with::OpenWithService::windows();
    #[cfg(not(windows))]
    let open_with = open_with::OpenWithService::empty();
    let properties = direct::PropertiesService::platform();
    Rc::new(Provider {
        service,
        open_with,
        properties,
    })
}

trait ShellSession: 'static {
    fn menu(&self) -> &ShellMenu;
    fn worker_id(&self) -> u64;
    fn is_retired(&self) -> bool;
    fn fill(&self, path: &[usize]) -> Reply<Submenu>;
    fn prefill(&self, path: &[usize]) -> Reply<Submenu>;
    fn invoke(&self, id: &ItemId, at: ScreenSpot) -> Reply<()>;
    fn classic(&self, at: ScreenSpot) -> Reply<()>;
}

trait ShellService: 'static {
    type Session: ShellSession;
    fn open_paths(&self, paths: MenuPaths, extended: bool) -> Reply<Self::Session>;
    fn classic_for(&self, paths: MenuPaths, extended: bool, at: ScreenSpot) -> Reply<()>;
    fn health(&self) -> WorkerHealth;
    fn current_worker_id(&self) -> u64;
}

impl ShellSession for MenuSession {
    fn menu(&self) -> &ShellMenu {
        Self::menu(self)
    }

    fn worker_id(&self) -> u64 {
        Self::worker_id(self)
    }

    fn is_retired(&self) -> bool {
        Self::is_retired(self)
    }

    fn fill(&self, path: &[usize]) -> Reply<Submenu> {
        reply(Self::fill(self, path), |submenu| submenu)
    }

    fn prefill(&self, path: &[usize]) -> Reply<Submenu> {
        reply(Self::prefill(self, path), |submenu| submenu)
    }

    fn invoke(&self, id: &ItemId, at: ScreenSpot) -> Reply<()> {
        reply(Self::invoke(self, id, options(at)), |()| ())
    }

    fn classic(&self, at: ScreenSpot) -> Reply<()> {
        let (window, point) = spot(at);
        reply(Self::classic(self, window, point), |_| ())
    }
}

impl ShellService for ShellMenuService {
    type Session = MenuSession;

    fn open_paths(&self, paths: MenuPaths, extended: bool) -> Reply<Self::Session> {
        reply(Self::open_paths(self, paths, extended), |session| session)
    }

    fn classic_for(&self, paths: MenuPaths, extended: bool, at: ScreenSpot) -> Reply<()> {
        let (window, point) = spot(at);
        reply(
            Self::classic_for(self, paths, extended, (window, point)),
            |_| (),
        )
    }

    fn health(&self) -> WorkerHealth {
        Self::health(self)
    }

    fn current_worker_id(&self) -> u64 {
        Self::current_worker_id(self)
    }
}

type WorkerLive = Rc<dyn Fn(u64) -> bool>;

struct Provider<S: ShellService = ShellMenuService> {
    service: Rc<S>,
    open_with: open_with::OpenWithService,
    properties: direct::PropertiesService,
}

struct Session<S: ShellSession> {
    inner: S,
    is_live_worker: WorkerLive,
}

impl<S: ShellSession> Session<S> {
    fn is_stale(&self) -> bool {
        self.inner.is_retired() || !(self.is_live_worker)(self.inner.worker_id())
    }

    fn guard<T: 'static>(&self, inner: Reply<T>) -> Reply<T> {
        let worker_id = self.inner.worker_id();
        let is_live_worker = Rc::clone(&self.is_live_worker);
        Box::new(move || {
            if !is_live_worker(worker_id) {
                return Some(Err(MenuError::Stopped.to_string()));
            }
            inner()
        })
    }
}

struct Unavailable {
    menu: ShellMenu,
    reason: String,
}

fn path_of(location: &Location) -> Result<PathBuf, String> {
    if !location.is_local() {
        return Err(NOT_LOCAL.to_owned());
    }
    navo_fs::os_path(location)
        .map_err(|error| error.message())
        .and_then(shell_form)
}

fn paths_of(target: &MenuTarget) -> Result<MenuPaths, String> {
    match target {
        MenuTarget::Items(items) => items
            .iter()
            .map(path_of)
            .collect::<Result<_, _>>()
            .map(MenuPaths::Items),
        MenuTarget::Background(folder) => path_of(folder).map(MenuPaths::Background),
    }
}

fn shell_form(path: PathBuf) -> Result<PathBuf, String> {
    let plain = without_verbatim(path.into_os_string());
    let text = plain.to_string_lossy();
    if text.encode_utf16().count() > SHELL_MAX {
        return Err(TOO_LONG.to_owned());
    }
    if text.split(['\\', '/']).any(is_renamed_by_win32) {
        return Err(RENAMED.to_owned());
    }
    Ok(PathBuf::from(plain))
}

pub(crate) fn without_verbatim(path: OsString) -> OsString {
    let bytes = path.as_encoded_bytes();
    let starts_with = |head: &str| {
        bytes
            .get(..head.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(head.as_bytes()))
    };
    let (keep, cut) = if starts_with(VERBATIM_UNC) {
        (r"\\", VERBATIM_UNC.len())
    } else if starts_with(VERBATIM) {
        ("", VERBATIM.len())
    } else {
        return path;
    };
    // SAFETY: the cut falls right after an ASCII prefix of bytes from `as_encoded_bytes`.
    let rest = unsafe { OsStr::from_encoded_bytes_unchecked(&bytes[cut..]) };
    let mut plain = OsString::from(keep);
    plain.push(rest);
    plain
}

fn is_renamed_by_win32(part: &str) -> bool {
    if part.ends_with(['.', ' ']) {
        return true;
    }
    let stem = part.split('.').next().unwrap_or(part).trim_end_matches(' ');
    let upper = stem.to_ascii_uppercase();
    match upper.as_bytes() {
        b"CON" | b"PRN" | b"AUX" | b"NUL" => true,
        [b'C', b'O', b'M', digit] | [b'L', b'P', b'T', digit] => (b'1'..=b'9').contains(digit),
        _ => false,
    }
}

fn reply<T: 'static, U>(pending: Pending<T>, map: impl Fn(T) -> U + 'static) -> Reply<U> {
    Box::new(move || {
        let answer = pending.wait_timeout(Duration::ZERO)?;
        Some(answer.map(&map).map_err(|error| error.to_string()))
    })
}

fn options(at: ScreenSpot) -> InvokeOptions {
    InvokeOptions {
        hwnd: at.window.map(WindowHandle),
        point: Some(ScreenPoint { x: at.x, y: at.y }),
        show: Show::Normal,
    }
}

fn session_reply<S: ShellSession>(
    pending: Reply<S>,
    is_live_worker: WorkerLive,
) -> Reply<Box<dyn ShellMenuSession>> {
    Box::new(move || {
        let answer = pending()?;
        Some(match answer {
            Ok(session) if session.is_retired() || !is_live_worker(session.worker_id()) => {
                Err(MenuError::Stopped.to_string())
            }
            Ok(session) => Ok(Box::new(Session {
                inner: session,
                is_live_worker: Rc::clone(&is_live_worker),
            }) as Box<dyn ShellMenuSession>),
            Err(error) => Err(error),
        })
    })
}

fn unavailable(reason: String) -> Reply<Box<dyn ShellMenuSession>> {
    Box::new(move || {
        let unavailable = Unavailable {
            menu: ShellMenu::default(),
            reason: reason.clone(),
        };
        Some(Ok(Box::new(unavailable) as Box<dyn ShellMenuSession>))
    })
}

fn spot(at: ScreenSpot) -> (WindowHandle, ScreenPoint) {
    let window = WindowHandle(at.window.unwrap_or_default());
    (window, ScreenPoint { x: at.x, y: at.y })
}

fn refused<T>(reason: String) -> Reply<T> {
    Box::new(move || Some(Err(reason.clone())))
}

impl<S: ShellService> ShellMenuProvider for Provider<S> {
    fn open(&self, target: &MenuTarget, extended: bool) -> Reply<Box<dyn ShellMenuSession>> {
        match paths_of(target) {
            Ok(paths) => {
                let service = Rc::clone(&self.service);
                let is_live_worker: WorkerLive =
                    Rc::new(move |worker_id| service.current_worker_id() == worker_id);
                session_reply(self.service.open_paths(paths, extended), is_live_worker)
            }
            Err(reason) => unavailable(reason),
        }
    }

    fn classic_for(&self, target: &MenuTarget, extended: bool, at: ScreenSpot) -> Reply<()> {
        match paths_of(target) {
            Ok(paths) => self.service.classic_for(paths, extended, at),
            Err(reason) => refused(reason),
        }
    }

    fn health(&self) -> ShellHealth {
        let health = self.service.health();
        ShellHealth {
            replaced: health.replaced,
            can_read_ahead: health.can_read_ahead,
        }
    }

    fn open_with(&self) -> Option<&dyn OpenWithProvider> {
        Some(&self.open_with)
    }

    fn open_properties(&self, target: &Location, hwnd: Option<isize>) -> Reply<()> {
        self.properties.open_properties(target, hwnd)
    }
}

impl<S: ShellSession> ShellMenuSession for Session<S> {
    fn menu(&self) -> &ShellMenu {
        self.inner.menu()
    }

    fn fill(&self, path: &[usize]) -> Reply<Submenu> {
        if self.is_stale() {
            return refused(MenuError::Stopped.to_string());
        }
        self.guard(self.inner.fill(path))
    }

    fn prefill(&self, path: &[usize]) -> Reply<Submenu> {
        if self.is_stale() {
            return refused(MenuError::Stopped.to_string());
        }
        self.guard(self.inner.prefill(path))
    }

    fn invoke(&self, id: &ItemId, at: ScreenSpot) -> Reply<()> {
        if self.is_stale() {
            return refused(MenuError::Stopped.to_string());
        }
        self.guard(self.inner.invoke(id, at))
    }

    fn classic(&self, at: ScreenSpot) -> Reply<()> {
        if self.is_stale() {
            return refused(MenuError::Stopped.to_string());
        }
        self.guard(self.inner.classic(at))
    }
}

impl ShellMenuSession for Unavailable {
    fn menu(&self) -> &ShellMenu {
        &self.menu
    }

    fn fill(&self, _: &[usize]) -> Reply<Submenu> {
        self.refuse()
    }

    fn prefill(&self, _: &[usize]) -> Reply<Submenu> {
        self.refuse()
    }

    fn invoke(&self, _: &ItemId, _: ScreenSpot) -> Reply<()> {
        self.refuse()
    }

    fn classic(&self, _: ScreenSpot) -> Reply<()> {
        self.refuse()
    }
}

impl Unavailable {
    fn refuse<T>(&self) -> Reply<T> {
        refused(self.reason.clone())
    }
}

#[cfg(test)]
mod tests;
