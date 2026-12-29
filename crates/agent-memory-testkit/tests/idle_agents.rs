//! A server with many quiet agents: its background threads find new work without asking each store again and again.
#![forbid(unsafe_code)]

use std::sync::Arc;
use std::time::Duration;

use agent_memory_core::pipeline::due::Due;
use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::proto::time::timestamp_ms;
use agent_memory_core::proto::v1::*;
use agent_memory_core::runtime::workers::PipelinePool;
use agent_memory_core::storage::JobKind;
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_testkit::backends::{BackendKind, Instance};
use prost::Message;

const T0: i64 = 1_772_355_600_000;
const EXTRACT: [JobKind; 1] = [JobKind::Extract];

fn call<I: Message, O: Message + Default>(engine: &Engine, caller: &Caller, method: &str, agent: &str, input: I) -> O {
    let meta = RequestMeta {
        agent: agent.into(),
        ..Default::default()
    };
    let mut b = Vec::new();
    prost::encoding::message::encode(1, &meta, &mut b);
    prost::encoding::message::encode(2, &input, &mut b);
    let r = engine.handle(caller, method, &b);
    assert!(r.ok(), "{method} failed: {:?}", r.raw().error);
    O::decode(r.raw().data.unwrap_or_default().as_slice()).unwrap()
}

fn create(engine: &Engine, agent: &str) {
    let input = AgentCreateInput {
        agent_id: Some(agent.into()),
        display_name: agent.into(),
        ..Default::default()
    };
    call::<_, AgentCreateOutput>(engine, &Caller::admin("adm"), "AgentCreate", "", input);
}

fn office(agents: &[&str]) -> (Arc<Engine>, Arc<VirtualClock>, Instance) {
    let made = BackendKind::Sqlite.make().unwrap();
    let clock = Arc::new(VirtualClock::new(T0));
    let ids = Arc::new(SeqIds::new(3));
    let cfg = EngineConfig {
        extract_jobs: true,
        ..Default::default()
    };
    let engine = Engine::open(cfg, made.backend.clone(), clock.clone(), ids);
    agents.iter().for_each(|a| create(&engine, a));
    (Arc::new(engine), clock, made)
}

/// Somebody talks to the agent: there is a conversation to learn from.
fn talk(engine: &Engine, agent: &str) {
    let said = CapturedMessage {
        role: "user".into(),
        text: "The warehouse deploys run every Friday.".into(),
        ..Default::default()
    };
    let event = CaptureEvent {
        at: None,
        event: Some(capture_event::Event::Episode(EpisodeEvent { messages: vec![said] })),
    };
    call::<_, CaptureOutput>(
        engine,
        &Caller::agent(agent, "dev"),
        "Capture",
        agent,
        CaptureInput {
            events: vec![event],
            hook: None,
        },
    );
}

fn claim(engine: &Engine, agent: &str) -> Job {
    let input = ExtractClaimInput {
        worker: "test".into(),
        agents: vec![agent.into()],
        lease_ms: Some(120_000),
        ..Default::default()
    };
    let out: ExtractClaimOutput = call(engine, &Caller::admin("adm"), "ExtractClaim", "", input);
    assert_eq!(out.jobs.len(), 1);
    out.jobs.into_iter().next().unwrap()
}

/// The agent's store is taken away and given back, and `meanwhile` happens in between.
fn away(engine: &Engine, agent: &str, meanwhile: impl FnOnce()) {
    let stores = engine.store_manager();
    let (record, _) = stores.active(&agent.to_string()).unwrap().unwrap();
    let path = stores.backend().detach(&record.id).unwrap();
    engine.invalidate_store(&record.agent);
    meanwhile();
    stores.backend().attach(&path, None).unwrap();
    engine.invalidate_store(&record.agent);
}

/// Lets eleven minutes pass, after which every quiet store is closed.
fn quiet(engine: &Engine, clock: &VirtualClock) {
    engine.close_idle_stores();
    clock.advance(11 * 60_000).unwrap();
    engine.close_idle_stores();
}

#[test]
fn only_agents_with_work_are_asked() {
    let (engine, clock, _made) = office(&["a", "b"]);
    let mut due = Due::default();
    let mut agents = || due.agents(&engine, &EXTRACT).unwrap();
    assert_eq!(agents(), [""; 0]);

    quiet(&engine, &clock);
    assert_eq!(engine.open_stores(), 0);
    assert_eq!(agents(), [""; 0]);
    assert_eq!(engine.open_stores(), 0, "a store was opened for nothing");

    // New work is seen at once, and again until somebody takes it.
    talk(&engine, "b");
    assert_eq!(agents(), ["b"]);
    assert_eq!(agents(), ["b"]);
    claim(&engine, "b");
    assert_eq!(agents(), [""; 0]);
    clock.advance(119_999).unwrap();
    assert_eq!(agents(), [""; 0]);
    clock.advance(1).unwrap();
    assert_eq!(agents(), ["b"], "the lease has ended, and nobody wrote");

    // What failed is due again when its next try is.
    let job = claim(&engine, "b");
    let fail = ExtractFailInput {
        job: job.job,
        lease: job.lease,
        error: "no answer".into(),
        retryable: true,
    };
    let failed: ExtractFailOutput = call(&engine, &Caller::admin("adm"), "ExtractFail", "", fail);
    assert_eq!(failed.state, "ready");
    let wait = timestamp_ms(&failed.next_attempt_at.unwrap()) - engine.now();
    assert_eq!(agents(), [""; 0]);
    clock.advance(wait).unwrap();
    assert_eq!(agents(), ["b"]);

    // An agent that is new since the last look.
    create(&engine, "c");
    talk(&engine, "c");
    assert_eq!(agents(), ["b", "c"]);

    // One that was away for a while.
    away(&engine, "b", || assert_eq!(agents(), ["c"]));
    assert_eq!(agents(), ["b", "c"]);
}

#[test]
fn the_sweep_opens_no_store_that_has_nothing_to_do() {
    let (engine, clock, _made) = office(&["quiet", "busy"]);
    let pool = PipelinePool::start(engine.clone(), 1, |a, e| panic!("round of {a} failed: {e}"));
    let sweep = || {
        let before = pool.rounds();
        pool.sweep();
        assert!(pool.idle(Duration::from_secs(10)));
        pool.rounds() - before
    };
    pool.first_touch("quiet");
    pool.first_touch("busy");
    assert!(pool.idle(Duration::from_secs(10)));
    assert_eq!(sweep(), 0);

    // Nobody told the pool about this write.
    let remember = |text: &str| {
        let input = RememberInput {
            text: text.into(),
            ..Default::default()
        };
        call::<_, RememberOutput>(&engine, &Caller::agent("busy", "dev"), "Remember", "busy", input);
    };
    remember("The staging database runs on port 5433.");
    assert!(sweep() > 0);

    // The memory's vector stays to be made, which nobody here can do.
    quiet(&engine, &clock);
    assert_eq!(engine.open_stores(), 1, "the one with a job stays open");
    assert_eq!(sweep(), 0);
    remember("The staging database moved to port 5434.");
    assert!(sweep() > 0);
    assert_eq!(engine.open_stores(), 1, "the quiet one was not opened");

    // One whose store was away when its job came up.
    remember("The staging database has a copy on port 5435.");
    away(&engine, "busy", || assert_eq!(sweep(), 0));
    assert!(sweep() > 0);
}
