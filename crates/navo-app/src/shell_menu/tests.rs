use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use navo_core::Location;
use navo_core::shell_menu::{ItemId, ShellMenu, Submenu};
use navo_shell::{MenuError, MenuPaths, WorkerHealth};
use navo_ui::window_view::{MenuTarget, Reply, ScreenSpot};

use super::direct::{PROPERTIES_VERB, PropertiesDispatch, PropertiesService};
use super::{ShellService, ShellSession, provider, provider_with, shell_form, started};

fn answer<T>(reply: &Reply<T>) -> Result<T, String> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(answer) = reply() {
            return answer;
        }
        assert!(Instant::now() < deadline, "the shell never answered");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_file_outside_the_local_disk_gets_an_empty_menu_without_the_shell() {
    let provider = started().expect("the menu service starts");
    let remote = Location::new("fake://home/a.txt").unwrap();
    let target = MenuTarget::Items(vec![remote]);
    let session = answer(&provider.open(&target, false)).expect("an empty menu");
    assert_eq!(*session.menu(), ShellMenu::default());
    let error = answer(&session.classic(ScreenSpot::default())).unwrap_err();
    assert_eq!(error, "the Windows menu works only on local files");
}

#[test]
fn the_classic_menu_of_a_file_outside_the_local_disk_is_refused() {
    let provider = started().expect("the menu service starts");
    let remote = Location::new("fake://home/a.txt").unwrap();
    let target = MenuTarget::Items(vec![remote]);
    let error = answer(&provider.classic_for(&target, false, ScreenSpot::default())).unwrap_err();
    assert_eq!(error, "the Windows menu works only on local files");
}

#[test]
fn a_folder_outside_the_local_disk_gets_an_empty_background_menu() {
    let provider = started().expect("the menu service starts");
    let remote = Location::new("fake://home").unwrap();
    let target = MenuTarget::Background(remote);
    let session = answer(&provider.open(&target, false)).expect("an empty menu");
    assert_eq!(*session.menu(), ShellMenu::default());
}

#[test]
fn the_shell_gets_a_drive_path_without_the_verbatim_prefix() {
    let path = std::path::PathBuf::from(r"\\?\C:\test\project");
    assert_eq!(shell_form(path), Ok(r"C:\test\project".into()));
}

#[test]
fn the_shell_gets_a_share_path_without_the_verbatim_prefix() {
    let path = std::path::PathBuf::from(r"\\?\UNC\server\share\a.txt");
    assert_eq!(shell_form(path), Ok(r"\\server\share\a.txt".into()));
}

#[test]
fn a_plain_path_reaches_the_shell_unchanged() {
    let path = std::path::PathBuf::from("/home/admin/notes.txt");
    assert_eq!(shell_form(path.clone()), Ok(path));
}

#[test]
fn a_path_past_the_shell_limit_is_refused() {
    let long = format!(r"\\?\C:\{}", "a".repeat(300));
    let error = shell_form(std::path::PathBuf::from(long)).unwrap_err();
    assert_eq!(
        error,
        "the Windows menu cannot open paths longer than 259 characters"
    );
}

const RENAMED: &str = "the Windows menu cannot open names that Windows would change: \
     a trailing dot or space, or a device name such as NUL";

fn refused(text: &str) -> String {
    shell_form(std::path::PathBuf::from(text)).unwrap_err()
}

#[test]
fn a_name_ending_in_a_dot_is_refused() {
    assert_eq!(refused(r"\\?\C:\work\foo.\a.txt"), RENAMED);
}

#[test]
fn a_name_ending_in_a_space_is_refused() {
    assert_eq!(refused(r"\\?\C:\work\foo "), RENAMED);
}

#[test]
fn a_device_name_with_an_extension_is_refused() {
    assert_eq!(refused(r"\\?\C:\work\nul.txt"), RENAMED);
}

#[test]
fn a_numbered_device_name_is_refused_in_any_case() {
    assert_eq!(refused(r"\\?\C:\work\COM1"), RENAMED);
    assert_eq!(refused(r"\\?\C:\work\lpt9.log"), RENAMED);
}

#[test]
fn a_device_name_inside_a_share_path_is_refused() {
    assert_eq!(refused(r"\\?\UNC\server\share\aux\a.txt"), RENAMED);
}

#[test]
fn a_name_that_only_starts_like_a_device_reaches_the_shell() {
    let path = std::path::PathBuf::from(r"\\?\C:\work\console.txt");
    assert_eq!(shell_form(path), Ok(r"C:\work\console.txt".into()));
}

#[cfg(unix)]
mod raw_bytes {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::path::PathBuf;

    use super::{RENAMED, shell_form};

    fn raw(bytes: &[u8]) -> PathBuf {
        PathBuf::from(OsStr::from_bytes(bytes))
    }

    #[test]
    fn a_share_path_that_is_not_utf8_loses_the_verbatim_prefix() {
        let path = raw(b"\\\\?\\UNC\\server\\share\\menu\xe9.txt");
        assert_eq!(
            shell_form(path),
            Ok(raw(b"\\\\server\\share\\menu\xe9.txt"))
        );
    }

    #[test]
    fn a_drive_path_that_is_not_utf8_loses_the_verbatim_prefix() {
        let path = raw(b"\\\\?\\C:\\x\xff\\a.txt");
        assert_eq!(shell_form(path), Ok(raw(b"C:\\x\xff\\a.txt")));
    }

    #[test]
    fn a_name_that_is_not_utf8_and_ends_in_a_dot_is_refused() {
        let path = raw(b"\\\\?\\C:\\x\xff.\\a.txt");
        assert_eq!(shell_form(path).unwrap_err(), RENAMED);
    }
}

#[cfg(windows)]
mod wide {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::path::PathBuf;

    use super::{RENAMED, shell_form};

    fn wide(text: &str, odd: u16, tail: &str) -> PathBuf {
        let mut units: Vec<u16> = text.encode_utf16().collect();
        units.push(odd);
        units.extend(tail.encode_utf16());
        PathBuf::from(OsString::from_wide(&units))
    }

    #[test]
    fn a_share_path_with_a_lone_surrogate_loses_the_verbatim_prefix() {
        let path = wide(r"\\?\UNC\server\share\a", 0xD800, ".txt");
        let plain = wide(r"\\server\share\a", 0xD800, ".txt");
        assert_eq!(shell_form(path), Ok(plain));
    }

    #[test]
    fn a_name_with_a_lone_surrogate_and_a_trailing_space_is_refused() {
        let path = wide(r"\\?\C:\a", 0xD800, " ");
        assert_eq!(shell_form(path).unwrap_err(), RENAMED);
    }
}

#[cfg(not(windows))]
#[test]
fn without_windows_there_is_no_shell_menu_provider() {
    assert!(provider().is_none());
}

#[cfg(windows)]
#[test]
fn a_local_folder_opens_a_windows_menu() {
    let folder = std::env::temp_dir().join("navo-shell-path");
    std::fs::create_dir_all(&folder).expect("temp folder");
    let location = Location::new(folder.to_str().expect("utf-8")).expect("location");
    let provider = provider().expect("the menu service starts");
    let target = MenuTarget::Items(vec![location]);
    let session = answer(&provider.open(&target, true)).expect("a Windows menu");
    assert!(!session.menu().items.is_empty(), "no Windows items");
}

#[test]
fn direct_properties_dispatches_verb_path_and_hwnd_off_thread() {
    let seen = Arc::new(Mutex::new(Vec::<PropertiesDispatch>::new()));
    let spy = seen.clone();
    let (entered_tx, entered_rx) = std::sync::mpsc::sync_channel::<()>(1);
    let (release_tx, release_rx) = std::sync::mpsc::sync_channel::<()>(0);
    let release_rx = Mutex::new(release_rx);
    let service = PropertiesService::with_dispatch(Arc::new(move |dispatch| {
        let _ = entered_tx.send(());
        let _ = release_rx.lock().unwrap().recv();
        spy.lock().unwrap().push(dispatch);
        Ok(())
    }));

    let local = Location::local(navo_core::ProviderPath::from_text(
        std::env::temp_dir().to_str().expect("utf-8 temp dir"),
    ))
    .expect("local location");
    let reply = service.open_properties(&local, Some(0x1234));
    entered_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("worker entered dispatch");
    assert!(
        reply().is_none(),
        "open_properties must return non-blocking while worker is held"
    );
    release_tx.send(()).expect("release worker");
    answer(&reply).expect("dispatch ok");

    let expected_path = shell_form(navo_fs::os_path(&local).expect("os path")).expect("shell form");
    assert_eq!(
        *seen.lock().unwrap(),
        [PropertiesDispatch {
            verb: PROPERTIES_VERB,
            path: expected_path,
            hwnd: Some(0x1234),
        }]
    );
}

#[test]
fn direct_properties_refuses_non_local_and_unsafe_paths_without_dispatch() {
    let seen = Arc::new(Mutex::new(Vec::<PropertiesDispatch>::new()));
    let spy = seen.clone();
    let service = PropertiesService::with_dispatch(Arc::new(move |dispatch| {
        spy.lock().unwrap().push(dispatch);
        Ok(())
    }));

    let remote = Location::new("fake://home/a.txt").expect("remote");
    let err = answer(&service.open_properties(&remote, None)).unwrap_err();
    assert_eq!(err, "the Windows menu works only on local files");

    let sftp = Location::with_provider(
        navo_fs::remote::provider_id(),
        navo_core::ProviderPath::from_text("/srv/a.txt"),
    )
    .expect("sftp");
    let err = answer(&service.open_properties(&sftp, None)).unwrap_err();
    assert_eq!(err, "the Windows menu works only on local files");

    let nul = Location::local(navo_core::ProviderPath::from_text("/tmp/nul.txt")).expect("nul");
    let err = answer(&service.open_properties(&nul, None)).unwrap_err();
    assert_eq!(err, RENAMED);

    let long_name = format!("/tmp/{}", "x".repeat(300));
    let long = Location::local(navo_core::ProviderPath::from_text(&long_name)).expect("long");
    let err = answer(&service.open_properties(&long, None)).unwrap_err();
    assert_eq!(
        err,
        "the Windows menu cannot open paths longer than 259 characters"
    );

    assert!(
        seen.lock().unwrap().is_empty(),
        "refused paths must never reach ShellExecuteExW dispatch"
    );
}

#[test]
fn direct_properties_surfaces_dispatcher_errors() {
    let service = PropertiesService::with_dispatch(Arc::new(|_| Err("Access is denied.".into())));
    let local = Location::local(navo_core::ProviderPath::from_text(
        std::env::temp_dir().to_str().expect("utf-8 temp dir"),
    ))
    .expect("local location");
    let err = answer(&service.open_properties(&local, Some(7))).unwrap_err();
    assert_eq!(err, "Access is denied.");
}

type FillLog = Rc<RefCell<Vec<(u64, Vec<usize>)>>>;
type InvokeLog = Rc<RefCell<Vec<(u64, ItemId)>>>;

struct FakeSession {
    worker_id: u64,
    retired: Rc<Cell<bool>>,
    menu: ShellMenu,
    fills: FillLog,
    prefills: FillLog,
    invokes: InvokeLog,
    classics: Rc<RefCell<Vec<u64>>>,
    pending_forever: bool,
}

impl ShellSession for FakeSession {
    fn menu(&self) -> &ShellMenu {
        &self.menu
    }

    fn worker_id(&self) -> u64 {
        self.worker_id
    }

    fn is_retired(&self) -> bool {
        self.retired.get()
    }

    fn fill(&self, path: &[usize]) -> Reply<Submenu> {
        self.fills
            .borrow_mut()
            .push((self.worker_id, path.to_vec()));
        if self.pending_forever {
            Box::new(|| None)
        } else {
            Box::new(|| Some(Ok(Submenu::Filled(Vec::new()))))
        }
    }

    fn prefill(&self, path: &[usize]) -> Reply<Submenu> {
        self.prefills
            .borrow_mut()
            .push((self.worker_id, path.to_vec()));
        if self.pending_forever {
            Box::new(|| None)
        } else {
            Box::new(|| Some(Ok(Submenu::Filled(Vec::new()))))
        }
    }

    fn invoke(&self, id: &ItemId, _: ScreenSpot) -> Reply<()> {
        self.invokes.borrow_mut().push((self.worker_id, id.clone()));
        if self.pending_forever {
            Box::new(|| None)
        } else {
            Box::new(|| Some(Ok(())))
        }
    }

    fn classic(&self, _: ScreenSpot) -> Reply<()> {
        self.classics.borrow_mut().push(self.worker_id);
        if self.pending_forever {
            Box::new(|| None)
        } else {
            Box::new(|| Some(Ok(())))
        }
    }
}

type FakeOpenSlot = Rc<RefCell<Option<Result<FakeSession, String>>>>;

struct FakeService {
    current_worker: Cell<u64>,
    replaced: Cell<u64>,
    open_slots: RefCell<Vec<FakeOpenSlot>>,
    fills: FillLog,
    prefills: FillLog,
    invokes: InvokeLog,
    classics: Rc<RefCell<Vec<u64>>>,
}

impl FakeService {
    fn new(worker_id: u64) -> Rc<Self> {
        Rc::new(Self {
            current_worker: Cell::new(worker_id),
            replaced: Cell::new(0),
            open_slots: RefCell::new(Vec::new()),
            fills: Rc::default(),
            prefills: Rc::default(),
            invokes: Rc::default(),
            classics: Rc::default(),
        })
    }

    fn make_session(
        &self,
        worker_id: u64,
        retired: Rc<Cell<bool>>,
        pending_forever: bool,
    ) -> FakeSession {
        FakeSession {
            worker_id,
            retired,
            menu: ShellMenu::default(),
            fills: Rc::clone(&self.fills),
            prefills: Rc::clone(&self.prefills),
            invokes: Rc::clone(&self.invokes),
            classics: Rc::clone(&self.classics),
            pending_forever,
        }
    }

    fn replace_worker(&self, next_worker: u64) {
        self.current_worker.set(next_worker);
        self.replaced.set(self.replaced.get() + 1);
    }
}

impl ShellService for FakeService {
    type Session = FakeSession;

    fn open_paths(&self, _: MenuPaths, _: bool) -> Reply<Self::Session> {
        let slot: FakeOpenSlot = Rc::new(RefCell::new(None));
        self.open_slots.borrow_mut().push(Rc::clone(&slot));
        Box::new(move || slot.borrow_mut().take())
    }

    fn classic_for(&self, _: MenuPaths, _: bool, _: ScreenSpot) -> Reply<()> {
        Box::new(|| Some(Ok(())))
    }

    fn health(&self) -> WorkerHealth {
        WorkerHealth {
            replaced: self.replaced.get(),
            can_read_ahead: self.replaced.get() == 0,
        }
    }

    fn current_worker_id(&self) -> u64 {
        self.current_worker.get()
    }
}

fn local_target() -> MenuTarget {
    let local = Location::local(navo_core::ProviderPath::from_text(
        std::env::temp_dir().to_str().expect("utf-8 temp dir"),
    ))
    .expect("local location");
    MenuTarget::Items(vec![local])
}

#[test]
fn adapter_rejects_late_open_reply_from_replaced_or_retired_worker() {
    let service = FakeService::new(1);
    let provider = provider_with(Rc::clone(&service));
    let target = local_target();
    let stopped = MenuError::Stopped.to_string();

    // Case 1: worker 1 is replaced by worker 2 while open is still pending.
    let pending = provider.open(&target, false);
    assert!(pending().is_none());
    service.replace_worker(2);
    *service.open_slots.borrow()[0].borrow_mut() = Some(Ok(service.make_session(
        1,
        Rc::new(Cell::new(false)),
        false,
    )));
    let err = pending().expect("settled").err().expect("must fail");
    assert_eq!(err, stopped);

    // Case 2: session reports retired even if worker ID matches.
    let pending_retired = provider.open(&target, false);
    *service.open_slots.borrow()[1].borrow_mut() =
        Some(Ok(service.make_session(2, Rc::new(Cell::new(true)), false)));
    let err = pending_retired()
        .expect("settled")
        .err()
        .expect("must fail");
    assert_eq!(err, stopped);
}

#[test]
fn adapter_rejects_fills_and_invocations_on_replaced_sessions_while_successor_works() {
    let service = FakeService::new(1);
    let provider = provider_with(Rc::clone(&service));
    let target = local_target();
    let stopped = MenuError::Stopped.to_string();
    let cmd = ItemId::Shell {
        command: 42,
        verb: Some("open".to_owned()),
    };

    // Open session on worker 1 with in-flight replies that never complete on their own.
    let open1 = provider.open(&target, false);
    let w1_retired = Rc::new(Cell::new(false));
    *service.open_slots.borrow()[0].borrow_mut() =
        Some(Ok(service.make_session(1, Rc::clone(&w1_retired), true)));
    let session1 = open1().expect("ready").expect("session 1");

    // Start in-flight fill/prefill/invoke before replacement.
    let inflight_fill = session1.fill(&[0]);
    let inflight_prefill = session1.prefill(&[1]);
    let inflight_invoke = session1.invoke(&cmd, ScreenSpot::default());
    assert!(inflight_fill().is_none());
    assert!(inflight_prefill().is_none());
    assert!(inflight_invoke().is_none());

    // Replace worker 1 with worker 2 and retire worker 1.
    w1_retired.set(true);
    service.replace_worker(2);

    // All in-flight replies from worker 1 settle immediately as Stopped.
    assert_eq!(inflight_fill(), Some(Err(stopped.clone())));
    assert_eq!(inflight_prefill(), Some(Err(stopped.clone())));
    assert_eq!(inflight_invoke(), Some(Err(stopped.clone())));

    // Any new fill, prefill, invoke, or classic call on stale session1 is rejected without
    // forwarding to the inner session.
    let fills_before = service.fills.borrow().len();
    let prefills_before = service.prefills.borrow().len();
    let invokes_before = service.invokes.borrow().len();
    let classics_before = service.classics.borrow().len();

    assert_eq!(session1.fill(&[2])(), Some(Err(stopped.clone())));
    assert_eq!(session1.prefill(&[3])(), Some(Err(stopped.clone())));
    assert_eq!(
        session1.invoke(&cmd, ScreenSpot::default())(),
        Some(Err(stopped.clone()))
    );
    assert_eq!(
        session1.classic(ScreenSpot::default())(),
        Some(Err(stopped))
    );
    assert_eq!(service.fills.borrow().len(), fills_before);
    assert_eq!(service.prefills.borrow().len(), prefills_before);
    assert_eq!(service.invokes.borrow().len(), invokes_before);
    assert_eq!(service.classics.borrow().len(), classics_before);

    // Fresh session on worker 2 continues to work cleanly.
    let open2 = provider.open(&target, false);
    *service.open_slots.borrow()[1].borrow_mut() = Some(Ok(service.make_session(
        2,
        Rc::new(Cell::new(false)),
        false,
    )));
    let session2 = open2().expect("ready").expect("session 2");
    assert_eq!(session2.fill(&[4])(), Some(Ok(Submenu::Filled(Vec::new()))));
    assert_eq!(
        session2.prefill(&[5])(),
        Some(Ok(Submenu::Filled(Vec::new())))
    );
    assert_eq!(session2.invoke(&cmd, ScreenSpot::default())(), Some(Ok(())));
    assert_eq!(service.invokes.borrow().last(), Some(&(2, cmd)));
}
