use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use navo_core::shell_menu::Submenu;
use windows::Win32::Foundation::HWND;

use super::SessionHandle;
use super::invoke::{self, Target};
use super::loaded::LoadedMenu;
use super::sta::{self, Ole, Window};
use crate::shell_menu::fill::{self, Background, FillReply, Fills};
use crate::shell_menu::identity::{SessionId, WorkerId};
use crate::shell_menu::idle::{Idle, Prefill};
use crate::shell_menu::pending::{Cancel, Reply, answer_unless_cancelled};
use crate::shell_menu::pool::{Link, WorkerSlot};
use crate::shell_menu::station::{self, Station};
use crate::shell_menu::{
    InvokeOptions, MenuError, MenuSession, MenuSource, ScreenPoint, WindowHandle,
};

pub(super) enum Request {
    Open {
        worker: WorkerId,
        source: MenuSource,
        reply: Reply<MenuSession>,
        cancel: Cancel,
    },
    Fill {
        worker: WorkerId,
        session: SessionId,
        path: Vec<usize>,
        reply: FillReply,
    },
    Prefill {
        worker: WorkerId,
        session: SessionId,
        path: Vec<usize>,
        reply: FillReply,
    },
    Promote {
        worker: WorkerId,
        session: SessionId,
        path: Vec<usize>,
    },
    Invoke {
        worker: WorkerId,
        session: SessionId,
        command: u32,
        verb: Option<String>,
        options: InvokeOptions,
        reply: Reply<()>,
    },
    Classic {
        worker: WorkerId,
        session: SessionId,
        hwnd: WindowHandle,
        point: ScreenPoint,
        reply: Reply<Option<u32>>,
    },
    ClassicFor {
        worker: WorkerId,
        source: MenuSource,
        hwnd: WindowHandle,
        point: ScreenPoint,
        reply: Reply<Option<u32>>,
    },
    Close {
        worker: WorkerId,
        session: SessionId,
    },
    Shutdown,
}

impl Request {
    fn can_hang(&self) -> bool {
        !matches!(
            self,
            Self::Invoke { .. } | Self::Classic { .. } | Self::ClassicFor { .. }
        )
    }
}

pub(super) fn spawn() -> Result<WorkerSlot<Request>, MenuError> {
    let (sender, receiver) = mpsc::channel();
    let (ready_sender, ready) = mpsc::channel();
    let worker_id = WorkerId::next();
    let thread = std::thread::Builder::new()
        .name("shell-menu".to_owned())
        .spawn(move || run(worker_id, &receiver, sender, &ready_sender))
        .map_err(|error| MenuError::Shell {
            context: "starting the shell menu thread",
            message: error.to_string(),
        })?;
    let link = ready.recv().unwrap_or(Err(MenuError::Stopped))?;
    Ok(WorkerSlot { link, thread })
}

fn run(
    worker_id: WorkerId,
    receiver: &Receiver<Request>,
    sender: Sender<Request>,
    ready: &Sender<Result<Link<Request>, MenuError>>,
) {
    let started = Ole::init().and_then(|ole| Window::message_only().map(|window| (ole, window)));
    let (_ole, window) = match started {
        Ok(started) => started,
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    let link = Link::new(worker_id, sender, window.hwnd().0 as isize, sta::wake);
    let health = link.health().clone();
    let _ = ready.send(Ok(link.clone()));
    let mut worker = Worker {
        link,
        sessions: HashMap::new(),
        background: Vec::new(),
        idle: Idle::default(),
    };
    station::serve(&mut worker, receiver, &health);
    // Destroy COM menus and message window on this STA thread strictly before OleUninitialize.
    drop(worker);
    drop(window);
}

struct Worker {
    link: Link<Request>,
    sessions: HashMap<SessionId, LoadedMenu>,
    background: Vec<Background>,
    idle: Idle,
}

impl Station for Worker {
    type Request = Request;

    fn can_hang(request: &Request) -> bool {
        request.can_hang()
    }

    fn handle(&mut self, request: Request) -> bool {
        self.serve_request(request)
    }

    fn settle_fills(&mut self) -> Option<Duration> {
        if self.is_retired() {
            self.background.clear();
            return None;
        }
        let sessions = &mut self.sessions;
        fill::settle(
            &mut self.background,
            Instant::now(),
            |session, path| match sessions.get_mut(&session) {
                Some(menu) => menu.poll_fill(path),
                None => Some(Err(MenuError::Closed)),
            },
        )
    }

    fn pump(&mut self, timeout: Option<Duration>) -> bool {
        match timeout {
            Some(timeout) => {
                sta::pump_until(Instant::now() + timeout);
                true
            }
            None => sta::wait_message(),
        }
    }

    fn run_idle(&mut self) -> bool {
        if self.is_retired() {
            self.idle.clear();
            return false;
        }
        while let Some(prefill) = self.idle.next() {
            if !self.sessions.contains_key(&prefill.session) {
                prefill.reply.send(Err(MenuError::Closed));
                continue;
            }
            self.run_prefill(prefill);
            return true;
        }
        false
    }
}

impl Worker {
    fn worker_id(&self) -> WorkerId {
        self.link.worker_id()
    }

    fn is_retired(&self) -> bool {
        self.link.is_retired()
    }

    fn validate(&self, worker: WorkerId) -> Result<(), MenuError> {
        if self.is_retired() || worker != self.worker_id() {
            return Err(MenuError::Stopped);
        }
        Ok(())
    }

    fn run_prefill(&mut self, prefill: Prefill) {
        self.fill(
            self.worker_id(),
            prefill.session,
            prefill.path,
            prefill.reply,
        );
    }

    fn queue_prefill(
        &mut self,
        worker: WorkerId,
        session: SessionId,
        path: Vec<usize>,
        reply: FillReply,
    ) {
        if let Err(error) = self.validate(worker) {
            reply.send(Err(error));
            return;
        }
        if !self.sessions.contains_key(&session) {
            reply.send(Err(MenuError::Closed));
            return;
        }
        self.idle.prefill(Prefill {
            session,
            path,
            reply,
        });
    }

    fn promote_prefill(&mut self, worker: WorkerId, session: SessionId, path: &[usize]) {
        if self.is_retired() {
            self.idle.clear();
            return;
        }
        if worker != self.worker_id() {
            return;
        }
        if !self.sessions.contains_key(&session) {
            self.idle.close(session);
            return;
        }
        if let Some(prefill) = self.idle.promote(session, path) {
            self.run_prefill(prefill);
        }
    }

    fn serve_request(&mut self, request: Request) -> bool {
        match request {
            Request::Open {
                worker,
                source,
                reply,
                cancel,
            } => {
                if let Err(error) = self.validate(worker) {
                    let _ = reply.send(Err(error));
                } else {
                    answer_unless_cancelled(&cancel, &reply, || self.open(&source));
                }
            }
            Request::Fill {
                worker,
                session,
                path,
                reply,
            } => self.fill(worker, session, path, reply),
            Request::Prefill {
                worker,
                session,
                path,
                reply,
            } => self.queue_prefill(worker, session, path, reply),
            Request::Promote {
                worker,
                session,
                path,
            } => self.promote_prefill(worker, session, &path),
            Request::Close { worker, session } => {
                if worker == self.worker_id() {
                    self.sessions.remove(&session);
                    self.idle.close(session);
                    fill::close(&mut self.background, session);
                }
            }
            Request::Shutdown => {
                self.idle.clear();
                self.background.clear();
                self.sessions.clear();
                return false;
            }
            request => self.serve_command(request),
        }
        true
    }

    fn serve_command(&mut self, request: Request) {
        match request {
            Request::Invoke {
                worker,
                session,
                command,
                verb,
                options,
                reply,
            } => {
                let target = Target {
                    command,
                    verb: verb.as_deref(),
                };
                let _ = reply.send(self.invoke(worker, session, &target, options));
            }
            Request::Classic {
                worker,
                session,
                hwnd,
                point,
                reply,
            } => {
                let result = self
                    .session(worker, session)
                    .and_then(|menu| invoke::classic(menu, hwnd, point));
                let _ = reply.send(result);
            }
            Request::ClassicFor {
                worker,
                source,
                hwnd,
                point,
                reply,
            } => {
                let result = self
                    .validate(worker)
                    .and_then(|()| classic_for(&source, hwnd, point));
                let _ = reply.send(result);
            }
            _ => {}
        }
    }

    fn invoke(
        &mut self,
        worker: WorkerId,
        session: SessionId,
        target: &Target<'_>,
        options: InvokeOptions,
    ) -> Result<(), MenuError> {
        self.session(worker, session)
            .and_then(|menu| invoke::invoke(menu, target, options))
    }

    fn fill(&mut self, worker: WorkerId, session: SessionId, path: Vec<usize>, reply: FillReply) {
        match self
            .session(worker, session)
            .and_then(|menu| menu.fill(&path))
        {
            Ok(Submenu::Loading) => {
                let fill = Background::new(session, path, reply, Instant::now());
                self.background.push(fill);
            }
            result => reply.send(result),
        }
    }

    fn open(&mut self, source: &MenuSource) -> Result<MenuSession, MenuError> {
        let mut loaded = LoadedMenu::query(source, HWND::default())?;
        let menu = loaded.walk();
        let id = self.keep(loaded);
        Ok(MenuSession {
            menu,
            handle: SessionHandle {
                id,
                link: self.link.clone(),
                fills: Fills::default(),
            },
        })
    }

    fn keep(&mut self, loaded: LoadedMenu) -> SessionId {
        let id = SessionId::next();
        self.sessions.insert(id, loaded);
        id
    }

    fn session(&mut self, worker: WorkerId, id: SessionId) -> Result<&mut LoadedMenu, MenuError> {
        self.validate(worker)?;
        self.sessions.get_mut(&id).ok_or(MenuError::Closed)
    }
}

fn classic_for(
    source: &MenuSource,
    hwnd: WindowHandle,
    point: ScreenPoint,
) -> Result<Option<u32>, MenuError> {
    LoadedMenu::query(source, HWND::default()).and_then(|menu| invoke::classic(&menu, hwnd, point))
}
