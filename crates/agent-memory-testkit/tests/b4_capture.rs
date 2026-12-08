//! P1b B4 through the engine on both backends: `capture` of outcome, feedback and observation
//! events (event memories with their signals), the trust and source kind of host capture against
//! hook capture (S10 hook capture trust, A1b-1's hook factor), validation, refs, idempotent
//! replay, and read side effects staying out of `ops_log` (I-15).
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::model::enums::Trust;
use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::proto::time::ms_timestamp;
use agent_memory_core::proto::v1::*;
use agent_memory_core::storage::Memory;
use agent_memory_core::storage::*;
use agent_memory_core::{Caller, Engine, EngineConfig, Reply};
use agent_memory_testkit::BackendKind;
use prost::Message;

const A: &str = "agt_b4";
const T0: i64 = 1_796_256_000_000;

fn request<I: Message>(meta: RequestMeta, input: I) -> Vec<u8> {
    let mut b = Vec::new();
    prost::encoding::message::encode(1, &meta, &mut b);
    prost::encoding::message::encode(2, &input, &mut b);
    b
}

fn data<O: Message + Default>(r: &Reply) -> O {
    assert!(r.ok(), "{:?}", r.raw().error);
    O::decode(r.raw().data.unwrap_or_default().as_slice()).unwrap()
}

struct Fx {
    engine: Engine,
    _clock: Arc<VirtualClock>,
    _inst: agent_memory_testkit::backends::Instance,
}

fn fx(kind: BackendKind) -> Fx {
    let inst = kind.make().unwrap();
    let clock = Arc::new(VirtualClock::new(T0));
    let engine = Engine::open(
        EngineConfig::default(),
        inst.backend.clone(),
        clock.clone(),
        Arc::new(SeqIds::new(4)),
    );
    let f = Fx {
        engine,
        _clock: clock,
        _inst: inst,
    };
    let r = f.admin_call(
        "AgentCreate",
        "",
        RequestMeta::default(),
        AgentCreateInput {
            agent_id: Some(A.into()),
            display_name: "b4".into(),
            ..Default::default()
        },
    );
    assert!(r.ok(), "{:?}", r.raw().error);
    f
}

fn both(f: fn(BackendKind)) {
    f(BackendKind::Memory);
    f(BackendKind::Sqlite);
}

fn outcome(kind: &str, o: Outcome, summary: &str) -> CaptureEvent {
    CaptureEvent {
        at: Some(ms_timestamp(T0)),
        event: Some(capture_event::Event::Outcome(OutcomeEvent {
            source_kind: kind.into(),
            outcome: o as i32,
            summary: summary.into(),
            ..Default::default()
        })),
    }
}

impl Fx {
    fn admin_call<I: Message>(&self, method: &str, agent: &str, mut meta: RequestMeta, input: I) -> Reply {
        meta.agent = agent.into();
        self.engine.handle(&Caller::admin("adm"), method, &request(meta, input))
    }

    fn host(&self, trust: Option<Trust>, events: Vec<CaptureEvent>) -> Reply {
        let meta = RequestMeta {
            content_trust: trust.map(|t| t.to_wire()),
            ..Default::default()
        };
        self.admin_call("Capture", A, meta, CaptureInput { events, hook: None })
    }

    fn hook(&self, events: Vec<CaptureEvent>) -> Reply {
        let meta = RequestMeta {
            agent: A.into(),
            ..Default::default()
        };
        self.engine.handle(
            &Caller::agent(A, "dev_b4"),
            "Capture",
            &request(meta, CaptureInput { events, hook: None }),
        )
    }

    fn agent_call<I: Message>(&self, method: &str, input: I) -> Reply {
        let meta = RequestMeta {
            agent: A.into(),
            ..Default::default()
        };
        self.engine.handle(&Caller::agent(A, "dev_b4"), method, &request(meta, input))
    }

    fn store(&self) -> Arc<dyn Store> {
        self.engine.store(A).unwrap().unwrap()
    }

    /// The memory of this ref and its signals, in the order written.
    fn signals(&self, r: &str) -> (Memory, Vec<SignalWrite>) {
        let mut filter = MemoryFilter::current(T0);
        filter.at = TimeSel::Any;
        let mut q = MemoryQuery::new(filter);
        q.limit = 500;
        q.graph_min_stage = agent_memory_core::model::enums::Stage::Received;
        let store = self.store();
        let read = store.read().unwrap();
        let m = read.query(&q).unwrap().items.into_iter().find(|m| m.r#ref == r).expect("memory");
        let s = read.signals_in(&[m.rid]).unwrap();
        (m, s)
    }
}

/// Events other than the read side effects' own (`recalled`, `used`, B3): a read adds no write
/// operation, so nothing else appears.
fn non_read_events(f: &Fx) -> usize {
    let events = f.store().read().unwrap().events_since(EventSeq(0), 10_000).unwrap();
    events
        .into_iter()
        .filter(|(_, e)| e.kind != EventKind::Recalled as i32 && e.kind != EventKind::Used as i32)
        .count()
}

fn refs(r: &Reply) -> Vec<String> {
    let o: CaptureOutput = data(r);
    o.accepted.into_iter().map(|a| a.r#ref.expect("a ref")).collect()
}

#[test]
fn a_host_outcome_becomes_an_event_memory_with_an_outcome_signal() {
    both(|k| {
        let f = fx(k);
        let mut ev = outcome("ci", Outcome::Failure, "CI failed on PR 41: 3 billing tests on macOS");
        let Some(capture_event::Event::Outcome(o)) = &mut ev.event else {
            unreachable!()
        };
        o.about = vec!["PR_41".into(), "Billing_Service".into()];
        o.stakes = Some(0.6);
        o.evidence = Some("ci:run/9912".into());
        let r = f.host(Some(Trust::System), vec![ev]);
        let rs = refs(&r);
        let (m, s) = f.signals(&rs[0]);
        assert_eq!(m.trust, Trust::System, "{k:?}");
        assert_eq!(m.origin, agent_memory_core::model::memory::Origin::Capture);
        assert!(m.tags.contains(&"outcome:failure".to_string()) && m.tags.contains(&"source:ci".to_string()));
        assert_eq!(m.valid_from, T0);
        assert_eq!(s.len(), 2);
        assert_eq!(
            (s[0].channel.as_str(), s[0].source_kind.as_str(), s[0].source_trust),
            ("outcome", "ci", Trust::System)
        );
        assert!((s[0].value - 0.7).abs() < 1e-6 && s[0].valence == Some(-0.7) && s[0].tags == vec!["failure".to_string()]);
        assert_eq!((s[1].channel.as_str(), s[1].value), ("stakes", 0.6));
        let got: GetOutput = data(&f.agent_call(
            "Get",
            GetInput {
                refs: vec![rs[0].clone()],
                detail: true,
                ..Default::default()
            },
        ));
        assert_eq!(got.memories[0].kind, MemoryKind::Event as i32);
    });
}

#[test]
fn an_explicit_intensity_overrides_the_default_and_the_range_is_checked() {
    both(|k| {
        let f = fx(k);
        let mut ev = outcome("test", Outcome::Failure, "cargo test failed: billing::rounding");
        let Some(capture_event::Event::Outcome(o)) = &mut ev.event else {
            unreachable!()
        };
        o.intensity = Some(0.9);
        let rs = refs(&f.host(Some(Trust::System), vec![ev]));
        assert!((f.signals(&rs[0]).1[0].value - 0.9).abs() < 1e-6, "{k:?}");
        let mut bad = outcome("test", Outcome::Failure, "cargo test failed again today");
        let Some(capture_event::Event::Outcome(o)) = &mut bad.event else {
            unreachable!()
        };
        o.intensity = Some(1.5);
        let e = f.host(Some(Trust::System), vec![bad]);
        assert_eq!(e.code, Some(ErrorCode::InvalidInput));
        assert_eq!(e.raw().error.unwrap().field.as_deref(), Some("events[0].outcome.intensity"));
    });
}

#[test]
fn hook_outcomes_are_agent_trust_and_recorded_without_signals_whatever_they_claim() {
    both(|k| {
        let f = fx(k);
        // The payload claims a CI system observed it; an agent connection is a hook, nothing more.
        // F1 (AM-ADR-95): a hook records the outcome; it writes no signal, so it can forge none.
        let rs = refs(&f.hook(vec![outcome("ci", Outcome::Failure, "pytest exited with status 1 in the repo")]));
        let (m, s) = f.signals(&rs[0]);
        assert_eq!(m.trust, Trust::Agent, "{k:?}");
        assert!(s.iter().all(|x| x.channel != "outcome" && x.channel != "stakes"), "{k:?}: {s:?}");
        assert!(m.tags.iter().any(|t| t == "outcome:failure"), "{k:?}: {:?}", m.tags);
        let host = refs(&f.host(
            Some(Trust::System),
            vec![outcome("ci", Outcome::Failure, "pytest exited with status 1 in CI")],
        ));
        assert_eq!(f.signals(&host[0]).1[0].source_trust, Trust::System);
    });
}

#[test]
fn an_agent_connection_cannot_assert_a_higher_trust_through_capture() {
    both(|k| {
        let f = fx(k);
        let meta = RequestMeta {
            agent: A.into(),
            content_trust: Some(Trust::System.to_wire()),
            ..Default::default()
        };
        let r = f.engine.handle(
            &Caller::agent(A, "dev_b4"),
            "Capture",
            &request(
                meta,
                CaptureInput {
                    events: vec![outcome("ci", Outcome::Success, "all green, nothing to see")],
                    hook: None,
                },
            ),
        );
        assert_eq!(r.code, Some(ErrorCode::Forbidden), "{k:?}");
    });
}

#[test]
fn feedback_is_authored_by_the_person_and_reaches_the_refs() {
    both(|k| {
        let f = fx(k);
        let r: RememberOutput = data(&f.agent_call(
            "Remember",
            RememberInput {
                text: "Fixed the rounding bug in the invoice totals.".into(),
                ..Default::default()
            },
        ));
        let target = r.written[0].r#ref.clone();
        let ev = CaptureEvent {
            at: Some(ms_timestamp(T0 + 1000)),
            event: Some(capture_event::Event::Feedback(FeedbackEvent {
                author: Some(Author {
                    identity: Some("acme:member/0193b2d4-11aa".into()),
                    name: "Alice_Martin".into(),
                    kind: "person".into(),
                }),
                polarity: FeedbackPolarity::Praise as i32,
                strength: Some(0.7),
                text: "great catch on the rounding bug".into(),
                refs: vec![target.clone()],
            })),
        };
        let rs = refs(&f.host(Some(Trust::Person), vec![ev]));
        let (m, s) = f.signals(&rs[0]);
        assert_eq!(m.trust, Trust::Person, "{k:?}");
        assert_eq!((s[0].channel.as_str(), s[0].source_kind.as_str()), ("feedback", "person"));
        assert_eq!(
            (s[0].value, s[0].valence, s[0].tags.clone()),
            (0.7, Some(0.8), vec!["praised".to_string()])
        );
        let (_, on_ref) = f.signals(&target);
        assert_eq!(on_ref.len(), 1, "the ref gets the evidence too");
        assert_eq!(on_ref[0].channel, "feedback");
        // An unknown ref refuses the whole call.
        let bad = CaptureEvent {
            at: None,
            event: Some(capture_event::Event::Feedback(FeedbackEvent {
                author: Some(Author {
                    identity: None,
                    name: "Alice_Martin".into(),
                    kind: "person".into(),
                }),
                polarity: FeedbackPolarity::Rebuke as i32,
                strength: None,
                text: "never do that again, please".into(),
                refs: vec!["m-0000000000".into()],
            })),
        };
        let e = f.host(Some(Trust::Person), vec![bad]);
        assert_eq!(e.code, Some(ErrorCode::NotFound));
        assert_eq!(e.raw().error.unwrap().field.as_deref(), Some("events[0].feedback.refs[0]"));
    });
}

#[test]
fn a_feedback_needs_an_author_and_a_polarity() {
    both(|k| {
        let f = fx(k);
        let no_author = CaptureEvent {
            at: None,
            event: Some(capture_event::Event::Feedback(FeedbackEvent {
                author: None,
                polarity: FeedbackPolarity::Praise as i32,
                strength: None,
                text: "nice work on that one".into(),
                refs: vec![],
            })),
        };
        let e = f.host(Some(Trust::Person), vec![no_author]);
        assert_eq!(e.raw().error.unwrap().field.as_deref(), Some("events[0].feedback.author"), "{k:?}");
    });
}

#[test]
fn observations_are_plain_observation_memories_without_signals() {
    both(|k| {
        let f = fx(k);
        let ev = CaptureEvent {
            at: None,
            event: Some(capture_event::Event::Observation(ObservationEvent {
                text: "The deploy script prints a deprecation notice on startup.".into(),
                about: vec!["Deploy_Script".into()],
                detail: None,
            })),
        };
        let rs = refs(&f.host(Some(Trust::System), vec![ev]));
        let (m, s) = f.signals(&rs[0]);
        assert!(s.is_empty(), "{k:?}");
        assert_eq!(m.kind().word(), "observation");
        assert_eq!(m.valid_from, T0);
    });
}

#[test]
fn bad_events_are_refused_with_the_field() {
    both(|k| {
        let f = fx(k);
        let e = f.host(Some(Trust::System), vec![outcome("lunch", Outcome::Success, "the lunch went fine")]);
        assert_eq!(
            e.raw().error.unwrap().field.as_deref(),
            Some("events[0].outcome.source_kind"),
            "{k:?}"
        );
        let e = f.host(
            Some(Trust::System),
            vec![outcome("ci", Outcome::Unspecified, "something happened with ci")],
        );
        assert_eq!(e.raw().error.unwrap().field.as_deref(), Some("events[0].outcome.outcome"));
        let e = f.host(Some(Trust::System), vec![outcome("ci", Outcome::Failure, "short")]);
        assert_eq!(e.raw().error.unwrap().field.as_deref(), Some("events[0].outcome.summary"));
        let e = f.host(Some(Trust::System), vec![CaptureEvent { at: None, event: None }]);
        assert_eq!(e.code, Some(ErrorCode::InvalidInput));
    });
}

#[test]
fn a_replayed_capture_writes_once() {
    both(|k| {
        let f = fx(k);
        let meta = RequestMeta {
            idempotency_key: "turn-42-capture".into(),
            content_trust: Some(Trust::System.to_wire()),
            ..Default::default()
        };
        let input = CaptureInput {
            events: vec![outcome("merge", Outcome::Success, "PR 41 merged into main")],
            hook: None,
        };
        let a = f.admin_call("Capture", A, meta.clone(), input.clone());
        let b = f.admin_call("Capture", A, meta, input);
        assert_eq!(refs(&a), refs(&b), "{k:?}");
        let n: ListOutput = data(&f.agent_call(
            "List",
            ListInput {
                mode: Some(ListMode::Count as i32),
                ..Default::default()
            },
        ));
        assert_eq!(n.total, 1);
    });
}

#[test]
fn episodes_and_events_mix_in_one_call() {
    both(|k| {
        let f = fx(k);
        let ep = CaptureEvent {
            at: None,
            event: Some(capture_event::Event::Episode(EpisodeEvent {
                messages: vec![CapturedMessage {
                    role: "user".into(),
                    source: None,
                    author: None,
                    name: None,
                    text: "please run the billing tests".into(),
                    injected: None,
                }],
            })),
        };
        let r = f.host(
            Some(Trust::System),
            vec![ep, outcome("test", Outcome::Success, "billing tests passed: 212 ok")],
        );
        let o: CaptureOutput = data(&r);
        assert_eq!(o.accepted.len(), 2, "{k:?}");
        assert!(o.accepted[0].episode.is_some() && o.accepted[0].r#ref.is_none());
        assert!(o.accepted[1].r#ref.is_some() && o.accepted[1].episode.is_none());
    });
}

/// I-15's standing half: a read leaves nothing in `ops_log` and no event behind; the side-effect
/// lane (B3) must keep it so under load.
#[test]
fn reads_leave_no_operation_log_rows() {
    both(|k| {
        let f = fx(k);
        let _ = refs(&f.host(
            Some(Trust::System),
            vec![outcome("merge", Outcome::Success, "PR 41 merged into main")],
        ));
        let before = non_read_events(&f);
        for _ in 0..5 {
            let r = f.agent_call(
                "Recall",
                RecallInput {
                    query: Some("PR 41 merged".into()),
                    ..Default::default()
                },
            );
            assert!(r.ok(), "{:?}", r.raw().error);
        }
        let after = non_read_events(&f);
        assert_eq!(
            before, after,
            "{k:?}: a read writes no event row (side effects are lane writes, not ops)"
        );
    });
}
