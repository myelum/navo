use std::time::Duration;

use navo_core::shell_menu::Submenu;

use super::{Idle, MAX_PREFILLS, Prefill};
use crate::shell_menu::fill::{FillAsk, Fills};
use crate::shell_menu::identity::SessionId;
use crate::shell_menu::{MenuError, Pending};

fn sid(id: u64) -> SessionId {
    SessionId::raw(id)
}

fn prefill(session: u64, path: &[usize]) -> (Prefill, Pending<Submenu>) {
    let mut sent = None;
    let pending = Fills::default().prefill(path.to_vec(), |ask| {
        if let FillAsk::Later(path, reply) = ask {
            sent = Some(Prefill {
                session: sid(session),
                path,
                reply,
            });
        }
    });
    (sent.expect("a prefill is sent for later"), pending)
}

fn describe(prefill: Prefill) -> (u64, Vec<usize>) {
    (prefill.session.get(), prefill.path)
}

#[test]
fn a_new_idle_queue_has_no_work_so_nothing_loads_before_the_first_menu() {
    let mut idle = Idle::default();
    assert!(idle.next().is_none());
}

#[test]
fn prefills_of_an_open_menu_run_in_the_order_they_came() {
    let mut idle = Idle::default();
    idle.prefill(prefill(5, &[2]).0);
    idle.prefill(prefill(5, &[1]).0);
    let order: Vec<_> = std::iter::from_fn(|| idle.next()).map(describe).collect();
    assert_eq!(order, [(5, vec![2]), (5, vec![1])]);
}

#[test]
fn repeated_prefills_for_same_session_and_path_deduplicate_and_settle_superseded_reply() {
    let mut idle = Idle::default();
    let (first, first_answer) = prefill(5, &[2]);
    let (second, second_answer) = prefill(5, &[2]);
    idle.prefill(first);
    idle.prefill(second);
    assert_eq!(idle.len(), 1);
    assert_eq!(
        first_answer.wait_timeout(Duration::ZERO),
        Some(Err(MenuError::Stopped))
    );
    assert_eq!(second_answer.wait_timeout(Duration::ZERO), None);

    let queued = idle.next().expect("one deduplicated entry");
    assert_eq!(
        (queued.session.get(), queued.path.as_slice()),
        (5, &[2][..])
    );
    queued.reply.send(Ok(Submenu::Filled(Vec::new())));
    assert_eq!(second_answer.wait(), Ok(Submenu::Filled(Vec::new())));
    assert!(idle.next().is_none());
}

#[test]
fn same_path_on_distinct_sessions_does_not_deduplicate() {
    let mut idle = Idle::default();
    let (s5, a5) = prefill(5, &[2]);
    let (s6, a6) = prefill(6, &[2]);
    idle.prefill(s5);
    idle.prefill(s6);
    assert_eq!(idle.len(), 2);
    assert_eq!(a5.wait_timeout(Duration::ZERO), None);
    assert_eq!(a6.wait_timeout(Duration::ZERO), None);
    let order: Vec<_> = std::iter::from_fn(|| idle.next()).map(describe).collect();
    assert_eq!(order, [(5, vec![2]), (6, vec![2])]);
}

#[test]
fn flooding_distinct_prefills_stays_bounded_and_evicts_oldest_cleanly() {
    let mut idle = Idle::default();
    let total = MAX_PREFILLS * 3;
    let mut answers = Vec::with_capacity(total);
    for idx in 0..total {
        let session = u64::try_from(idx % 4 + 1).expect("small index");
        let (item, answer) = prefill(session, &[idx]);
        idle.prefill(item);
        assert!(idle.len() <= MAX_PREFILLS);
        answers.push((session, idx, answer));
    }
    assert_eq!(idle.len(), MAX_PREFILLS);

    let evicted = total - MAX_PREFILLS;
    for (_, _, answer) in &answers[..evicted] {
        assert_eq!(
            answer.wait_timeout(Duration::ZERO),
            Some(Err(MenuError::Stopped))
        );
    }
    for (_, _, answer) in &answers[evicted..] {
        assert_eq!(answer.wait_timeout(Duration::ZERO), None);
    }

    let kept: Vec<_> = std::iter::from_fn(|| idle.next()).map(describe).collect();
    let expected: Vec<_> = answers[evicted..]
        .iter()
        .map(|(session, idx, _)| (*session, vec![*idx]))
        .collect();
    assert_eq!(kept, expected);
}

#[test]
fn closing_a_menu_drops_all_of_its_waiting_prefills_and_answers_them_stopped() {
    let mut idle = Idle::default();
    let (closed_a, answer_a) = prefill(5, &[2]);
    let (closed_b, answer_b) = prefill(5, &[3, 1]);
    let (kept, answer_kept) = prefill(6, &[1]);
    idle.prefill(closed_a);
    idle.prefill(kept);
    idle.prefill(closed_b);
    idle.close(sid(5));
    assert_eq!(answer_a.wait(), Err(MenuError::Stopped));
    assert_eq!(answer_b.wait(), Err(MenuError::Stopped));
    assert_eq!(answer_kept.wait_timeout(Duration::ZERO), None);
    let left: Vec<_> = std::iter::from_fn(|| idle.next()).map(describe).collect();
    assert_eq!(left, [(6, vec![1])]);
}

#[test]
fn promoting_takes_only_the_matching_prefill_out_of_the_queue() {
    let mut idle = Idle::default();
    idle.prefill(prefill(5, &[1]).0);
    idle.prefill(prefill(5, &[2]).0);
    let (refreshed, refreshed_answer) = prefill(5, &[2]);
    idle.prefill(refreshed);
    assert_eq!(idle.len(), 2);

    let promoted = idle.promote(sid(5), &[2]).expect("the waiting prefill");
    assert_eq!(
        (promoted.session.get(), promoted.path.as_slice()),
        (5, &[2][..])
    );
    promoted.reply.send(Ok(Submenu::Failed));
    assert_eq!(refreshed_answer.wait(), Ok(Submenu::Failed));
    assert!(idle.promote(sid(5), &[2]).is_none());
    assert!(idle.promote(sid(6), &[1]).is_none());
    let left: Vec<_> = std::iter::from_fn(|| idle.next()).map(describe).collect();
    assert_eq!(left, [(5, vec![1])]);
}

#[test]
fn clearing_idle_queue_settles_all_waiting_prefills_stopped() {
    let mut idle = Idle::default();
    let (p1, a1) = prefill(1, &[0]);
    let (p2, a2) = prefill(2, &[1]);
    idle.prefill(p1);
    idle.prefill(p2);
    idle.clear();
    assert_eq!(idle.len(), 0);
    assert_eq!(a1.wait(), Err(MenuError::Stopped));
    assert_eq!(a2.wait(), Err(MenuError::Stopped));
}
