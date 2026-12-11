use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use navo_core::shell_menu::Submenu;

use super::{Link, Pool, WorkerSlot};
use crate::shell_menu::fill::{self, Background, FillAsk, FillReply, Fills};
use crate::shell_menu::identity::{SessionId, WorkerId};
use crate::shell_menu::idle::{Idle, Prefill};
use crate::shell_menu::pending::Reply;
use crate::shell_menu::station::{self, HUNG_AFTER, Station};
use crate::shell_menu::{MenuError, Pending};

enum TestRequest {
    Open {
        worker: WorkerId,
        reply: Reply<TestHandle>,
    },
    Hang {
        entered: Sender<()>,
        release: Receiver<()>,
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
        reply: Reply<()>,
    },
    Close {
        worker: WorkerId,
        session: SessionId,
    },
    Shutdown,
}

static NEXT_WINDOW: AtomicIsize = AtomicIsize::new(1);
static WAKES: OnceLock<Mutex<HashMap<isize, SyncSender<()>>>> = OnceLock::new();

fn wakes() -> &'static Mutex<HashMap<isize, SyncSender<()>>> {
    WAKES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn wake_worker(window: isize) -> bool {
    if let Some(tx) = wakes().lock().unwrap().get(&window) {
        let _ = tx.try_send(());
    }
    true
}

#[derive(Default)]
struct Spy {
    invoked: Mutex<Vec<(WorkerId, SessionId, u32)>>,
    filled: Mutex<Vec<(WorkerId, SessionId, Vec<usize>)>>,
    exited: Mutex<Vec<SyncSender<WorkerId>>>,
}

struct TestHandle {
    id: SessionId,
    link: Link<TestRequest>,
    fills: Fills,
}

impl TestHandle {
    fn worker_id(&self) -> WorkerId {
        self.link.worker_id()
    }

    fn fill(&self, path: Vec<usize>) -> Pending<Submenu> {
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

    fn prefill(&self, path: Vec<usize>) -> Pending<Submenu> {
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
            FillAsk::Now(path, reply) => TestRequest::Fill {
                worker,
                session,
                path,
                reply,
            },
            FillAsk::Later(path, reply) => TestRequest::Prefill {
                worker,
                session,
                path,
                reply,
            },
            FillAsk::Promote(path) => TestRequest::Promote {
                worker,
                session,
                path,
            },
        })
    }

    fn invoke(&self, command: u32) -> Pending<()> {
        let worker = self.link.worker_id();
        let session = self.id;
        self.link.ask(|reply| TestRequest::Invoke {
            worker,
            session,
            command,
            reply,
        })
    }
}

impl Drop for TestHandle {
    fn drop(&mut self) {
        let _ = self.link.send(TestRequest::Close {
            worker: self.link.worker_id(),
            session: self.id,
        });
    }
}

struct FakeWorker {
    link: Link<TestRequest>,
    window: isize,
    wake: Receiver<()>,
    sessions: HashSet<SessionId>,
    background: Vec<Background>,
    idle: Idle,
    spy: Arc<Spy>,
}

impl Drop for FakeWorker {
    fn drop(&mut self) {
        wakes().lock().unwrap().remove(&self.window);
        let worker = self.link.worker_id();
        for tx in self.spy.exited.lock().unwrap().iter() {
            let _ = tx.try_send(worker);
        }
    }
}

impl FakeWorker {
    fn validate(&self, worker: WorkerId) -> Result<(), MenuError> {
        if self.link.is_retired() || worker != self.link.worker_id() {
            return Err(MenuError::Stopped);
        }
        Ok(())
    }

    fn check_session(&self, worker: WorkerId, session: SessionId) -> Result<(), MenuError> {
        self.validate(worker)?;
        if !self.sessions.contains(&session) {
            return Err(MenuError::Closed);
        }
        Ok(())
    }

    fn run_fill(
        &mut self,
        worker: WorkerId,
        session: SessionId,
        path: Vec<usize>,
        reply: FillReply,
    ) {
        match self.check_session(worker, session) {
            Ok(()) => {
                self.spy
                    .filled
                    .lock()
                    .unwrap()
                    .push((self.link.worker_id(), session, path));
                reply.send(Ok(Submenu::Filled(Vec::new())));
            }
            Err(error) => reply.send(Err(error)),
        }
    }
}

impl Station for FakeWorker {
    type Request = TestRequest;

    fn can_hang(request: &TestRequest) -> bool {
        !matches!(request, TestRequest::Invoke { .. })
    }

    fn handle(&mut self, request: TestRequest) -> bool {
        match request {
            TestRequest::Open { worker, reply } => {
                let result = self.validate(worker).map(|()| {
                    let id = SessionId::next();
                    self.sessions.insert(id);
                    TestHandle {
                        id,
                        link: self.link.clone(),
                        fills: Fills::default(),
                    }
                });
                let _ = reply.send(result);
            }
            TestRequest::Hang { entered, release } => {
                let _ = entered.send(());
                let _ = release.recv();
            }
            TestRequest::Fill {
                worker,
                session,
                path,
                reply,
            } => self.run_fill(worker, session, path, reply),
            TestRequest::Prefill {
                worker,
                session,
                path,
                reply,
            } => match self.check_session(worker, session) {
                Ok(()) => self.idle.prefill(Prefill {
                    session,
                    path,
                    reply,
                }),
                Err(error) => reply.send(Err(error)),
            },
            TestRequest::Promote {
                worker,
                session,
                path,
            } => {
                if self.link.is_retired() {
                    self.idle.clear();
                } else if worker != self.link.worker_id() {
                    // Foreign worker request: ignore without disturbing this worker's queue.
                } else if !self.sessions.contains(&session) {
                    self.idle.close(session);
                } else if let Some(prefill) = self.idle.promote(session, &path) {
                    self.run_fill(worker, prefill.session, prefill.path, prefill.reply);
                }
            }
            TestRequest::Invoke {
                worker,
                session,
                command,
                reply,
            } => {
                let result = self.check_session(worker, session).map(|()| {
                    self.spy.invoked.lock().unwrap().push((
                        self.link.worker_id(),
                        session,
                        command,
                    ));
                });
                let _ = reply.send(result);
            }
            TestRequest::Close { worker, session } => {
                if worker == self.link.worker_id() {
                    self.sessions.remove(&session);
                    self.idle.close(session);
                    fill::close(&mut self.background, session);
                }
            }
            TestRequest::Shutdown => {
                self.idle.clear();
                self.background.clear();
                self.sessions.clear();
                return false;
            }
        }
        true
    }

    fn settle_fills(&mut self) -> Option<Duration> {
        if self.link.is_retired() {
            self.background.clear();
            return None;
        }
        fill::settle(&mut self.background, Instant::now(), |_, _| None)
    }

    fn pump(&mut self, timeout: Option<Duration>) -> bool {
        match timeout {
            Some(Duration::ZERO) => true,
            Some(wait) => {
                let _ = self.wake.recv_timeout(wait);
                true
            }
            None => {
                let _ = self.wake.recv();
                true
            }
        }
    }

    fn run_idle(&mut self) -> bool {
        if self.link.is_retired() {
            self.idle.clear();
            return false;
        }
        while let Some(prefill) = self.idle.next() {
            if !self.sessions.contains(&prefill.session) {
                prefill.reply.send(Err(MenuError::Closed));
                continue;
            }
            self.run_fill(
                self.link.worker_id(),
                prefill.session,
                prefill.path,
                prefill.reply,
            );
            return true;
        }
        false
    }
}

fn spawn_fake(spy: Arc<Spy>) -> Result<WorkerSlot<TestRequest>, MenuError> {
    let (sender, receiver) = mpsc::channel();
    let window = NEXT_WINDOW.fetch_add(1, Ordering::Relaxed);
    let (wake_tx, wake_rx) = mpsc::sync_channel(1);
    wakes().lock().unwrap().insert(window, wake_tx);
    let link = Link::new(WorkerId::next(), sender, window, wake_worker);
    let worker_link = link.clone();
    let health = link.health().clone();
    let thread = std::thread::spawn(move || {
        let mut worker = FakeWorker {
            link: worker_link,
            window,
            wake: wake_rx,
            sessions: HashSet::new(),
            background: Vec::new(),
            idle: Idle::default(),
            spy,
        };
        station::serve(&mut worker, &receiver, &health);
    });
    Ok(WorkerSlot { link, thread })
}

#[test]
fn pool_and_recursive_session_handles_are_send_and_sync() {
    fn is_send_and_sync<T: Send + Sync>() {}
    is_send_and_sync::<Pool<TestRequest>>();
    is_send_and_sync::<TestHandle>();
}

#[test]
fn a_retired_link_answers_stopped_without_sending() {
    let (sender, receiver) = mpsc::channel();
    let link = Link::new(WorkerId::next(), sender, 0, |_| true);
    link.retire();
    let pending = link.ask(|reply| TestRequest::Invoke {
        worker: link.worker_id(),
        session: SessionId::raw(1),
        command: 1,
        reply,
    });
    assert_eq!(pending.wait(), Err(MenuError::Stopped));
    assert!(receiver.try_recv().is_err());
}

fn assert_predecessor_isolated(
    link2: &Link<TestRequest>,
    handle1: &TestHandle,
    (w1, s1, s2): (WorkerId, SessionId, SessionId),
    spy: &Spy,
) {
    assert_eq!(handle1.invoke(42).wait(), Err(MenuError::Stopped));
    assert_eq!(handle1.fill(vec![2]).wait(), Err(MenuError::Stopped));
    assert_eq!(handle1.prefill(vec![3]).wait(), Err(MenuError::Stopped));

    // Even a forged request carrying predecessor's worker_id sent straight to worker 2 is rejected.
    let forged_old_session = link2
        .ask(|reply| TestRequest::Invoke {
            worker: w1,
            session: s1,
            command: 77,
            reply,
        })
        .wait();
    assert_eq!(forged_old_session, Err(MenuError::Stopped));
    let forged_new_session = link2
        .ask(|reply| TestRequest::Invoke {
            worker: w1,
            session: s2,
            command: 88,
            reply,
        })
        .wait();
    assert_eq!(forged_new_session, Err(MenuError::Stopped));
    assert!(
        spy.invoked.lock().unwrap().is_empty(),
        "zero invokes may run from predecessor handles or forged IDs"
    );
}

#[test]
fn replacing_a_hung_station_uses_monotonic_ids_and_isolates_predecessor_invocations() {
    let spy = Arc::new(Spy::default());
    let pool = Pool::start(
        {
            let spy = Arc::clone(&spy);
            move || spawn_fake(Arc::clone(&spy))
        },
        || TestRequest::Shutdown,
    )
    .expect("pool starts");

    let link1 = pool.live_link();
    let w1 = link1.worker_id();
    let handle1 = link1
        .ask(|reply| TestRequest::Open { worker: w1, reply })
        .wait()
        .expect("session 1 opens");
    let s1 = handle1.id;
    assert_eq!(handle1.worker_id(), w1);

    // Hang worker 1 inside a can_hang request.
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    assert!(link1.post(TestRequest::Hang {
        entered: entered_tx,
        release: release_rx,
    }));
    entered_rx.recv().expect("worker 1 entered hang");

    // Queue a prefill on handle1 while worker 1 is hung so we can also test retired promotion.
    let stale_prefill = handle1.prefill(vec![2]);

    // Replace the hung station after HUNG_AFTER.
    let later = Instant::now() + HUNG_AFTER + Duration::from_millis(10);
    let link2 = pool.live_link_at(later);
    let w2 = link2.worker_id();
    assert!(w2 > w1, "replacement worker ID must strictly increase");
    assert_eq!(pool.current_worker_id(), w2);
    assert!(link1.is_retired());
    assert!(!link2.is_retired());
    let health = pool.health();
    assert_eq!(health.replaced, 1);
    assert!(!health.can_read_ahead);

    // Open a session on the successor: session ID must be strictly greater than predecessor's.
    let handle2 = link2
        .ask(|reply| TestRequest::Open { worker: w2, reply })
        .wait()
        .expect("session 2 opens");
    let s2 = handle2.id;
    assert!(s2 > s1, "session IDs must remain monotonic across workers");

    assert_predecessor_isolated(&link2, &handle1, (w1, s1, s2), &spy);

    // Successor's own session still invokes cleanly.
    assert_eq!(handle2.invoke(99).wait(), Ok(()));
    assert_eq!(*spy.invoked.lock().unwrap(), [(w2, s2, 99)]);

    // Release hung worker 1: its queued prefill settles Stopped without touching backend, and
    // read-ahead resumes once worker 1 exits.
    let (exit_tx, exit_rx) = mpsc::sync_channel(4);
    spy.exited.lock().unwrap().push(exit_tx);
    drop(release_tx);
    assert_eq!(stale_prefill.wait(), Err(MenuError::Stopped));
    let exited_worker = exit_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("replaced worker exited");
    assert_eq!(exited_worker, w1);
    let deadline = Instant::now() + Duration::from_secs(2);
    while !pool.health().can_read_ahead {
        assert!(Instant::now() < deadline, "replaced worker never exited");
        std::thread::yield_now();
    }
    assert_eq!(pool.health().replaced, 1);
    assert!(
        spy.filled.lock().unwrap().is_empty(),
        "retired worker must not execute queued prefills"
    );
}

#[test]
fn prefills_for_closed_or_missing_sessions_are_rejected_without_touching_backend() {
    let spy = Arc::new(Spy::default());
    let pool = Pool::start(
        {
            let spy = Arc::clone(&spy);
            move || spawn_fake(Arc::clone(&spy))
        },
        || TestRequest::Shutdown,
    )
    .expect("pool starts");

    let link = pool.live_link();
    let worker = link.worker_id();
    let handle = link
        .ask(|reply| TestRequest::Open { worker, reply })
        .wait()
        .expect("session opens");
    let closed_id = handle.id;
    drop(handle);

    // Wait briefly for Close to process, then send Prefill for the closed session and a missing ID.
    let fills = Fills::default();
    let closed_pending = fills.prefill(vec![1], |ask| {
        if let FillAsk::Later(path, reply) = ask {
            let _ = link.post(TestRequest::Prefill {
                worker,
                session: closed_id,
                path,
                reply,
            });
        }
    });
    let missing_pending = fills.prefill(vec![2], |ask| {
        if let FillAsk::Later(path, reply) = ask {
            let _ = link.post(TestRequest::Prefill {
                worker,
                session: SessionId::raw(999_999),
                path,
                reply,
            });
        }
    });

    assert_eq!(closed_pending.wait(), Err(MenuError::Closed));
    assert_eq!(missing_pending.wait(), Err(MenuError::Closed));
    assert!(
        spy.filled.lock().unwrap().is_empty(),
        "closed/missing session prefills must never touch backend"
    );
}
