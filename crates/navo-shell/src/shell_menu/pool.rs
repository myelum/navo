use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Instant;

use super::identity::WorkerId;
use super::pending::{Pending, Reply};
use super::replaced::Replaced;
use super::station::Health;
use super::{MenuError, WorkerHealth};

/// Cloneable handle for posting requests to one specific STA worker thread.
///
/// Permanently bound to a monotonic `WorkerId` and retirement flag so requests from a retired
/// worker fail closed with `MenuError::Stopped` and never route to a replacement worker.
pub(super) struct Link<R> {
    worker: WorkerId,
    sender: Sender<R>,
    window: isize,
    wake: fn(isize) -> bool,
    retired: Arc<AtomicBool>,
    health: Health,
}

impl<R> Clone for Link<R> {
    fn clone(&self) -> Self {
        Self {
            worker: self.worker,
            sender: self.sender.clone(),
            window: self.window,
            wake: self.wake,
            retired: Arc::clone(&self.retired),
            health: self.health.clone(),
        }
    }
}

impl<R> Link<R> {
    pub(super) fn new(
        worker: WorkerId,
        sender: Sender<R>,
        window: isize,
        wake: fn(isize) -> bool,
    ) -> Self {
        Self {
            worker,
            sender,
            window,
            wake,
            retired: Arc::default(),
            health: Health::default(),
        }
    }

    pub(super) fn worker_id(&self) -> WorkerId {
        self.worker
    }

    pub(super) fn health(&self) -> &Health {
        &self.health
    }

    pub(super) fn is_retired(&self) -> bool {
        self.retired.load(Ordering::Acquire)
    }

    pub(super) fn retire(&self) {
        self.retired.store(true, Ordering::Release);
    }

    pub(super) fn send(&self, request: R) -> bool {
        self.sender.send(request).is_ok() && (self.wake)(self.window)
    }

    pub(super) fn post(&self, request: R) -> bool {
        if self.is_retired() {
            return false;
        }
        self.health.note_waiting(Instant::now());
        self.send(request)
    }

    pub(super) fn ask<T: Send + 'static>(&self, make: impl FnOnce(Reply<T>) -> R) -> Pending<T> {
        let (reply, pending) = Pending::channel();
        if self.post(make(reply)) {
            pending
        } else {
            Pending::ready(Err(MenuError::Stopped))
        }
    }
}

pub(super) struct WorkerSlot<R> {
    pub(super) link: Link<R>,
    pub(super) thread: JoinHandle<()>,
}

impl<R> WorkerSlot<R> {
    fn is_hung(&self, now: Instant) -> bool {
        self.link.health.is_hung(now)
    }
}

struct PoolState<R> {
    current: WorkerSlot<R>,
    replaced: Replaced,
}

/// Supervises the active shell-menu worker, replacing hung threads with monotonic `WorkerId`s.
pub(super) struct Pool<R> {
    state: Mutex<PoolState<R>>,
    spawn: Box<dyn Fn() -> Result<WorkerSlot<R>, MenuError> + Send + Sync>,
    shutdown: fn() -> R,
}

impl<R> Pool<R> {
    pub(super) fn start(
        spawn: impl Fn() -> Result<WorkerSlot<R>, MenuError> + Send + Sync + 'static,
        shutdown: fn() -> R,
    ) -> Result<Self, MenuError> {
        let current = spawn()?;
        Ok(Self {
            state: Mutex::new(PoolState {
                current,
                replaced: Replaced::default(),
            }),
            spawn: Box::new(spawn),
            shutdown,
        })
    }

    fn state(&self) -> MutexGuard<'_, PoolState<R>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[cfg(any(windows, test))]
    pub(super) fn live_link(&self) -> Link<R> {
        self.live_link_at(Instant::now())
    }

    pub(super) fn live_link_at(&self, now: Instant) -> Link<R> {
        let mut state = self.state();
        if state.current.is_hung(now)
            && let Ok(fresh) = (self.spawn)()
        {
            let stale = std::mem::replace(&mut state.current, fresh);
            stale.link.retire();
            let _ = stale.link.send((self.shutdown)());
            state.replaced.add(stale.thread);
        }
        state.current.link.clone()
    }

    pub(super) fn current_worker_id(&self) -> WorkerId {
        self.state().current.link.worker_id()
    }

    pub(super) fn health(&self) -> WorkerHealth {
        self.state().replaced.health()
    }
}

impl<R> Drop for Pool<R> {
    fn drop(&mut self) {
        let state = self.state();
        state.current.link.retire();
        let _ = state.current.link.send((self.shutdown)());
    }
}

#[cfg(test)]
mod tests;
