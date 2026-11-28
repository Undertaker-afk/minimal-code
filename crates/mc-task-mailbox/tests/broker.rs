use std::sync::Arc;

use mc_task_mailbox::*;

fn t(s: &str) -> TaskId {
    TaskId::new(s).unwrap()
}

fn k(s: &str) -> ClientKey {
    ClientKey::new(s).unwrap()
}

struct Fx {
    broker: Broker,
    clock: Arc<ManualClock>,
}

fn fx_with(cfg: Config) -> Fx {
    let clock = Arc::new(ManualClock::new(1_000));
    let broker = Broker::with_clock(SessionId::new("s1").unwrap(), cfg, clock.clone());
    Fx { broker, clock }
}

fn fx() -> Fx {
    fx_with(Config::default())
}

fn api() -> RequestPayload {
    RequestPayload::ApiChange(ApiChange {
        target: "crates/mc-edit::apply".into(),
        proposed_signature: "pub fn apply(plan: &Plan) -> Result<Outcome>".into(),
        required_behavior: "returns Outcome with new tags".into(),
        acceptance_check: "cargo test -p mc-edit apply".into(),
    })
}

fn question(s: &str) -> RequestPayload {
    RequestPayload::Question { text: s.into() }
}

fn req(key: &str, to: &str, payload: RequestPayload) -> SendRequest {
    SendRequest {
        key: k(key),
        to: t(to),
        payload,
        blocking: false,
        deadline_ms: None,
    }
}

fn blocking(key: &str, to: &str, payload: RequestPayload) -> SendRequest {
    SendRequest {
        blocking: true,
        ..req(key, to, payload)
    }
}

const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

/// Poll everything and ack it.
fn drain(h: &TaskHandle) -> Vec<Delivery> {
    let got = h.poll(100).unwrap();
    let ids: Vec<_> = got.iter().map(|d| d.id).collect();
    h.ack(&ids).unwrap();
    got
}

#[test]
fn sender_comes_from_handle_and_correlation_links_reply() {
    let f = fx();
    let a = f.broker.register_task(t("a")).unwrap();
    let b = f.broker.register_task(t("b")).unwrap();

    let sent = a.request(req("r1", "b", question("is X stable?"))).unwrap();
    assert!(!sent.duplicate);

    let got = b.poll(10).unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].id, sent.id);
    assert_eq!(got[0].from, Origin::Task(t("a")));
    assert_eq!(got[0].correlation, None);
    assert_eq!(got[0].attempt, 1);
    b.ack(&[got[0].id]).unwrap();

    b.reply(k("p1"), sent.id, ReplyPayload::new(ReplyKind::Resolve, "yes"))
        .unwrap();
    let back = drain(&a);
    assert_eq!(back.len(), 1);
    assert_eq!(back[0].from, Origin::Task(t("b")));
    assert_eq!(back[0].correlation, Some(sent.id));
    assert!(matches!(&back[0].body, DeliveryBody::Reply(r) if r.kind == ReplyKind::Resolve));
    assert_eq!(a.status(sent.id).unwrap(), RequestStatus::Resolved);
}

#[test]
fn recipient_and_session_checks() {
    let f = fx();
    let a = f.broker.register_task(t("a")).unwrap();
    let b = f.broker.register_task(t("b")).unwrap();
    assert_eq!(
        a.request(req("r", "ghost", question("hi"))),
        Err(Error::UnknownRecipient(t("ghost")))
    );
    assert_eq!(a.request(req("r", "a", question("hi"))), Err(Error::SelfRequest));
    f.broker.retire_task(&t("b")).unwrap();
    assert_eq!(
        a.request(req("r", "b", question("hi"))),
        Err(Error::RecipientUnavailable(t("b")))
    );
    assert_eq!(b.request(req("r", "a", question("hi"))), Err(Error::HandleRevoked));
    assert_eq!(a.session().as_str(), "s1");
    assert!(TaskId::new("bad id").is_err());
    assert!(TaskId::new("").is_err());
    assert!(ClientKey::new("x".repeat(65)).is_err());
    assert_eq!(
        f.broker.register_task(t("a")).err(),
        Some(Error::TaskAlreadyRegistered(t("a")))
    );
    assert_eq!(
        f.broker.register_task(t("b")).err(),
        Some(Error::TaskAlreadyRegistered(t("b")))
    );
}

#[test]
fn payload_validation_and_caps() {
    let f = fx_with(Config {
        max_body_bytes: 64,
        ..Config::default()
    });
    let a = f.broker.register_task(t("a")).unwrap();
    let b = f.broker.register_task(t("b")).unwrap();

    assert!(matches!(
        a.request(req("r", "b", question("   "))),
        Err(Error::InvalidPayload(_))
    ));
    assert!(matches!(
        a.request(req("r", "b", question("a\0b"))),
        Err(Error::InvalidPayload(_))
    ));
    assert_eq!(
        a.request(req("r", "b", question(&"x".repeat(65)))),
        Err(Error::PayloadTooLarge { max: 64, got: 65 })
    );
    let mut deadline0 = req("r", "b", question("hi"));
    deadline0.deadline_ms = Some(0);
    assert!(matches!(a.request(deadline0), Err(Error::InvalidPayload(_))));
    // Nothing leaked into the recipient inbox.
    assert!(b.poll(10).unwrap().is_empty());

    let id = a.request(req("ok", "b", api_small())).unwrap().id;
    drain(&b);
    // Resolving an API change needs both commit and verification.
    assert!(matches!(
        b.reply(k("p"), id, ReplyPayload::new(ReplyKind::Resolve, "done")),
        Err(Error::InvalidPayload(_))
    ));
    assert!(matches!(
        b.reply(k("p"), id, ReplyPayload::resolve_with("", "not-hex!", "ok")),
        Err(Error::InvalidPayload(_))
    ));
    // Evidence only on a resolution.
    let mut accept = ReplyPayload::new(ReplyKind::Accept, "");
    accept.evidence = Some(Evidence {
        commit: Some(SHA.into()),
        verification: None,
    });
    assert!(matches!(b.reply(k("p"), id, accept), Err(Error::InvalidPayload(_))));
    // Propose and decline need a body.
    assert!(matches!(
        b.reply(k("p"), id, ReplyPayload::new(ReplyKind::Decline, " ")),
        Err(Error::InvalidPayload(_))
    ));
    // None of the failures changed state.
    assert_eq!(b.status(id).unwrap(), RequestStatus::Open);
    b.reply(k("p"), id, ReplyPayload::resolve_with("", SHA, "ok")).unwrap();
}

fn api_small() -> RequestPayload {
    RequestPayload::ApiChange(ApiChange {
        target: "a::f".into(),
        proposed_signature: "fn f()".into(),
        required_behavior: "noop".into(),
        acceptance_check: "test".into(),
    })
}

#[test]
fn queue_depth_and_open_request_caps() {
    let f = fx_with(Config {
        max_inbox_depth: 2,
        ..Config::default()
    });
    let a = f.broker.register_task(t("a")).unwrap();
    let c = f.broker.register_task(t("c")).unwrap();
    let b = f.broker.register_task(t("b")).unwrap();

    let r1 = a.request(req("1", "b", question("q1"))).unwrap().id;
    c.request(req("1", "b", question("q2"))).unwrap();
    assert_eq!(
        a.request(req("2", "b", question("q3"))),
        Err(Error::InboxFull {
            recipient: t("b"),
            max: 2
        })
    );

    // In-flight (polled, unacked) still counts; acking frees the slot.
    let got = b.poll(10).unwrap();
    assert_eq!(got.len(), 2);
    assert!(a.request(req("2", "b", question("q3"))).is_err());
    b.ack(&[got[0].id]).unwrap();
    a.request(req("2", "b", question("q3"))).unwrap();

    // Replies bypass the depth cap: fill a's inbox with requests, then a reply still lands.
    b.request(req("x1", "a", question("q"))).unwrap();
    b.request(req("x2", "a", question("q"))).unwrap();
    assert!(matches!(
        b.request(req("x3", "a", question("q"))),
        Err(Error::InboxFull { .. })
    ));
    b.reply(k("p"), r1, ReplyPayload::new(ReplyKind::Accept, "")).unwrap();
    assert_eq!(a.poll(10).unwrap().len(), 3);
}

#[test]
fn per_sender_open_request_cap() {
    let f = fx_with(Config {
        max_open_requests_per_sender: 3,
        ..Config::default()
    });
    let d = f.broker.register_task(t("d")).unwrap();
    let _e = f.broker.register_task(t("e")).unwrap();
    for i in 0..3 {
        d.request(req(&format!("k{i}"), "e", question("q")))
            .unwrap_or_else(|err| panic!("{i}: {err}"));
    }
    assert_eq!(
        d.request(req("k9", "e", question("q"))),
        Err(Error::TooManyOpenRequests { max: 3 })
    );
    // Closing one frees a slot.
    let first = f.broker.open_requests_from(&t("d"))[0].id;
    d.cancel(first).unwrap();
    d.request(req("k9", "e", question("q"))).unwrap();
}

#[test]
fn duplicate_requests_are_idempotent() {
    let f = fx();
    let a = f.broker.register_task(t("a")).unwrap();
    let b = f.broker.register_task(t("b")).unwrap();
    let first = a.request(req("same", "b", question("q"))).unwrap();
    let again = a.request(req("same", "b", question("q"))).unwrap();
    assert_eq!(
        again,
        Sent {
            id: first.id,
            duplicate: true
        }
    );
    assert_eq!(
        b.poll(10).unwrap().len(),
        1,
        "duplicate send must not enqueue a second copy"
    );
    assert_eq!(f.broker.threads().len(), 1);

    assert_eq!(
        a.request(req("same", "b", question("different"))),
        Err(Error::IdempotencyConflict)
    );
    assert_eq!(
        a.request(SendRequest {
            blocking: true,
            ..req("same", "b", question("q"))
        }),
        Err(Error::IdempotencyConflict)
    );
    // Keys are per sender.
    let c = f.broker.register_task(t("c")).unwrap();
    assert!(!c.request(req("same", "b", question("q"))).unwrap().duplicate);
    // Replay after the exchange closed still reports the original.
    b.ack(&[first.id]).unwrap();
    b.reply(k("p"), first.id, ReplyPayload::new(ReplyKind::Resolve, "done"))
        .unwrap();
    assert_eq!(
        a.request(req("same", "b", question("q"))).unwrap(),
        Sent {
            id: first.id,
            duplicate: true
        }
    );
}

#[test]
fn duplicate_replies_are_idempotent_and_second_terminal_reply_is_refused() {
    let f = fx();
    let a = f.broker.register_task(t("a")).unwrap();
    let b = f.broker.register_task(t("b")).unwrap();
    let id = a.request(req("r", "b", question("q"))).unwrap().id;
    drain(&b);

    let first = b
        .reply(k("p"), id, ReplyPayload::new(ReplyKind::Resolve, "answer"))
        .unwrap();
    let again = b
        .reply(k("p"), id, ReplyPayload::new(ReplyKind::Resolve, "answer"))
        .unwrap();
    assert_eq!(
        again,
        Sent {
            id: first.id,
            duplicate: true
        }
    );
    assert_eq!(drain(&a).len(), 1, "requester sees the reply once");
    assert_eq!(
        b.reply(k("p"), id, ReplyPayload::new(ReplyKind::Resolve, "other")),
        Err(Error::IdempotencyConflict)
    );
    assert_eq!(
        b.reply(k("p2"), id, ReplyPayload::new(ReplyKind::Resolve, "answer")),
        Err(Error::RequestClosed {
            request: id,
            status: RequestStatus::Resolved
        })
    );
}

#[test]
fn unacked_deliveries_are_redelivered_with_higher_attempt() {
    let f = fx();
    let a = f.broker.register_task(t("a")).unwrap();
    let b = f.broker.register_task(t("b")).unwrap();
    let id = a.request(req("r", "b", question("q"))).unwrap().id;

    let first = b.poll(10).unwrap();
    assert_eq!(first[0].attempt, 1);
    assert!(
        b.poll(10).unwrap().is_empty(),
        "in-flight items are not handed out twice"
    );
    assert_eq!(f.broker.requeue_unacked(&t("b")), 1);
    let second = b.poll(10).unwrap();
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].id, id);
    assert_eq!(second[0].attempt, 2);
    assert_eq!(b.ack(&[id, id]).unwrap(), 1);
    assert_eq!(b.ack(&[id]).unwrap(), 0, "ack is idempotent");
    assert_eq!(f.broker.requeue_unacked(&t("b")), 0);
    assert!(b.poll(10).unwrap().is_empty());
}

#[test]
fn requeue_keeps_order_and_poll_respects_max() {
    let f = fx();
    let a = f.broker.register_task(t("a")).unwrap();
    let b = f.broker.register_task(t("b")).unwrap();
    let ids: Vec<_> = (0..4)
        .map(|i| a.request(req(&format!("k{i}"), "b", question("q"))).unwrap().id)
        .collect();
    assert_eq!(b.poll(2).unwrap().len(), 2);
    f.broker.requeue_unacked(&t("b"));
    let all: Vec<_> = b.poll(10).unwrap().into_iter().map(|d| d.id).collect();
    assert_eq!(all, ids);
}

#[test]
fn only_participants_reply_and_only_after_delivery() {
    let f = fx();
    let a = f.broker.register_task(t("a")).unwrap();
    let b = f.broker.register_task(t("b")).unwrap();
    let c = f.broker.register_task(t("c")).unwrap();
    let id = a.request(req("r", "b", question("q"))).unwrap().id;

    assert_eq!(
        b.reply(k("p"), id, ReplyPayload::new(ReplyKind::Accept, "")),
        Err(Error::NotDelivered(id))
    );
    drain(&b);
    assert_eq!(
        c.reply(k("p"), id, ReplyPayload::new(ReplyKind::Accept, "")),
        Err(Error::NotParticipant(id))
    );
    assert_eq!(c.status(id), Err(Error::NotParticipant(id)));
    assert_eq!(c.cancel(id), Err(Error::NotRequester(id)));
    assert_eq!(b.cancel(id), Err(Error::NotRequester(id)));
    // Requester cannot answer its own open request.
    assert!(matches!(
        a.reply(k("p"), id, ReplyPayload::new(ReplyKind::Accept, "")),
        Err(Error::InvalidTransition {
            role: Role::Requester,
            ..
        })
    ));
    assert!(matches!(
        b.reply(
            k("p"),
            MessageId::from_raw(9_999),
            ReplyPayload::new(ReplyKind::Accept, "")
        ),
        Err(Error::UnknownRequest(_))
    ));
}

#[test]
fn accept_then_resolve_with_evidence_and_state_machine_edges() {
    let f = fx();
    let a = f.broker.register_task(t("a")).unwrap();
    let b = f.broker.register_task(t("b")).unwrap();
    let id = a.request(req("r", "b", api())).unwrap().id;
    drain(&b);

    b.reply(k("acc"), id, ReplyPayload::new(ReplyKind::Accept, "")).unwrap();
    assert_eq!(a.status(id).unwrap(), RequestStatus::Accepted);
    assert!(matches!(
        b.reply(k("acc2"), id, ReplyPayload::new(ReplyKind::Accept, "")),
        Err(Error::InvalidTransition {
            status: RequestStatus::Accepted,
            ..
        })
    ));
    assert!(matches!(
        b.reply(k("pr"), id, ReplyPayload::new(ReplyKind::Propose, "alt")),
        Err(Error::InvalidTransition { .. })
    ));
    b.reply(
        k("res"),
        id,
        ReplyPayload::resolve_with("added", SHA, "cargo test -p mc-edit: ok"),
    )
    .unwrap();

    let back = drain(&a);
    assert_eq!(back.len(), 2);
    let DeliveryBody::Reply(r) = &back[1].body else {
        panic!("expected reply")
    };
    let ev = r.evidence.as_ref().unwrap();
    assert_eq!(ev.commit.as_deref(), Some(SHA));
    assert_eq!(a.status(id).unwrap(), RequestStatus::Resolved);
    let view = f.broker.thread(id).unwrap();
    assert_eq!(view.replies.len(), 2);
    assert!(view.delivered);
}

#[test]
fn proposal_must_be_answered_by_requester() {
    let f = fx();
    let a = f.broker.register_task(t("a")).unwrap();
    let b = f.broker.register_task(t("b")).unwrap();
    let id = a.request(req("r", "b", api())).unwrap().id;
    drain(&b);

    b.reply(
        k("p1"),
        id,
        ReplyPayload::new(ReplyKind::Propose, "use &mut Plan instead"),
    )
    .unwrap();
    assert_eq!(a.status(id).unwrap(), RequestStatus::Proposed);
    // Recipient may revise, but cannot resolve past an unanswered proposal.
    b.reply(
        k("p2"),
        id,
        ReplyPayload::new(ReplyKind::Propose, "or take Plan by value"),
    )
    .unwrap();
    assert!(matches!(
        b.reply(k("res"), id, ReplyPayload::resolve_with("", SHA, "ok")),
        Err(Error::InvalidTransition {
            status: RequestStatus::Proposed,
            ..
        })
    ));
    a.reply(k("ok"), id, ReplyPayload::new(ReplyKind::Accept, "fine"))
        .unwrap();
    assert_eq!(b.status(id).unwrap(), RequestStatus::Accepted);
    b.reply(k("res"), id, ReplyPayload::resolve_with("", SHA, "ok"))
        .unwrap();
    assert_eq!(a.status(id).unwrap(), RequestStatus::Resolved);

    // Requester rejecting a proposal closes the exchange.
    let id2 = a.request(req("r2", "b", api())).unwrap().id;
    drain(&b);
    b.reply(k("q1"), id2, ReplyPayload::new(ReplyKind::Propose, "alt"))
        .unwrap();
    a.reply(k("no"), id2, ReplyPayload::new(ReplyKind::Decline, "no thanks"))
        .unwrap();
    assert_eq!(a.status(id2).unwrap(), RequestStatus::Declined);
}

#[test]
fn reply_cap_per_exchange() {
    let f = fx_with(Config {
        max_replies_per_thread: 2,
        ..Config::default()
    });
    let a = f.broker.register_task(t("a")).unwrap();
    let b = f.broker.register_task(t("b")).unwrap();
    let id = a.request(req("r", "b", api())).unwrap().id;
    drain(&b);
    b.reply(k("1"), id, ReplyPayload::new(ReplyKind::Propose, "x")).unwrap();
    b.reply(k("2"), id, ReplyPayload::new(ReplyKind::Propose, "y")).unwrap();
    assert_eq!(
        b.reply(k("3"), id, ReplyPayload::new(ReplyKind::Propose, "z")),
        Err(Error::ReplyLimit { request: id, max: 2 })
    );
}

#[test]
fn cancel_before_and_after_delivery() {
    let f = fx();
    let a = f.broker.register_task(t("a")).unwrap();
    let b = f.broker.register_task(t("b")).unwrap();

    // Undelivered: the stale request is dropped, the recipient never hears of it.
    let early = a.request(req("e", "b", question("q"))).unwrap().id;
    assert!(a.cancel(early).unwrap());
    assert!(!a.cancel(early).unwrap(), "cancel is idempotent");
    assert!(b.poll(10).unwrap().is_empty());
    assert_eq!(a.status(early).unwrap(), RequestStatus::Cancelled);

    // Delivered: the recipient gets a Closed notice correlated to the request.
    let late = a.request(req("l", "b", question("q"))).unwrap().id;
    drain(&b);
    assert!(a.cancel(late).unwrap());
    let got = drain(&b);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].correlation, Some(late));
    assert_eq!(got[0].body, DeliveryBody::Closed(RequestStatus::Cancelled));
    assert_eq!(got[0].from, Origin::Host);
    assert_eq!(
        b.reply(k("p"), late, ReplyPayload::new(ReplyKind::Accept, "")),
        Err(Error::RequestClosed {
            request: late,
            status: RequestStatus::Cancelled
        })
    );

    let done = a.request(req("d", "b", question("q"))).unwrap().id;
    drain(&b);
    b.reply(k("p"), done, ReplyPayload::new(ReplyKind::Resolve, "ok"))
        .unwrap();
    assert_eq!(
        a.cancel(done),
        Err(Error::RequestClosed {
            request: done,
            status: RequestStatus::Resolved
        })
    );
}

#[test]
fn retiring_a_task_cancels_its_requests_and_marks_owned_ones_unavailable() {
    let f = fx();
    let a = f.broker.register_task(t("a")).unwrap();
    let b = f.broker.register_task(t("b")).unwrap();
    let c = f.broker.register_task(t("c")).unwrap();

    let a_to_b = a.request(blocking("1", "b", question("q"))).unwrap().id; // owner b
    let b_to_c = b.request(req("2", "c", question("q"))).unwrap().id; // requester b
    drain(&b);
    drain(&c);
    f.broker.drain_events();

    assert_eq!(f.broker.retire_task(&t("b")).unwrap(), 2);
    assert_eq!(f.broker.retire_task(&t("b")).unwrap(), 0, "idempotent");

    assert_eq!(f.broker.thread(a_to_b).unwrap().status, RequestStatus::Unavailable);
    assert_eq!(f.broker.thread(b_to_c).unwrap().status, RequestStatus::Cancelled);

    let a_got = drain(&a);
    assert_eq!(a_got.len(), 1);
    assert_eq!(a_got[0].body, DeliveryBody::Closed(RequestStatus::Unavailable));
    let c_got = drain(&c);
    assert_eq!(c_got[0].body, DeliveryBody::Closed(RequestStatus::Cancelled));

    let ev = f.broker.drain_events();
    assert!(ev.contains(&Event::OwnerUnavailable {
        request: a_to_b,
        requester: t("a"),
        owner: t("b")
    }));
    assert!(
        ev.contains(&Event::Unblocked {
            task: t("a"),
            request: a_to_b
        }),
        "blocked requester is woken"
    );
    assert!(f.broker.blocked_on(&t("a")).is_empty());
    assert!(b.poll(1).is_err());
    assert_eq!(f.broker.open_requests_for_owner(&t("b")), vec![]);
}

#[test]
fn deadlines_time_out_and_notify_parent_and_both_sides() {
    let f = fx_with(Config {
        default_deadline_ms: 100,
        max_deadline_ms: 500,
        ..Config::default()
    });
    let a = f.broker.register_task(t("a")).unwrap();
    let b = f.broker.register_task(t("b")).unwrap();

    let slow = a.request(blocking("slow", "b", question("q"))).unwrap().id; // default 100
    let capped = a
        .request(SendRequest {
            deadline_ms: Some(10_000),
            ..req("cap", "b", question("q"))
        })
        .unwrap()
        .id; // clamped 500
    let quick = a
        .request(SendRequest {
            deadline_ms: Some(10),
            ..req("quick", "b", question("q"))
        })
        .unwrap()
        .id;
    drain(&b);
    f.broker.drain_events();

    f.clock.advance(10);
    assert_eq!(f.broker.sweep(), vec![quick]);
    f.clock.advance(90);
    assert_eq!(f.broker.sweep(), vec![slow]);
    assert_eq!(f.broker.sweep(), vec![], "sweep is idempotent");
    f.clock.advance(1_000);
    assert_eq!(f.broker.sweep(), vec![capped]);

    for id in [quick, slow, capped] {
        assert_eq!(f.broker.thread(id).unwrap().status, RequestStatus::TimedOut);
    }
    let ev = f.broker.drain_events();
    assert!(ev.contains(&Event::DeadlineExceeded {
        request: slow,
        requester: t("a"),
        owner: t("b")
    }));
    assert!(ev.contains(&Event::Unblocked {
        task: t("a"),
        request: slow
    }));
    // Both ends are told.
    assert_eq!(drain(&a).len(), 3);
    assert_eq!(drain(&b).len(), 3);
    assert_eq!(
        b.reply(k("late"), slow, ReplyPayload::new(ReplyKind::Resolve, "done")),
        Err(Error::RequestClosed {
            request: slow,
            status: RequestStatus::TimedOut
        })
    );
}

#[test]
fn dependency_wait_releases_on_resolution() {
    let f = fx();
    let a = f.broker.register_task(t("a")).unwrap();
    let b = f.broker.register_task(t("b")).unwrap();

    let id = a.request(blocking("r", "b", api())).unwrap().id;
    assert_eq!(a.blocked_on().unwrap(), vec![id]);
    assert_eq!(
        f.broker.drain_events(),
        vec![Event::Blocked {
            task: t("a"),
            request: id,
            on: t("b")
        }]
    );

    drain(&b);
    b.reply(k("acc"), id, ReplyPayload::new(ReplyKind::Accept, "")).unwrap();
    assert_eq!(a.blocked_on().unwrap(), vec![id], "accept keeps the wait");
    assert!(f.broker.drain_events().is_empty());

    b.reply(k("res"), id, ReplyPayload::resolve_with("", SHA, "ok"))
        .unwrap();
    assert!(a.blocked_on().unwrap().is_empty());
    assert_eq!(
        f.broker.drain_events(),
        vec![Event::Unblocked {
            task: t("a"),
            request: id
        }]
    );
}

#[test]
fn proposal_releases_wait_and_wait_on_can_resume_it() {
    let f = fx();
    let a = f.broker.register_task(t("a")).unwrap();
    let b = f.broker.register_task(t("b")).unwrap();
    let id = a.request(blocking("r", "b", api())).unwrap().id;
    drain(&b);
    b.reply(k("p"), id, ReplyPayload::new(ReplyKind::Propose, "alt"))
        .unwrap();
    assert!(a.blocked_on().unwrap().is_empty());
    assert_eq!(
        a.wait_on(id),
        Err(Error::NotWaitable {
            request: id,
            status: RequestStatus::Proposed
        })
    );
    a.reply(k("ok"), id, ReplyPayload::new(ReplyKind::Accept, "")).unwrap();
    a.wait_on(id).unwrap();
    a.wait_on(id).unwrap(); // idempotent
    assert_eq!(a.blocked_on().unwrap(), vec![id]);
    assert_eq!(b.wait_on(id), Err(Error::NotRequester(id)));
}

#[test]
fn dependency_cycles_are_rejected_before_blocking() {
    let f = fx();
    let a = f.broker.register_task(t("a")).unwrap();
    let b = f.broker.register_task(t("b")).unwrap();
    let c = f.broker.register_task(t("c")).unwrap();

    a.request(blocking("1", "b", question("q"))).unwrap();
    b.request(blocking("2", "c", question("q"))).unwrap();
    f.broker.drain_events();

    // c -> a would close a -> b -> c -> a.
    let err = c.request(blocking("3", "a", question("q"))).unwrap_err();
    assert_eq!(err, Error::DependencyCycle(vec![t("c"), t("a"), t("b"), t("c")]));
    assert_eq!(
        f.broker.threads().len(),
        2,
        "rejected request leaves no exchange behind"
    );
    assert!(a.poll(10).unwrap().is_empty(), "and nothing was delivered");
    assert!(f.broker.drain_events().is_empty());
    assert!(c.blocked_on().unwrap().is_empty());

    // Direct two-party cycle.
    let err = b.request(blocking("4", "a", question("q"))).unwrap_err();
    assert_eq!(err, Error::DependencyCycle(vec![t("b"), t("a"), t("b")]));

    // A non-blocking request in the same direction is fine and creates no wait.
    c.request(req("5", "a", question("fyi"))).unwrap();
    assert!(c.blocked_on().unwrap().is_empty());

    // wait_on on that request is the same check.
    let fyi = f.broker.open_requests_from(&t("c"))[0].id;
    assert!(matches!(c.wait_on(fyi), Err(Error::DependencyCycle(_))));
}

#[test]
fn cycle_clears_once_the_chain_is_resolved() {
    let f = fx();
    let a = f.broker.register_task(t("a")).unwrap();
    let b = f.broker.register_task(t("b")).unwrap();
    let first = a.request(blocking("1", "b", question("q"))).unwrap().id;
    assert!(b.request(blocking("2", "a", question("q"))).is_err());
    drain(&b);
    b.reply(k("p"), first, ReplyPayload::new(ReplyKind::Resolve, "done"))
        .unwrap();
    b.request(blocking("2", "a", question("q"))).unwrap();
}

#[test]
fn closed_exchanges_are_evicted_when_the_retention_cap_is_hit() {
    let f = fx_with(Config {
        max_threads: 2,
        ..Config::default()
    });
    let a = f.broker.register_task(t("a")).unwrap();
    let b = f.broker.register_task(t("b")).unwrap();
    let first = a.request(req("1", "b", question("q"))).unwrap().id;
    let second = a.request(req("2", "b", question("q"))).unwrap().id;
    assert_eq!(
        a.request(req("3", "b", question("q"))),
        Err(Error::ThreadLimit { max: 2 })
    );

    drain(&b);
    b.reply(k("p"), first, ReplyPayload::new(ReplyKind::Resolve, "ok"))
        .unwrap();
    let third = a.request(req("3", "b", question("q"))).unwrap().id;
    assert!(f.broker.thread(first).is_none());
    assert!(f.broker.thread(second).is_some());
    assert!(f.broker.thread(third).is_some());
    assert_eq!(f.broker.stats().threads, 2);
    assert_eq!(a.status(first), Err(Error::UnknownRequest(first)));
}

#[test]
fn task_limit_and_event_queue_bounds() {
    let f = fx_with(Config {
        max_tasks: 2,
        max_events: 2,
        ..Config::default()
    });
    let a = f.broker.register_task(t("a")).unwrap();
    f.broker.register_task(t("b")).unwrap();
    assert_eq!(f.broker.register_task(t("c")).err(), Some(Error::TaskLimit { max: 2 }));
    a.request(blocking("1", "b", question("q"))).unwrap();
    a.request(blocking("2", "b", question("q"))).unwrap();
    a.request(blocking("3", "b", question("q"))).unwrap();
    assert_eq!(f.broker.drain_events().len(), 2);
    assert_eq!(f.broker.stats().dropped_events, 1);
}

#[test]
fn parent_can_inspect_by_owner_and_requester() {
    let f = fx();
    let a = f.broker.register_task(t("a")).unwrap();
    let b = f.broker.register_task(t("b")).unwrap();
    let id = a.request(req("1", "b", api())).unwrap().id;
    let other = a.request(req("2", "b", question("q"))).unwrap().id;
    drain(&b);
    b.reply(k("p"), other, ReplyPayload::new(ReplyKind::Resolve, "ok"))
        .unwrap();

    let owned = f.broker.open_requests_for_owner(&t("b"));
    assert_eq!(owned.iter().map(|v| v.id).collect::<Vec<_>>(), vec![id]);
    assert_eq!(owned[0].requester, t("a"));
    assert!(owned[0].delivered);
    assert_eq!(f.broker.open_requests_from(&t("a")).len(), 1);
    assert_eq!(
        f.broker.stats(),
        Stats {
            tasks: 2,
            active_tasks: 2,
            threads: 2,
            open_threads: 1,
            dropped_events: 0
        }
    );
}

#[test]
fn two_workers_agree_on_an_api_across_threads() {
    // Acceptance shape from PLAN 21.3.6: consumer asks, owner accepts and resolves with a commit,
    // consumer unblocks and sees the pinned commit.
    let f = fx();
    let consumer = f.broker.register_task(t("consumer")).unwrap();
    let owner = f.broker.register_task(t("owner")).unwrap();

    let owner_thread = std::thread::spawn(move || {
        let mut seen = None;
        for _ in 0..10_000 {
            let got = owner.poll(8).unwrap();
            for d in got {
                let DeliveryBody::Request {
                    payload: RequestPayload::ApiChange(c),
                    ..
                } = &d.body
                else {
                    continue;
                };
                assert_eq!(d.from, Origin::Task(t("consumer")));
                owner
                    .reply(k("acc"), d.id, ReplyPayload::new(ReplyKind::Accept, ""))
                    .unwrap();
                owner
                    .reply(
                        k("res"),
                        d.id,
                        ReplyPayload::resolve_with("done", SHA, format!("{} ok", c.acceptance_check)),
                    )
                    .unwrap();
                owner.ack(&[d.id]).unwrap();
                seen = Some(d.id);
            }
            if seen.is_some() {
                return seen;
            }
            std::thread::yield_now();
        }
        None
    });

    let id = consumer.request(blocking("need-apply", "owner", api())).unwrap().id;
    assert_eq!(owner_thread.join().unwrap(), Some(id));

    assert!(consumer.blocked_on().unwrap().is_empty());
    let got = drain(&consumer);
    let DeliveryBody::Reply(last) = &got.last().unwrap().body else {
        panic!("expected reply")
    };
    assert_eq!(last.kind, ReplyKind::Resolve);
    assert_eq!(last.evidence.as_ref().unwrap().commit.as_deref(), Some(SHA));
    assert!(
        f.broker
            .drain_events()
            .iter()
            .any(|e| matches!(e, Event::Unblocked { .. }))
    );
}

#[test]
fn concurrent_senders_cannot_exceed_inbox_depth() {
    let f = fx_with(Config {
        max_inbox_depth: 5,
        max_open_requests_per_sender: 100,
        ..Config::default()
    });
    let target = f.broker.register_task(t("target")).unwrap();
    let handles: Vec<_> = (0..8)
        .map(|i| f.broker.register_task(t(&format!("s{i}"))).unwrap())
        .collect();
    let accepted: usize = std::thread::scope(|s| {
        let joins: Vec<_> = handles
            .iter()
            .map(|h| {
                s.spawn(move || {
                    (0..5)
                        .filter(|n| h.request(req(&format!("k{n}"), "target", question("q"))).is_ok())
                        .count()
                })
            })
            .collect();
        joins.into_iter().map(|j| j.join().unwrap()).sum()
    });
    assert_eq!(accepted, 5);
    assert_eq!(target.poll(100).unwrap().len(), 5);
}

#[test]
fn clones_of_a_handle_share_revocation() {
    let f = fx();
    let a = f.broker.register_task(t("a")).unwrap();
    let a2 = a.clone();
    f.broker.retire_task(&t("a")).unwrap();
    assert_eq!(a.poll(1), Err(Error::HandleRevoked));
    assert_eq!(a2.blocked_on(), Err(Error::HandleRevoked));
    assert_eq!(a2.cancel(MessageId::from_raw(9_999)), Err(Error::HandleRevoked));
}
