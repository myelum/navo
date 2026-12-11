use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_WORKER_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_SESSION_ID: AtomicU64 = AtomicU64::new(1);

/// Globally monotonic identifier for a shell-menu STA worker thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) struct WorkerId(u64);

impl WorkerId {
    pub(super) fn next() -> Self {
        Self(NEXT_WORKER_ID.fetch_add(1, Ordering::Relaxed))
    }

    pub(super) const fn get(self) -> u64 {
        self.0
    }
}

/// Globally monotonic identifier for an opened shell-menu session across all workers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) struct SessionId(u64);

impl SessionId {
    pub(super) fn next() -> Self {
        Self(NEXT_SESSION_ID.fetch_add(1, Ordering::Relaxed))
    }

    pub(super) const fn get(self) -> u64 {
        self.0
    }

    #[cfg(test)]
    pub(super) const fn raw(id: u64) -> Self {
        Self(id)
    }
}
