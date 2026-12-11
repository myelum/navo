use std::collections::VecDeque;

use super::fill::FillReply;
use super::identity::SessionId;

/// Hard upper bound on queued idle prefills across all open sessions.
/// Bounds memory even under repeated or flooded submenu prefill requests.
pub(super) const MAX_PREFILLS: usize = 32;

pub(super) struct Prefill {
    pub session: SessionId,
    pub path: Vec<usize>,
    pub reply: FillReply,
}

/// Bounded, deduplicated work the shell thread runs only while no request waits.
#[derive(Default)]
pub(super) struct Idle {
    prefills: VecDeque<Prefill>,
}

impl Idle {
    /// Queues a prefill for `(session, path)`.
    ///
    /// Deduplicates by `(session, path)` by superseding the queued entry in place (the replaced
    /// `FillReply` drops and settles cleanly with `MenuError::Stopped`), and enforces
    /// `MAX_PREFILLS` by evicting the oldest entry cleanly when full.
    pub(super) fn prefill(&mut self, prefill: Prefill) {
        if let Some(existing) = self
            .prefills
            .iter_mut()
            .find(|queued| queued.session == prefill.session && queued.path == prefill.path)
        {
            *existing = prefill;
            return;
        }
        while self.prefills.len() >= MAX_PREFILLS {
            drop(self.prefills.pop_front());
        }
        self.prefills.push_back(prefill);
    }

    /// Takes a waiting prefill out of the queue so the caller can run it now.
    pub(super) fn promote(&mut self, session: SessionId, path: &[usize]) -> Option<Prefill> {
        let at = self
            .prefills
            .iter()
            .position(|prefill| prefill.session == session && prefill.path == path)?;
        self.prefills.remove(at)
    }

    pub(super) fn close(&mut self, session: SessionId) {
        self.prefills.retain(|prefill| prefill.session != session);
    }

    pub(super) fn clear(&mut self) {
        self.prefills.clear();
    }

    pub(super) fn next(&mut self) -> Option<Prefill> {
        self.prefills.pop_front()
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.prefills.len()
    }
}

#[cfg(test)]
mod tests;
