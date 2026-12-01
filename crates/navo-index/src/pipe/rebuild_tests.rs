//! Wire round-trip and decoder-limit tests for `QueryTerm::RebuildV1` and `Response::RebuildV1`.

use super::{QueryTerm, RebuildReply, ReplyState, Request, Response, accept, frames};

#[test]
fn rebuild_v1_round_trips_on_the_wire() {
    let request = Request {
        terms: vec![QueryTerm::RebuildV1],
    };
    let encoded_req = frames::encode(&request).unwrap();
    let decoded_req: Request = frames::decode(&encoded_req).unwrap();
    assert_eq!(decoded_req, request);

    let response = Response::RebuildV1 {
        generation: 7,
        reply: RebuildReply {
            accepted: false,
            retry_after_s: 42,
        },
    };
    let encoded_res = frames::encode(&response).unwrap();
    let decoded_res: Response = frames::decode(&encoded_res).unwrap();
    assert_eq!(decoded_res, response);
}

#[test]
fn rebuild_v1_is_allowed_only_alone_within_limits() {
    let alone = Request {
        terms: vec![QueryTerm::RebuildV1],
    };
    assert!(alone.wants_rebuild() && alone.within_limits());
    assert!(alone.terms().is_empty());

    let mixed = Request {
        terms: vec![QueryTerm::RebuildV1, QueryTerm::Name("x".into())],
    };
    assert!(!mixed.wants_rebuild() && !mixed.within_limits());
}

#[test]
fn client_accept_matches_rebuild_generation_and_skips_stale() {
    let mut state = ReplyState::default();
    let stale = Response::RebuildV1 {
        generation: 1,
        reply: RebuildReply {
            accepted: true,
            retry_after_s: 0,
        },
    };
    assert_eq!(accept(stale, 2, &mut state).unwrap(), None);

    let current = Response::RebuildV1 {
        generation: 2,
        reply: RebuildReply {
            accepted: false,
            retry_after_s: 30,
        },
    };
    let got = accept(current, 2, &mut state).unwrap().unwrap();
    assert_eq!(
        got.rebuild,
        Some(RebuildReply {
            accepted: false,
            retry_after_s: 30,
        })
    );
}
