//! Audit fix 3: an extraction's local ids (`cN`, `nN`) are stored with the claimed job and resolved
//! by stable ids at submit, so a restart or a retry between claim and submit never supersedes the
//! wrong memory (a purged rid may be reused by SQLite). Recorded outputs only; no model is called.
#![forbid(unsafe_code)]

use std::sync::atomic::AtomicUsize;
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_memory_core::model::enums::Status;
use agent_memory_core::pipeline::PipelineControl;
use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::proto::time::ms_timestamp;
use agent_memory_core::proto::v1::{
    capture_event, CaptureEvent, CaptureInput, CaptureRequest, CapturedMessage, EpisodeEvent, ExtractSubmitInput, ExtractSubmitRequest,
    ExtractorId, MemoryKind, RememberInput, RememberRequest, RequestMeta, Session as WireSession, Trust as WireTrust,
};
use agent_memory_core::storage::*;
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_extract::{Extractor, RecordedExtractor, Request, Response, Usage, Worker};
use agent_memory_testkit::backends::TempDir;
use agent_memory_testkit::BackendKind;
use prost::Message;
use serde_json::Value;
use std::sync::atomic::Ordering;

const T0: i64 = 1_796_256_000_000; // 2026-12-03
const AGENT: &str = "agt";

fn fixture() -> Value {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/extraction_episodes.json");
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

/// Answers from the hand-written outputs, found by the episode's first message.
struct Fixture {
    episodes: Vec<Value>,
    calls: AtomicUsize,
}

impl Extractor for Fixture {
    fn id(&self) -> (String, String) {
        ("fixture-model".into(), "1".into())
    }
    fn extract(&self, req: &Request) -> Result<Response, agent_memory_extract::Error> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let input: Value = serde_json::from_str(req.input_json).unwrap();
        let first = input["messages"][0]["text"].as_str().unwrap();
        let ep = self
            .episodes
            .iter()
            .find(|e| e["messages"][0]["text"] == first)
            .expect("a fixture for the episode");
        Ok(Response {
            payload: ep["output"].to_string(),
            model: "fixture-model".into(),
            version: "1".into(),
            usage: Usage {
                input_tokens: 100,
                output_tokens: 50,
            },
        })
    }
}

struct Fx {
    clock: Arc<VirtualClock>,
    engine: Engine,
    backend: Arc<dyn Backend>,
    _dir: Option<TempDir>,
}

fn fx(kind: BackendKind) -> Fx {
    fx_with(kind, |_| {})
}

fn fx_with(kind: BackendKind, tweak: impl FnOnce(&mut EngineConfig)) -> Fx {
    let inst = kind.make().unwrap();
    let mut cfg = EngineConfig {
        extract_jobs: true,
        commit_threads: 2,
        ..EngineConfig::default()
    };
    tweak(&mut cfg);
    let clock = Arc::new(VirtualClock::new(T0));
    let engine = Engine::open(cfg, inst.backend.clone(), clock.clone(), Arc::new(SeqIds::new(11)));
    let create = agent_memory_core::proto::v1::AgentCreateRequest {
        meta: Some(RequestMeta::default()),
        input: Some(agent_memory_core::proto::v1::AgentCreateInput {
            agent_id: Some(AGENT.into()),
            display_name: "A".into(),
            ..Default::default()
        }),
    };
    assert!(engine.handle(&Caller::admin("adm"), "AgentCreate", &create.encode_to_vec()).ok());
    Fx {
        clock,
        engine,
        backend: inst.backend,
        _dir: inst.dir,
    }
}

fn admin() -> Caller {
    Caller::admin("adm")
}

fn meta(session: &str) -> RequestMeta {
    RequestMeta {
        agent: AGENT.into(),
        session: Some(WireSession {
            id: session.into(),
            ..Default::default()
        }),
        content_trust: Some(WireTrust::Person as i32),
        ..Default::default()
    }
}

fn at_ms(ep: &Value) -> i64 {
    agent_memory_core::proto::time::parse_ms(ep["at"].as_str().unwrap()).unwrap()
}

/// The raw user turns (when the episode has them), then the episode.
fn ingest(f: &Fx, ep: &Value) -> Result<(), String> {
    let session = ep["session"].as_str().unwrap();
    let messages = ep["messages"].as_array().unwrap();
    if ep["raw_turns"] == true {
        for m in messages.iter().filter(|m| m["role"] == "user") {
            let req = RememberRequest {
                meta: Some(meta(session)),
                input: Some(RememberInput {
                    text: m["text"].as_str().unwrap().into(),
                    kind: Some(MemoryKind::Event as i32),
                    valid_from: Some(ms_timestamp(at_ms(ep))),
                    ..Default::default()
                }),
            };
            if !f.engine.handle(&admin(), "Remember", &req.encode_to_vec()).ok() {
                return Err("remember failed".into());
            }
        }
    }
    let req = CaptureRequest {
        meta: Some(meta(session)),
        input: Some(CaptureInput {
            events: vec![CaptureEvent {
                at: Some(ms_timestamp(at_ms(ep))),
                event: Some(capture_event::Event::Episode(EpisodeEvent {
                    messages: messages
                        .iter()
                        .map(|m| CapturedMessage {
                            role: m["role"].as_str().unwrap().into(),
                            text: m["text"].as_str().unwrap().into(),
                            ..Default::default()
                        })
                        .collect(),
                })),
            }],
            hook: None,
        }),
    };
    let r = f.engine.handle(&admin(), "Capture", &req.encode_to_vec());
    if r.ok() {
        Ok(())
    } else {
        Err(format!("capture failed: {:?}", r.raw().error))
    }
}

fn settle(f: &Fx) {
    f.engine
        .drain(Some(&AGENT.to_string()), Instant::now() + Duration::from_secs(60))
        .unwrap();
}

/// Every episode in order: ingest, extract, settle.
fn store(f: &Fx) -> Arc<dyn Store> {
    let rec = f.backend.registry().store_by_agent(&AGENT.to_string()).unwrap().unwrap();
    f.backend.open(&rec.id).unwrap()
}

fn all_memories(f: &Fx) -> Vec<Memory> {
    let mut filter = MemoryFilter::current(T0);
    filter.at = TimeSel::Any;
    filter.statuses = [Status::Active, Status::Probation, Status::Suspect, Status::Staged, Status::Retired]
        .into_iter()
        .collect();
    let mut q = MemoryQuery::new(filter);
    q.limit = 500;
    q.graph_min_stage = agent_memory_core::model::enums::Stage::Received;
    store(f).read().unwrap().query(&q).unwrap().items
}

fn extracted(f: &Fx) -> Vec<Memory> {
    all_memories(f).into_iter().filter(|m| m.origin == Origin::Extracted).collect()
}

fn on_both(f: impl Fn(BackendKind)) {
    for kind in [BackendKind::Memory, BackendKind::SqliteNormal] {
        f(kind);
    }
}

/// Records every episode's output through the fixture, then replays it on a fresh engine.
fn claim_one(f: &Fx) -> agent_memory_proto_job::Job {
    Worker::new(&f.engine, &RecordedExtractor::replay("/nonexistent"), "t")
        .claim(1, &[AGENT.to_string()])
        .unwrap()
        .remove(0)
}

mod agent_memory_proto_job {
    pub use agent_memory_core::proto::v1::Job;
}

fn submit(f: &Fx, job: &str, lease: &str, payload: &str) -> agent_memory_core::Reply {
    let req = ExtractSubmitRequest {
        meta: Some(RequestMeta::default()),
        input: Some(ExtractSubmitInput {
            job: job.into(),
            lease: lease.into(),
            payload_json: payload.into(),
            extractor: Some(ExtractorId {
                model: "m".into(),
                version: "1".into(),
            }),
            chunks: vec![],
        }),
    };
    f.engine.handle(&admin(), "ExtractSubmit", &req.encode_to_vec())
}

// ---- audit fix 3: local ids are stored with the claim and resolved by stable ids ----

/// Drops the engine and opens another over the same backend: a server restart.
fn restart(f: Fx) -> Fx {
    let Fx {
        clock,
        engine,
        backend,
        _dir,
    } = f;
    drop(engine);
    let cfg = EngineConfig {
        extract_jobs: true,
        commit_threads: 2,
        ..EngineConfig::default()
    };
    let engine = Engine::open(cfg, backend.clone(), clock.clone(), Arc::new(SeqIds::new(5_000)));
    Fx {
        clock,
        engine,
        backend,
        _dir,
    }
}

fn run_episode(f: &Fx, i: usize) {
    let ep = &fixture()["episodes"][i];
    ingest(f, ep).unwrap();
    let extractor = Fixture {
        episodes: fixture()["episodes"].as_array().unwrap().clone(),
        calls: AtomicUsize::new(0),
    };
    let (_, r) = Worker::new(&f.engine, &extractor, "test").run(1, &[AGENT.to_string()]);
    assert_eq!(r.len(), 1);
    settle(f);
}

fn forget(f: &Fx, refs: Vec<String>, purge: bool) {
    let req = agent_memory_core::proto::v1::ForgetRequest {
        meta: Some(meta("s-forget")),
        input: Some(agent_memory_core::proto::v1::ForgetInput {
            purge,
            reason: "test".into(),
            target: Some(agent_memory_core::proto::v1::forget_input::Target::Refs(
                agent_memory_core::proto::v1::RefList { refs },
            )),
        }),
    };
    let r = f.engine.handle(&admin(), "Forget", &req.encode_to_vec());
    assert!(r.ok(), "{:?}", r.raw().error);
}

fn remember(f: &Fx, text: &str) {
    let req = RememberRequest {
        meta: Some(meta("s-other")),
        input: Some(RememberInput {
            text: text.into(),
            kind: Some(MemoryKind::Fact as i32),
            ..Default::default()
        }),
    };
    assert!(f.engine.handle(&admin(), "Remember", &req.encode_to_vec()).ok());
}

fn live(ms: &[Memory], needle: &str) -> Memory {
    ms.iter()
        .find(|m| m.text.contains(needle))
        .cloned()
        .unwrap_or_else(|| panic!("no memory {needle:?}"))
}

fn is_stale(r: &agent_memory_core::Reply) -> bool {
    r.code == Some(agent_memory_core::proto::v1::ErrorCode::Conflict) && format!("{:?}", r.raw().error).contains("stale_refs")
}

#[test]
fn forgetting_unrelated_content_invalidates_an_existing_extraction_claim() {
    on_both(|kind| {
        let f = fx(kind);
        let fixture = fixture();
        let episode = &fixture["episodes"][1];
        ingest(&f, episode).unwrap();
        let job = claim_one(&f);
        let input: Value = serde_json::from_str(&job.input_json).unwrap();
        assert_eq!(input["current_memories"].as_array().unwrap().len(), 0);

        remember(&f, "The office printer is on the second floor.");
        let unrelated = live(&all_memories(&f), "office printer");
        forget(&f, vec![unrelated.r#ref], true);

        let payload = episode["output"].to_string();
        let stale = submit(&f, &job.job, &job.lease, &payload);
        assert!(is_stale(&stale), "{:?}", stale.raw().error);
        assert!(format!("{:?}", stale.raw().error).contains("privacy epoch changed"));
        assert!(extracted(&f).is_empty());
        let fresh = claim_one(&f);
        assert_ne!(fresh.lease, job.lease);
        assert!(submit(&f, &fresh.job, &fresh.lease, &payload).ok());
        assert!(!extracted(&f).is_empty());
    });
}

/// Claims episode 2 (the move to Lisbon, whose output supersedes `c1`, the Porto fact), then
/// removes the Porto fact and every memory above it (so SQLite hands its rid to the next write),
/// writes an unrelated memory, and restarts the server before the submit.
fn claim_then_change_then_restart(kind: BackendKind, purge: bool) -> (Fx, agent_memory_proto_job::Job, Memory, Memory) {
    let f = fx(kind);
    run_episode(&f, 1);
    ingest(&f, &fixture()["episodes"][2]).unwrap();
    let job = claim_one(&f);
    let input: Value = serde_json::from_str(&job.input_json).unwrap();
    assert!(
        !input["current_memories"].as_array().unwrap().is_empty(),
        "the Porto fact is offered as c1"
    );
    let porto = live(&all_memories(&f), "lives in Porto");
    let above: Vec<String> = all_memories(&f)
        .iter()
        .filter(|m| m.rid >= porto.rid)
        // The in-memory backend keeps a purged raw turn in its episode's message ties (SQLite
        // cascades them), so only SQLite purges the turns; both purge the Porto fact itself.
        .filter(|m| kind != BackendKind::Memory || m.origin == Origin::Extracted)
        .map(|m| m.r#ref.clone())
        .collect();
    forget(&f, above, purge);
    remember(&f, "The office printer is on the second floor.");
    let other = live(&all_memories(&f), "office printer");
    let f = restart(f);
    (f, job, porto, other)
}

#[test]
fn a_restart_after_the_memory_behind_a_ref_was_purged_refuses_the_submit() {
    on_both(|kind| {
        let (f, job, porto, other) = claim_then_change_then_restart(kind, true);
        if kind != BackendKind::Memory {
            assert_eq!(
                other.rid, porto.rid,
                "SQLite reuses the freed rid: the old position-based lookup would hit it"
            );
        }
        let good = fixture()["episodes"][2]["output"].to_string();
        let r = submit(&f, &job.job, &job.lease, &good);
        assert!(is_stale(&r), "refused with a clear code: {:?}", r.raw().error);
        let after = live(&all_memories(&f), "office printer");
        assert_eq!(after.valid_to, None, "the unrelated memory was not superseded");
        assert!(extracted(&f).iter().all(|m| !m.text.contains("Lisbon")), "nothing was applied");
        // The job went back to the queue: claim again, and nothing is superseded wrongly.
        let depth = store(&f).read().unwrap().pipeline_depth().unwrap();
        assert_eq!(depth.leased_jobs, 0, "released for a new claim");
        let again = claim_one(&f);
        assert_ne!(again.lease, job.lease);
        let old = submit(&f, &job.job, &job.lease, &good);
        assert_eq!(
            old.code,
            Some(agent_memory_core::proto::v1::ErrorCode::Conflict),
            "the old lease is dead"
        );
        let r = submit(&f, &again.job, &again.lease, &good);
        assert!(r.ok(), "{:?}", r.raw().error);
        assert_eq!(
            live(&all_memories(&f), "office printer").valid_to,
            None,
            "the fresh claim has no c1 to resolve"
        );
    });
}

#[test]
fn a_ref_whose_memory_is_no_longer_current_refuses_the_submit() {
    on_both(|kind| {
        let (f, job, _, other) = claim_then_change_then_restart(kind, false);
        let good = fixture()["episodes"][2]["output"].to_string();
        let r = submit(&f, &job.job, &job.lease, &good);
        assert!(is_stale(&r), "{:?}", r.raw().error);
        assert_eq!(live(&all_memories(&f), "office printer").valid_to, other.valid_to);
    });
}

#[test]
fn a_restart_between_claim_and_submit_still_supersedes_the_right_memory() {
    on_both(|kind| {
        let f = fx(kind);
        run_episode(&f, 1);
        ingest(&f, &fixture()["episodes"][2]).unwrap();
        let job = claim_one(&f);
        let f = restart(f);
        let good = fixture()["episodes"][2]["output"].to_string();
        assert!(submit(&f, &job.job, &job.lease, &good).ok());
        let all = all_memories(&f);
        let cut = agent_memory_core::proto::time::parse_ms("2026-08-01T00:00:00Z").unwrap();
        assert_eq!(live(&all, "lives in Porto").valid_to, Some(cut));
        assert_eq!(live(&all, "works as a nurse").valid_to, None, "another current memory is untouched");
    });
}

#[test]
fn a_retried_submit_applies_nothing_twice_and_a_retry_after_a_restart_too() {
    on_both(|kind| {
        let f = fx(kind);
        run_episode(&f, 1);
        ingest(&f, &fixture()["episodes"][2]).unwrap();
        let job = claim_one(&f);
        let good = fixture()["episodes"][2]["output"].to_string();
        assert!(submit(&f, &job.job, &job.lease, &good).ok());
        settle(&f);
        let n = all_memories(&f).len();
        let retry = submit(&f, &job.job, &job.lease, &good);
        assert_eq!(retry.code, Some(agent_memory_core::proto::v1::ErrorCode::Conflict));
        let f = restart(f);
        let retry = submit(&f, &job.job, &job.lease, &good);
        assert_eq!(retry.code, Some(agent_memory_core::proto::v1::ErrorCode::Conflict));
        settle(&f);
        assert_eq!(all_memories(&f).len(), n, "no second apply");
        let cut = agent_memory_core::proto::time::parse_ms("2026-08-01T00:00:00Z").unwrap();
        assert_eq!(live(&all_memories(&f), "lives in Porto").valid_to, Some(cut));
        assert_eq!(extracted(&f).iter().filter(|m| m.text.contains("lives in Lisbon")).count(), 1);
    });
}

/// V19 (P1b B7): a job claimed before a person was forgotten (the privacy epoch moved) is refused
/// at submit and goes back to the queue, to be claimed again against the redacted text.
#[test]
fn a_submit_after_a_person_was_forgotten_is_refused_and_requeued() {
    on_both(|kind| {
        let f = fx(kind);
        run_episode(&f, 1);
        ingest(&f, &fixture()["episodes"][2]).unwrap();
        let job = claim_one(&f);
        {
            let s = store(&f);
            let mut w = s.write(WriteOpts::default()).unwrap();
            let epoch: u64 = w.meta_value("privacy_epoch").unwrap().and_then(|v| v.parse().ok()).unwrap_or(0);
            w.set_meta_value("privacy_epoch", &(epoch + 1).to_string()).unwrap();
            w.commit().unwrap();
        }
        let good = fixture()["episodes"][2]["output"].to_string();
        let r = submit(&f, &job.job, &job.lease, &good);
        assert!(is_stale(&r), "refused: {:?}", r.raw().error);
        assert!(extracted(&f).iter().all(|m| !m.text.contains("Lisbon")), "nothing was applied");
        assert_eq!(store(&f).read().unwrap().pipeline_depth().unwrap().leased_jobs, 0, "released");
        let again = claim_one(&f);
        let r = submit(&f, &again.job, &again.lease, &good);
        assert!(r.ok(), "the fresh claim carries the new epoch: {:?}", r.raw().error);
    });
}

// ---- P2 C1: the job queue's A2-1 cases ----

fn try_claim(f: &Fx, worker: &str) -> Vec<agent_memory_proto_job::Job> {
    Worker::new(&f.engine, &RecordedExtractor::replay("/nonexistent"), worker)
        .claim(5, &[AGENT.to_string()])
        .unwrap()
}

fn depth(f: &Fx) -> PipelineDepth {
    store(f).read().unwrap().pipeline_depth().unwrap()
}

/// A2-1: a leased job is invisible to other claims; after the lease expires another worker
/// reclaims it with a new lease, the first worker's late submit is refused and applies nothing,
/// and the new lease's submit applies once.
#[test]
fn a_leased_job_is_claimed_once_and_an_expired_lease_is_reclaimed() {
    on_both(|kind| {
        let f = fx(kind);
        ingest(&f, &fixture()["episodes"][0]).unwrap();
        let first = try_claim(&f, "w1");
        assert_eq!(first.len(), 1, "{kind:?}");
        assert!(try_claim(&f, "w2").is_empty(), "{kind:?}: claim exclusion");
        f.clock.advance(i64::from(agent_memory_core::ingest::worker::LEASE_MS) + 1).unwrap();
        let second = try_claim(&f, "w2");
        assert_eq!(second.len(), 1, "{kind:?}: the expired lease is reclaimed");
        assert_eq!(second[0].job, first[0].job);
        assert_ne!(second[0].lease, first[0].lease);
        let good = fixture()["episodes"][0]["output"].to_string();
        let late = submit(&f, &first[0].job, &first[0].lease, &good);
        assert_eq!(late.code, Some(agent_memory_core::proto::v1::ErrorCode::Conflict), "{kind:?}");
        assert!(extracted(&f).is_empty(), "{kind:?}: the stale submit applied nothing");
        assert!(submit(&f, &second[0].job, &second[0].lease, &good).ok(), "{kind:?}");
        assert!(!extracted(&f).is_empty(), "{kind:?}");
        assert_eq!(depth(&f).leased_jobs, 0, "{kind:?}");
    });
}

/// A2-1: a dead job comes back with `maintain requeue` and can then succeed.
#[test]
fn a_dead_job_is_requeued_and_then_applies() {
    on_both(|kind| {
        let f = fx(kind);
        ingest(&f, &fixture()["episodes"][0]).unwrap();
        for _ in 0..2 {
            let job = claim_one(&f);
            assert!(submit(&f, &job.job, &job.lease, "[]").ok(), "{kind:?}");
            f.clock.advance(60_000).unwrap();
        }
        let d = depth(&f);
        assert_eq!((d.ready_jobs, d.dead_jobs), (0, 1), "{kind:?}: dead after two invalid payloads");
        let req = agent_memory_core::proto::v1::MaintainRequest {
            meta: Some(RequestMeta::default()),
            input: Some(agent_memory_core::proto::v1::MaintainInput {
                job: "requeue".into(),
                agent_id: Some(AGENT.into()),
                ..Default::default()
            }),
        };
        let r = f.engine.handle(&admin(), "Maintain", &req.encode_to_vec());
        assert!(r.ok(), "{kind:?}: {r:?}");
        let d = depth(&f);
        assert_eq!((d.ready_jobs, d.dead_jobs), (1, 0), "{kind:?}: requeued");
        let job = claim_one(&f);
        let good = fixture()["episodes"][0]["output"].to_string();
        assert!(submit(&f, &job.job, &job.lease, &good).ok(), "{kind:?}");
        assert!(!extracted(&f).is_empty(), "{kind:?}");
    });
}

#[test]
fn bounded_extraction_replaces_only_the_overlapping_interval_and_preserves_evidence() {
    on_both(|kind| {
        let f = fx(kind);
        run_episode(&f, 1);
        let fixture = fixture();
        let episode = &fixture["episodes"][2];
        ingest(&f, episode).unwrap();
        let job = claim_one(&f);
        let mut output = episode["output"].clone();
        output["memories"][1]["time_bounded"] = true.into();
        output["memories"][1]["valid_to"] = "2026-10-01T00:00:00Z".into();
        let reply = submit(&f, &job.job, &job.lease, &output.to_string());
        assert!(reply.ok(), "{:?}", reply.raw().error);
        let applied = agent_memory_core::proto::v1::ExtractSubmitResponse::decode(reply.response.as_slice())
            .unwrap()
            .data
            .unwrap();
        assert_eq!(applied.superseded, 1);
        settle(&f);

        let parse = |at| agent_memory_core::proto::time::parse_ms(at).unwrap();
        let start = parse("2026-08-01T00:00:00Z");
        let end = parse("2026-10-01T00:00:00Z");
        let rows = extracted(&f);
        let original = rows
            .iter()
            .find(|row| row.text.contains("lives in Porto") && row.valid_to == Some(start))
            .unwrap();
        let temporary = live(&rows, "lives in Lisbon");
        let restored = rows
            .iter()
            .find(|row| row.text.contains("lives in Porto") && row.valid_from == end)
            .unwrap();
        assert_eq!((temporary.valid_from, temporary.valid_to), (start, Some(end)));
        assert_eq!(restored.valid_to, None);
        assert_ne!(original.rid, restored.rid);

        let store = store(&f);
        let snapshot = store.read().unwrap();
        let evidence = |rid| {
            snapshot
                .evidence_of(&[rid])
                .unwrap()
                .into_iter()
                .map(|citation| (citation.episode, citation.seq))
                .collect::<Vec<_>>()
        };
        let original_evidence = evidence(original.rid);
        assert_eq!(original_evidence, vec![(EpisodeRid(1), 0)]);
        assert_eq!(evidence(restored.rid), original_evidence);
        assert_eq!(evidence(temporary.rid), vec![(EpisodeRid(2), 0)]);

        for (at, expected) in [
            (start - 1, original.rid),
            (start, temporary.rid),
            (end - 1, temporary.rid),
            (end, restored.rid),
        ] {
            let mut query = MemoryQuery::new(MemoryFilter::current(at));
            query.filter.at = TimeSel::AsOf(at);
            let visible: Vec<_> = snapshot
                .query(&query)
                .unwrap()
                .items
                .into_iter()
                .filter(|row| row.text.contains("lives in Porto") || row.text.contains("lives in Lisbon"))
                .map(|row| row.rid)
                .collect();
            assert_eq!(visible, vec![expected], "{kind:?} at {at}");
        }
    });
}

#[test]
fn low_confidence_candidate_is_reported_without_replacing_current_fact() {
    on_both(|kind| {
        let f = fx(kind);
        run_episode(&f, 1);
        let fixture = fixture();
        let episode = &fixture["episodes"][2];
        ingest(&f, episode).unwrap();
        let job = claim_one(&f);
        let mut output = episode["output"].clone();
        output["memories"][1]["confidence"] = serde_json::json!(0.2);
        let reply = submit(&f, &job.job, &job.lease, &output.to_string());
        assert!(reply.ok(), "{:?}", reply.raw().error);
        let applied = agent_memory_core::proto::v1::ExtractSubmitResponse::decode(reply.response.as_slice())
            .unwrap()
            .data
            .unwrap();
        assert_eq!(applied.memories, 1, "the separately supported move event was accepted");
        assert_eq!(applied.superseded, 0);
        assert!(applied
            .rejected
            .iter()
            .any(|element| { element.path == "memories[1].confidence" && element.reason.contains("assertion withheld") }));
        settle(&f);
        let rows = extracted(&f);
        assert_eq!(live(&rows, "lives in Porto").valid_to, None);
        assert!(rows.iter().all(|row| !row.text.contains("lives in Lisbon")));
    });
}

#[test]
fn source_author_drift_refuses_submit_and_the_next_claim_names_the_author() {
    on_both(|kind| {
        let f = fx(kind);
        run_episode(&f, 1);
        let fixture = fixture();
        let episode = &fixture["episodes"][2];
        ingest(&f, episode).unwrap();
        let job = claim_one(&f);
        {
            let store = store(&f);
            let mut write = store.write(WriteOpts::default()).unwrap();
            let [user]: [Node; 1] = write.nodes_by_key(&["user".into()]).unwrap().try_into().unwrap();
            write.set_message_authors(EpisodeRid(2), &[(0, user.rid)]).unwrap();
            write.commit().unwrap();
        }
        let payload = episode["output"].to_string();
        let result = submit(&f, &job.job, &job.lease, &payload);
        assert!(is_stale(&result), "{:?}", result.raw().error);
        let fresh = claim_one(&f);
        let input: Value = serde_json::from_str(&fresh.input_json).unwrap();
        let author = input["messages"][0]["author"].as_str().unwrap();
        let known = input["known_entities"].as_array().unwrap();
        assert!(known.iter().any(|entity| entity["id"] == author && entity["name"] == "User"));
        assert!(submit(&f, &fresh.job, &fresh.lease, &payload).ok());
    });
}
