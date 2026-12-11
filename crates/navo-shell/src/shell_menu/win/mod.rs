mod icon;
mod invoke;
mod loaded;
mod read;
mod selection;
mod sta;
mod worker;

use navo_core::shell_menu::Submenu;
use windows::Win32::Foundation::HWND;

use super::fill::{FillAsk, Fills};
use super::identity::SessionId;
use super::pool::{Link, Pool};
use super::{
    InvokeOptions, MenuError, MenuSession, MenuSource, Pending, ScreenPoint, WindowHandle,
    WorkerHealth,
};
use worker::Request;

fn shell_error(context: &'static str) -> impl Fn(windows::core::Error) -> MenuError {
    move |error| MenuError::Shell {
        context,
        message: error.message(),
    }
}

fn hwnd_of(handle: WindowHandle) -> HWND {
    HWND(handle.0 as *mut _)
}

pub(super) struct Service {
    pool: Pool<Request>,
}

impl Service {
    pub(super) fn start() -> Result<Self, MenuError> {
        Pool::start(worker::spawn, || Request::Shutdown).map(|pool| Self { pool })
    }

    pub(super) fn health(&self) -> WorkerHealth {
        self.pool.health()
    }

    pub(super) fn current_worker_id(&self) -> u64 {
        self.pool.current_worker_id().get()
    }

    pub(super) fn classic_for(
        &self,
        source: MenuSource,
        hwnd: WindowHandle,
        point: ScreenPoint,
    ) -> Pending<Option<u32>> {
        let link = self.pool.live_link();
        let worker = link.worker_id();
        link.ask(|reply| Request::ClassicFor {
            worker,
            source,
            hwnd,
            point,
            reply,
        })
    }

    pub(super) fn open(&self, source: MenuSource) -> Pending<MenuSession> {
        let link = self.pool.live_link();
        let worker = link.worker_id();
        let (reply, cancel, pending) = Pending::cancellable();
        let request = Request::Open {
            worker,
            source,
            reply,
            cancel,
        };
        if link.post(request) {
            pending
        } else {
            Pending::ready(Err(MenuError::Stopped))
        }
    }
}

pub(super) struct SessionHandle {
    id: SessionId,
    link: Link<Request>,
    fills: Fills,
}

impl SessionHandle {
    pub(super) fn worker_id(&self) -> u64 {
        self.link.worker_id().get()
    }

    pub(super) fn session_id(&self) -> u64 {
        self.id.get()
    }

    pub(super) fn is_retired(&self) -> bool {
        self.link.is_retired()
    }

    pub(super) fn fill(&self, path: Vec<usize>) -> Pending<Submenu> {
        if self.link.is_retired() {
            return Pending::ready(Err(MenuError::Stopped));
        }
        let mut failed_promote = None;
        let pending = self.fills.ask(path, |ask| {
            let promoted = match &ask {
                FillAsk::Promote(target) => Some(target.clone()),
                FillAsk::Now(..) | FillAsk::Later(..) => None,
            };
            if !self.send_fill(ask) {
                failed_promote = promoted;
            }
        });
        if let Some(target) = failed_promote {
            self.fills.fail(&target, MenuError::Stopped);
        }
        pending
    }

    pub(super) fn prefill(&self, path: Vec<usize>) -> Pending<Submenu> {
        if self.link.is_retired() {
            return Pending::ready(Err(MenuError::Stopped));
        }
        self.fills.prefill(path, |ask| {
            let _ = self.send_fill(ask);
        })
    }

    fn send_fill(&self, ask: FillAsk) -> bool {
        let worker = self.link.worker_id();
        let session = self.id;
        self.link.post(match ask {
            FillAsk::Now(path, reply) => Request::Fill {
                worker,
                session,
                path,
                reply,
            },
            FillAsk::Later(path, reply) => Request::Prefill {
                worker,
                session,
                path,
                reply,
            },
            FillAsk::Promote(path) => Request::Promote {
                worker,
                session,
                path,
            },
        })
    }

    pub(super) fn invoke(
        &self,
        command: u32,
        verb: Option<String>,
        options: InvokeOptions,
    ) -> Pending<()> {
        let worker = self.link.worker_id();
        let session = self.id;
        self.link.ask(|reply| Request::Invoke {
            worker,
            session,
            command,
            verb,
            options,
            reply,
        })
    }

    pub(super) fn classic(&self, hwnd: WindowHandle, point: ScreenPoint) -> Pending<Option<u32>> {
        let worker = self.link.worker_id();
        let session = self.id;
        self.link.ask(|reply| Request::Classic {
            worker,
            session,
            hwnd,
            point,
            reply,
        })
    }
}

impl Drop for SessionHandle {
    fn drop(&mut self) {
        let _ = self.link.send(Request::Close {
            worker: self.link.worker_id(),
            session: self.id,
        });
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::{InvokeOptions, Link, MenuError, Request};
    use crate::shell_menu::identity::{SessionId, WorkerId};

    #[test]
    fn a_retired_link_answers_stopped_without_sending() {
        let (sender, receiver) = mpsc::channel();
        let worker = WorkerId::next();
        let link = Link::new(worker, sender, 0, |_| true);
        link.retire();
        let pending = link.ask(|reply| Request::Invoke {
            worker,
            session: SessionId::raw(1),
            command: 1,
            verb: None,
            options: InvokeOptions::default(),
            reply,
        });
        assert_eq!(pending.wait(), Err(MenuError::Stopped));
        assert!(receiver.try_recv().is_err());
    }
}
