//! The background runtime (P1a A2): the worker pool's fairness, back-pressure, rate limits on the
//! virtual clock, job priorities, and lane slicing under foreground load.
#![forbid(unsafe_code)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::proto::v1::*;
use agent_memory_core::runtime::backpressure::Thresholds;
use agent_memory_core::runtime::lanes::{Lanes, Priority};
use agent_memory_core::runtime::ratelimit::RateConfig;
use agent_memory_core::runtime::workers::PipelinePool;
use agent_memory_core::storage::{Backend, JobKind, NewJob, NewStore, Store};
use agent_memory_core::{Caller, Engine, EngineConfig, Reply};
use agent_memory_store_memory::MemoryBackend;
use prost::Message;

const T0: i64 = 1_772_355_600_000;

fn request<I: Message>(meta: RequestMeta, input: I) -> Vec<u8> {
    let mut b = Vec::new();
    prost::encoding::message::encode(1, &meta, &mut b);
    prost::encoding::message::encode(2, &input, &mut b);
    b
}

fn engine_with(cfg: EngineConfig, agents: &[&str]) -> (Arc<Engine>, Arc<VirtualClock>) {
    let clock = Arc::new(VirtualClock::new(T0));
    let engine = Arc::new(Engine::open(
        cfg,
        Arc::new(MemoryBackend::new()),
        clock.clone(),
        Arc::new(SeqIds::new(3)),
    ));
    for a in agents {
        let r = engine.handle(
            &Caller::admin("adm"),
            "AgentCreate",
            &request(
                RequestMeta::default(),
                AgentCreateInput {
                    agent_id: Some((*a).into()),
                    display_name: (*a).into(),
                    ..Default::default()
                },
            ),
        );
        assert!(r.ok(), "{:?}", r.raw().error);
    }
    (engine, clock)
}

fn remember_as(engine: &Engine, caller: &Caller, agent: &str, session: Option<&str>, text: &str) -> Reply {
    let meta = RequestMeta {
        agent: agent.into(),
        session: session.map(|s| Session {
            id: s.into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    engine.handle(
        caller,
        "Remember",
        &request(
            meta,
            RememberInput {
                text: text.into(),
                ..Default::default()
            },
        ),
    )
}

fn agent_caller(a: &str) -> Caller {
    Caller::agent(a, format!("dev_{a}"))
}

fn pending(engine: &Engine, agent: &str) -> u64 {
    let store = engine.store(agent).unwrap().unwrap();
    let n = store.read().unwrap().pipeline_depth().unwrap().pending_memories;
    n
}

#[test]
fn a_flooding_agent_does_not_starve_the_others() {
    let agents = ["flood", "b", "c", "d"];
    let (engine, _clock) = engine_with(EngineConfig::default(), &agents);
    for i in 0..640 {
        let r = remember_as(&engine, &agent_caller("flood"), "flood", None, &format!("flood memory number {i}"));
        assert!(r.ok(), "{:?}", r.raw().error);
    }
    for a in &agents[1..] {
        for i in 0..5 {
            assert!(remember_as(&engine, &agent_caller(a), a, None, &format!("{a} small memory {i}")).ok());
        }
    }
    // One worker: every turn is one agent's round, so fairness is the queue's order.
    let pool = PipelinePool::start(engine.clone(), 1, |a, e| panic!("round of {a} failed: {e}"));
    for a in &agents {
        pool.notify(a);
    }
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut flood_left_when_small_done = None;
    while Instant::now() < deadline {
        let small_done = agents[1..].iter().all(|a| pending(&engine, a) == 0);
        if small_done {
            flood_left_when_small_done = Some(pending(&engine, "flood"));
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let left = flood_left_when_small_done.expect("the small agents finished");
    assert!(
        left > 300,
        "the flood still had {left} of 640 memories in flight when the others finished"
    );
    assert!(pool.idle(Duration::from_secs(60)));
    assert_eq!(pending(&engine, "flood"), 0, "and the flood finishes too");
    pool.stop();
}

#[test]
fn notifications_during_a_round_run_the_agent_again() {
    let (engine, _clock) = engine_with(EngineConfig::default(), &["a"]);
    let pool = PipelinePool::start(engine.clone(), 2, |a, e| panic!("round of {a} failed: {e}"));
    for i in 0..30 {
        assert!(remember_as(&engine, &agent_caller("a"), "a", None, &format!("memory {i}")).ok());
        pool.notify("a");
    }
    assert!(pool.idle(Duration::from_secs(30)));
    assert_eq!(pending(&engine, "a"), 0);
    pool.stop();
}

#[test]
fn a_restart_reclaims_the_leases_the_old_process_held() {
    let (engine, _clock) = engine_with(EngineConfig::default(), &["a"]);
    assert!(remember_as(&engine, &agent_caller("a"), "a", None, "interrupted work").ok());
    // The old process claimed the job and died: the lease is live for 60 s.
    let store = engine.store("a").unwrap().unwrap();
    let a = "a".to_string();
    let leased = engine
        .lanes()
        .submit(&a, store.clone(), Priority::Pipeline, |txn| {
            Ok(txn.claim("engine", &[JobKind::Encode], T0, 60_000, 8)?)
        })
        .unwrap()
        .0;
    assert_eq!(leased.len(), 1);
    assert_eq!(pending(&engine, "a"), 1);
    let pool = PipelinePool::start(engine.clone(), 1, |a, e| panic!("round of {a} failed: {e}"));
    pool.first_touch("a");
    assert!(pool.idle(Duration::from_secs(10)));
    assert_eq!(pending(&engine, "a"), 0, "the job ran at once, not after its lease expired");
    pool.stop();
}

#[test]
fn back_pressure_by_pending_jobs() {
    let cfg = EngineConfig {
        backpressure: Thresholds {
            warn: 3,
            low_priority: 5,
            all: 8,
        },
        ..Default::default()
    };
    let (engine, _clock) = engine_with(cfg, &["a"]);
    let agent = agent_caller("a");
    let capture = |engine: &Engine| {
        engine.handle(
            &agent,
            "Capture",
            &request(
                RequestMeta {
                    agent: "a".into(),
                    ..Default::default()
                },
                CaptureInput {
                    events: vec![CaptureEvent {
                        event: Some(capture_event::Event::Episode(EpisodeEvent {
                            messages: vec![CapturedMessage {
                                role: "user".into(),
                                text: "hello there".into(),
                                ..Default::default()
                            }],
                        })),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            ),
        )
    };
    for i in 0..4 {
        let r = remember_as(&engine, &agent, "a", None, &format!("fill number {i}"));
        assert!(r.ok(), "{i}: {:?}", r.raw().error);
    }
    let r = remember_as(&engine, &agent, "a", None, "warned already");
    let w = r.raw().meta.unwrap().warnings;
    assert!(w.contains(&"pipeline_backlog".to_string()), "past the first threshold: {w:?}");
    // 5 jobs are waiting: an episode capture is still accepted at the threshold, refused past it.
    assert!(capture(&engine).ok());
    let r = remember_as(&engine, &agent, "a", None, "sixth memory");
    assert!(r.ok());
    let c = capture(&engine);
    assert_eq!(c.code, Some(ErrorCode::Busy));
    assert!(c.raw().error.unwrap().retry_after_ms.is_some());
    // Remember holds on until the top threshold.
    assert!(remember_as(&engine, &agent, "a", None, "seventh memory").ok());
    assert!(remember_as(&engine, &agent, "a", None, "eighth memory").ok());
    assert!(remember_as(&engine, &agent, "a", None, "ninth memory").ok());
    let r = remember_as(&engine, &agent, "a", None, "tenth memory");
    assert_eq!(r.code, Some(ErrorCode::Busy), "{:?}", r.raw().error);
    // The principal is always accepted: an admin acting as the person.
    let by_admin = engine.handle(
        &Caller::admin("adm"),
        "Remember",
        &request(
            RequestMeta {
                agent: "a".into(),
                ..Default::default()
            },
            RememberInput {
                text: "from the principal".into(),
                ..Default::default()
            },
        ),
    );
    assert!(by_admin.ok(), "{:?}", by_admin.raw().error);
    // Draining the pipeline lifts the pressure.
    agent_memory_core::pipeline::run_pending(&engine, &"a".to_string(), true).unwrap();
    let r = remember_as(&engine, &agent, "a", None, "after the drain");
    assert!(r.ok(), "{:?}", r.raw().error);
}

#[test]
fn rate_limits_per_agent_and_per_session_on_the_virtual_clock() {
    let cfg = EngineConfig {
        rate_limits: Some(RateConfig::default()),
        ..Default::default()
    };
    let (engine, clock) = engine_with(cfg, &["a", "b"]);
    let a = agent_caller("a");
    // One session spends its burst of 100 and is told when to come back.
    for i in 0..100 {
        let r = remember_as(&engine, &a, "a", Some("s1"), &format!("s1 memory {i}"));
        assert!(r.ok(), "{i}: {:?}", r.raw().error);
    }
    let r = remember_as(&engine, &a, "a", Some("s1"), "one too many");
    assert_eq!(r.code, Some(ErrorCode::Busy));
    assert_eq!(r.raw().error.unwrap().retry_after_ms, Some(100));
    // A sibling session is not starved by it.
    let r = remember_as(&engine, &a, "a", Some("s2"), "a sibling session");
    assert!(r.ok(), "{:?}", r.raw().error);
    // Another agent has its own bucket.
    assert!(remember_as(&engine, &agent_caller("b"), "b", Some("s1"), "other agent").ok());
    // The clock moves: one token every 100 ms for the session.
    clock.advance(100).unwrap();
    assert!(remember_as(&engine, &a, "a", Some("s1"), "after 100 ms").ok());
    assert_eq!(
        remember_as(&engine, &a, "a", Some("s1"), "once again now").code,
        Some(ErrorCode::Busy)
    );
    // Reads are never limited.
    let get = engine.handle(
        &a,
        "List",
        &request(
            RequestMeta {
                agent: "a".into(),
                ..Default::default()
            },
            ListInput::default(),
        ),
    );
    assert!(get.ok());
}

#[test]
fn jobs_run_by_salience_and_person_source() {
    use agent_memory_core::model::enums::Trust;
    use agent_memory_core::pipeline::jobs::priority;
    assert_eq!(priority(0.0, Trust::Agent), 100);
    assert_eq!(priority(1.0, Trust::Agent), 900);
    assert_eq!(priority(0.5, Trust::Person), 600);
    assert_eq!(priority(1.0, Trust::Admin), 1000);
    assert_eq!(priority(f32::NAN, Trust::External), 100);
    // A person's memory is claimed before an agent's that arrived earlier.
    let (engine, _clock) = engine_with(EngineConfig::default(), &["a"]);
    assert!(remember_as(&engine, &agent_caller("a"), "a", None, "the agent's note").ok());
    let by_admin = engine.handle(
        &Caller::admin("adm"),
        "Remember",
        &request(
            RequestMeta {
                agent: "a".into(),
                content_trust: Some(agent_memory_core::proto::v1::Trust::Person as i32),
                ..Default::default()
            },
            RememberInput {
                text: "what the person said".into(),
                ..Default::default()
            },
        ),
    );
    assert!(by_admin.ok(), "{:?}", by_admin.raw().error);
    let store = engine.store("a").unwrap().unwrap();
    let a = "a".to_string();
    let claimed = engine
        .lanes()
        .submit(&a, store.clone(), Priority::Pipeline, |txn| {
            Ok(txn.claim("w", &[JobKind::Encode], T0, 1000, 1)?)
        })
        .unwrap()
        .0;
    let m = {
        let r = store.read().unwrap();
        let rid = agent_memory_core::pipeline::jobs::parse_target(&claimed[0].target).unwrap();
        r.memories(&[rid]).unwrap().remove(0)
    };
    assert_eq!(m.text, "what the person said");
}

fn plain_store() -> Arc<dyn Store> {
    let b = MemoryBackend::new();
    let id = b
        .create(&NewStore {
            store_id: "st-agt".into(),
            agent: "agt".into(),
            display_name: "a".into(),
            settings: vec![],
            created_at: 0,
        })
        .unwrap();
    b.open(&id).unwrap()
}

fn job(n: u64) -> NewJob {
    NewJob {
        kind: JobKind::Encode,
        target: format!("m:{n}"),
        priority: 1,
        next_attempt_at: 0,
    }
}

/// A foreground acknowledgement waits for at most one short background slice, however long the
/// background batch is (storage §7.3).
#[test]
fn foreground_acks_wait_for_one_slice_not_the_whole_background_batch() {
    use agent_memory_core::runtime::commit_pool::CommitPool;
    let s = plain_store();
    let lanes = Arc::new(Lanes::new(4096, 64, Arc::new(CommitPool::new(4))));
    let agent = "agt".to_string();
    // 150 background items of 2 ms each: 300 ms in all.
    let bg = {
        let (lanes, s, agent) = (lanes.clone(), s.clone(), agent.clone());
        std::thread::spawn(move || {
            lanes.submit_sliced(&agent, s, Priority::Pipeline, (0..150u64).collect(), |txn, n| {
                std::thread::sleep(Duration::from_millis(2));
                Ok(txn.enqueue(&[job(n)])?)
            })
        })
    };
    std::thread::sleep(Duration::from_millis(40));
    let mut worst = Duration::ZERO;
    for n in 1000..1010u64 {
        let t = Instant::now();
        lanes
            .submit(&agent, s.clone(), Priority::Ack, move |txn| Ok(txn.enqueue(&[job(n)])?))
            .unwrap();
        worst = worst.max(t.elapsed());
        std::thread::sleep(Duration::from_millis(10));
    }
    let (results, _) = bg.join().unwrap().unwrap();
    assert_eq!(results.len(), 150, "every background item ran once");
    let ready = s.read().unwrap().pipeline_depth().unwrap().ready_jobs;
    assert_eq!(ready, 160);
    assert!(
        worst < Duration::from_millis(60),
        "a foreground ack waited {worst:?} behind a 300 ms background batch"
    );
    assert!(
        lanes.stats().batches > 10,
        "the background work was cut into slices: {:?}",
        lanes.stats()
    );
}

#[test]
fn a_failing_slice_keeps_the_committed_ones_and_reports_the_error() {
    use agent_memory_core::runtime::commit_pool::CommitPool;
    let s = plain_store();
    let lanes = Lanes::new(64, 64, Arc::new(CommitPool::new(2)));
    let agent = "agt".to_string();
    let r = lanes.submit_sliced(&agent, s.clone(), Priority::Pipeline, vec![1u64, 2, 3], |txn, n| {
        txn.enqueue(&[job(n)])?;
        if n == 3 {
            return Err(agent_memory_core::ApiError::invalid("x", "item 3 fails"));
        }
        Ok(n)
    });
    assert!(r.is_err());
    // The failing item's batch part rolled back together with its predecessors in that batch
    // (one batch here); nothing half-written stays.
    let ready = s.read().unwrap().pipeline_depth().unwrap().ready_jobs;
    assert_eq!(ready, 0);
}
