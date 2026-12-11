//! Handles manual `QueryTerm::RebuildV1` requests with per-volume cooldown and in-flight checks.

use std::sync::PoisonError;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use navo_index::pipe::{RebuildReply, Reply};

use super::answer::{ANSWER_BUDGET, READ_WAIT, SharedVolume, UPDATING, read_before};

/// Minimum time between accepted manual rebuild requests per volume.
pub(super) const MANUAL_REBUILD_COOLDOWN: Duration = Duration::from_secs(60);

/// Answers a `QueryTerm::RebuildV1` request using the default cooldown.
pub(super) fn answer(volumes: &[SharedVolume], now: Instant) -> Reply {
    Reply {
        rebuild: Some(request_at(volumes, now, MANUAL_REBUILD_COOLDOWN)),
        ..Reply::default()
    }
}

/// Evaluates whether a manual rebuild can start now and flags each volume worker when accepted.
pub(super) fn request_at(
    volumes: &[SharedVolume],
    now: Instant,
    cooldown: Duration,
) -> RebuildReply {
    if volumes.is_empty() {
        return RebuildReply {
            accepted: false,
            retry_after_s: 0,
        };
    }
    let overall = now + ANSWER_BUDGET;
    let mut already_building = false;
    let mut already_queued = false;
    let mut retry_after_s = 0u32;

    for volume in volumes {
        let deadline = (Instant::now() + READ_WAIT).min(overall);
        let Some(state) = read_before(&volume.shared, deadline) else {
            already_building = true;
            continue;
        };
        if state.status.progress.is_some_and(|p| p < UPDATING) {
            already_building = true;
        }
        if state.manual_rebuild_requested.load(Ordering::Acquire) {
            already_queued = true;
        }
        if let Some(last) = *state
            .last_manual_rebuild
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
        {
            let elapsed = now.saturating_duration_since(last);
            if elapsed < cooldown {
                let remaining = cooldown.saturating_sub(elapsed).as_secs().max(1);
                retry_after_s = retry_after_s.max(u32::try_from(remaining).unwrap_or(u32::MAX));
            }
        }
    }

    if already_building {
        return RebuildReply {
            accepted: false,
            retry_after_s: 0,
        };
    }
    if retry_after_s > 0 {
        return RebuildReply {
            accepted: false,
            retry_after_s,
        };
    }
    if already_queued {
        return RebuildReply {
            accepted: false,
            retry_after_s: 0,
        };
    }

    let mut scheduled = false;
    for volume in volumes {
        let deadline = (Instant::now() + READ_WAIT).min(overall);
        if let Some(state) = read_before(&volume.shared, deadline) {
            state
                .manual_rebuild_requested
                .store(true, Ordering::Release);
            *state
                .last_manual_rebuild
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(now);
            *state
                .rebuild_due_at
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = None;
            scheduled = true;
        }
    }
    RebuildReply {
        accepted: scheduled,
        retry_after_s: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::super::answer::State;
    use super::*;
    use navo_index::pipe::VolumeStatus;

    fn ready_volume() -> SharedVolume {
        SharedVolume::new(State {
            status: VolumeStatus {
                root: "C:".into(),
                ..VolumeStatus::default()
            },
            ..State::default()
        })
    }

    #[test]
    fn manual_rebuild_accepts_once_then_enforces_cooldown_until_expiry() {
        let volume = ready_volume();
        let start = Instant::now();
        let cooldown = Duration::from_secs(60);

        let first = request_at(std::slice::from_ref(&volume), start, cooldown);
        assert_eq!(
            first,
            RebuildReply {
                accepted: true,
                retry_after_s: 0,
            }
        );
        assert!(
            volume
                .shared
                .read()
                .unwrap()
                .manual_rebuild_requested
                .load(Ordering::Acquire)
        );

        let during_cooldown = request_at(
            std::slice::from_ref(&volume),
            start + Duration::from_secs(15),
            cooldown,
        );
        assert!(!during_cooldown.accepted);
        assert_eq!(during_cooldown.retry_after_s, 45);

        // Simulate worker consuming the flag and finishing before cooldown expires.
        volume
            .shared
            .read()
            .unwrap()
            .manual_rebuild_requested
            .store(false, Ordering::Release);
        let after_cooldown = request_at(
            std::slice::from_ref(&volume),
            start + Duration::from_secs(61),
            cooldown,
        );
        assert_eq!(
            after_cooldown,
            RebuildReply {
                accepted: true,
                retry_after_s: 0,
            }
        );
    }

    #[test]
    fn manual_rebuild_is_rejected_while_a_build_is_running() {
        let volume = ready_volume();
        volume.shared.write().unwrap().status.progress = Some(42);
        let reply = request_at(
            std::slice::from_ref(&volume),
            Instant::now(),
            MANUAL_REBUILD_COOLDOWN,
        );
        assert_eq!(
            reply,
            RebuildReply {
                accepted: false,
                retry_after_s: 0,
            }
        );
    }

    #[test]
    fn manual_rebuild_clears_deferred_rebuild_wait() {
        let volume = ready_volume();
        let now = Instant::now();
        *volume.shared.read().unwrap().rebuild_due_at.lock().unwrap() =
            Some(now + Duration::from_secs(300));
        let reply = request_at(std::slice::from_ref(&volume), now, MANUAL_REBUILD_COOLDOWN);
        assert!(reply.accepted);
        assert_eq!(
            *volume.shared.read().unwrap().rebuild_due_at.lock().unwrap(),
            None
        );
    }

    #[test]
    fn manual_rebuild_succeeds_while_snapshot_read_lock_is_held() {
        let volume = ready_volume();
        let _saving = volume.shared.read().unwrap();
        let reply = request_at(
            std::slice::from_ref(&volume),
            Instant::now(),
            MANUAL_REBUILD_COOLDOWN,
        );
        assert_eq!(
            reply,
            RebuildReply {
                accepted: true,
                retry_after_s: 0,
            }
        );
    }

    #[test]
    fn manual_rebuild_with_no_volumes_is_not_accepted() {
        let reply = request_at(&[], Instant::now(), MANUAL_REBUILD_COOLDOWN);
        assert_eq!(
            reply,
            RebuildReply {
                accepted: false,
                retry_after_s: 0,
            }
        );
    }
}
