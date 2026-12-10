//! Episode extraction end to end on both backends, on recorded outputs only (improvement cycle
//! I2): capture, the worker protocol (claim, renew, submit, fail), the validator's verdicts, apply
//! and the link stage (entities, claim edges, dedupe, supersession), evidence links, and graph
//! spreading over the result. The extractor outputs are the hand-written ones of
//! `tests/data/extraction_episodes.json`: recorded into a cache directory by one run and replayed
//! by another; no model is called.
#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_memory_core::model::graph::Direction;
use agent_memory_core::pipeline::PipelineControl;
use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::proto::time::ms_timestamp;
use agent_memory_core::proto::v1::{
    capture_event, CaptureEvent, CaptureInput, CaptureRequest, CapturedMessage, EpisodeEvent, ExtractFailInput, ExtractFailRequest,
    ExtractSubmitInput, ExtractSubmitRequest, ExtractorId, MemoryKind, RecallInput, RecallRequest, RecallResponse, RememberInput,
    RememberRequest, RequestMeta, Session as WireSession, Trust as WireTrust,
};
use agent_memory_core::read::recall::Generators;
use agent_memory_core::storage::*;
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_extract::{Extractor, RecordedExtractor, Request, Response, Usage, Worker};
use agent_memory_testkit::backends::TempDir;
use agent_memory_testkit::BackendKind;
use prost::Message;
use serde_json::Value;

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
fn run_all(f: &Fx, extractor: &dyn Extractor) -> Vec<agent_memory_extract::worker::JobReport> {
    let mut reports = Vec::new();
    for ep in fixture()["episodes"].as_array().unwrap() {
        ingest(f, ep).unwrap();
        let (_, mut r) = Worker::new(&f.engine, extractor, "test").run(1, &[AGENT.to_string()]);
        assert_eq!(r.len(), 1, "one job per episode");
        reports.append(&mut r);
        settle(f);
    }
    reports
}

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

use agent_memory_core::model::enums::{Status, Trust};

fn extracted(f: &Fx) -> Vec<Memory> {
    all_memories(f).into_iter().filter(|m| m.origin == Origin::Extracted).collect()
}

fn find<'a>(ms: &'a [Memory], needle: &str) -> &'a Memory {
    ms.iter()
        .find(|m| m.text.contains(needle))
        .unwrap_or_else(|| panic!("no memory with {needle:?}"))
}

fn on_both(f: impl Fn(BackendKind)) {
    for kind in [BackendKind::Memory, BackendKind::SqliteNormal] {
        f(kind);
    }
}

/// Records every episode's output through the fixture, then replays it on a fresh engine.
fn record_then_replay(kind: BackendKind) -> (Fx, Vec<agent_memory_extract::worker::JobReport>, usize) {
    let dir = TempDir::new("agent-memory-extract-cache").unwrap();
    let fixture = Fixture {
        episodes: self::fixture()["episodes"].as_array().unwrap().clone(),
        calls: AtomicUsize::new(0),
    };
    let recorded = Arc::new(fixture);
    struct Shared(Arc<Fixture>);
    impl Extractor for Shared {
        fn id(&self) -> (String, String) {
            self.0.id()
        }
        fn extract(&self, r: &Request) -> Result<Response, agent_memory_extract::Error> {
            self.0.extract(r)
        }
    }
    let recorder = RecordedExtractor::record(&dir.path, Arc::new(Shared(recorded.clone())));
    let first = fx(kind);
    run_all(&first, &recorder);
    let calls = recorded.calls.load(Ordering::SeqCst);
    assert_eq!(calls, 5, "the recording pass asks the fixture once per episode");
    assert_eq!(std::fs::read_dir(&dir.path).unwrap().count(), 5, "one JSON file per job");
    let second = fx(kind);
    let replay = RecordedExtractor::replay(&dir.path);
    let reports = run_all(&second, &replay);
    assert_eq!(recorded.calls.load(Ordering::SeqCst), calls, "replay calls no model");
    let texts = |f: &Fx| {
        extracted(f)
            .into_iter()
            .map(|m| (m.text, m.trust.as_int(), m.valid_from))
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(texts(&first), texts(&second), "replay reproduces the recording pass");
    (second, reports, calls)
}

#[test]
fn extraction_applies_typed_memories_with_provenance_and_trust() {
    on_both(|kind| {
        let (f, reports, _) = record_then_replay(kind);
        assert!(reports.iter().all(|r| r.error.is_none() && !r.invalid_payload), "{reports:?}");
        let ex = extracted(&f);
        assert_eq!(ex.len(), 3 + 4 + 2 + 1 + 1, "every memory of every payload");
        let m = find(&ex, "signs JWTs with EdDSA");
        assert_eq!(m.created_by, "extractor:fixture-model");
        assert_eq!(m.trust, Trust::Person, "cites a person's message");
        assert_eq!(
            m.valid_from,
            agent_memory_core::proto::time::parse_ms("2026-11-24T04:30:00Z").unwrap()
        );
        assert_eq!(m.kind(), agent_memory_core::model::enums::Kind::Fact);
        let docling = find(&ex, "Docling_Wrapper requires");
        assert_eq!(docling.trust, Trust::External, "cites a tool message: capped at external");
        assert_eq!(
            docling.valid_from,
            agent_memory_core::proto::time::parse_ms("2026-11-24T04:30:00Z").unwrap(),
            "anchored to the reference time"
        );
        let freeze = find(&ex, "frozen until Friday");
        assert_eq!(
            freeze.valid_to,
            Some(agent_memory_core::proto::time::parse_ms("2026-11-27T18:00:00Z").unwrap())
        );
        assert_eq!(find(&ex, "window seats").kind(), agent_memory_core::model::enums::Kind::Preference);
        assert_eq!(find(&ex, "moved from Porto").kind(), agent_memory_core::model::enums::Kind::Event);
        // The dropped elements are reported, not stored.
        let infra = &reports[0];
        assert!(infra.rejected.iter().any(|r| r.1.starts_with("V16")), "{:?}", infra.rejected);
        assert_eq!(infra.memories, 3);
    });
}

#[test]
fn the_link_stage_creates_entities_claim_edges_and_graph_candidates() {
    on_both(|kind| {
        let (f, ..) = record_then_replay(kind);
        let st = store(&f);
        let r = st.read().unwrap();
        let auth = r.nodes_by_key(&["auth_service".to_string()]).unwrap();
        assert_eq!(auth.len(), 1, "one node however many memories name it");
        assert_eq!(auth[0].kind, "service", "the extractor's entity kind");
        let docling = r.nodes_by_key(&["docling_wrapper".to_string()]).unwrap();
        assert_eq!(docling[0].kind, "library");
        assert_eq!(r.nodes_by_key(&["python_runtime".to_string()]).unwrap()[0].kind, "runtime");
        assert_eq!(r.nodes_by_key(&["porto".to_string()]).unwrap()[0].kind, "place");
        let edges = r
            .edges(
                &{
                    let mut f = MemoryFilter::current(T0);
                    f.at = TimeSel::Any;
                    f
                },
                &[auth[0].rid],
                Some(&["USES_ALGORITHM".to_string()]),
                Direction::Out,
                None,
            )
            .unwrap();
        assert!(edges.len() >= 2, "a claim edge per value: {edges:?}");
        // Graph spreading from the entity returns the extracted memories.
        f.engine.set_recall_generators(Generators {
            lexical: false,
            vector: false,
            graph: true,
        });
        let req = RecallRequest {
            meta: Some(RequestMeta {
                agent: AGENT.into(),
                ..Default::default()
            }),
            input: Some(RecallInput {
                query: Some("What does Auth_Service use?".into()),
                k: Some(10),
                ..Default::default()
            }),
        };
        let reply = f.engine.handle(&Caller::agent(AGENT, "dev"), "Recall", &req.encode_to_vec());
        let resp = RecallResponse::decode(reply.response.as_slice()).unwrap();
        let texts: Vec<String> = resp.data.unwrap().memories.into_iter().map(|m| m.text).collect();
        assert!(
            texts.iter().any(|t| t.contains("signs JWTs with RS256")),
            "graph candidates: {texts:?}"
        );
    });
}

#[test]
fn supersession_dedupe_and_evidence() {
    on_both(|kind| {
        let (f, ..) = record_then_replay(kind);
        let all = all_memories(&f);
        let eddsa = find(&all, "signs JWTs with EdDSA");
        let rs256: Vec<&Memory> = all.iter().filter(|m| m.text.contains("signs JWTs with RS256")).collect();
        assert_eq!(rs256.len(), 2, "the restated fact is a second row");
        let live: Vec<_> = rs256.iter().filter(|m| m.status != Status::Retired).collect();
        assert_eq!(live.len(), 1, "dedupe retires the twin");
        assert_eq!(rs256.iter().filter(|m| m.status == Status::Retired).count(), 1);
        assert_eq!(
            eddsa.valid_to,
            Some(agent_memory_core::proto::time::parse_ms("2026-12-01T10:00:00Z").unwrap()),
            "the link stage ends the old single-valued claim at the new valid_from"
        );
        // Explicit supersession by a c-ref of the input (the Porto fact), at the stated time.
        let porto = find(&all, "lives in Porto");
        let lisbon = find(&all, "lives in Lisbon");
        let cut = agent_memory_core::proto::time::parse_ms("2026-08-01T00:00:00Z").unwrap();
        assert_eq!(porto.valid_to, Some(cut));
        assert_eq!(lisbon.supersedes, Some(porto.rid));
        // Evidence: the cited messages, and the raw turn the message was also written as.
        let st = store(&f);
        let r = st.read().unwrap();
        let ev = r.evidence_of(&[lisbon.rid]).unwrap();
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].seq, 0);
        let (ep, msgs) = r.episode(ev[0].episode).unwrap().unwrap();
        assert_eq!(ep.state, EpisodeState::Done);
        assert!(ep.extracted_at.is_some());
        assert_eq!(msgs[0].memories.len(), 1, "the user message is tied to its raw turn");
        let derived = r.links(&[lisbon.rid], Direction::Out, Some(&[LinkType::DerivedFrom]), 10).unwrap();
        assert_eq!(derived.len(), 1);
        assert_eq!(derived[0].to, msgs[0].memories[0]);
        let raw = &r.memories(&[derived[0].to]).unwrap()[0];
        assert_eq!(raw.origin, Origin::Remember, "evidence reaches the raw turn");
        // An episode without raw turns still records its evidence rows.
        assert!(!r.evidence_of(&[eddsa.rid]).unwrap().is_empty());
        assert!(r
            .links(&[eddsa.rid], Direction::Out, Some(&[LinkType::DerivedFrom]), 10)
            .unwrap()
            .is_empty());
    });
}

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

#[test]
fn leases_are_checked_and_a_submit_applies_at_most_once() {
    on_both(|kind| {
        let f = fx(kind);
        ingest(&f, &fixture()["episodes"][0]).unwrap();
        let job = claim_one(&f);
        assert_eq!(job.schema, "episode-extraction/1");
        let input: Value = serde_json::from_str(&job.input_json).unwrap();
        assert_eq!(input["reference_time"], "2026-11-24T04:30:00.000Z");
        assert_eq!(input["messages"].as_array().unwrap().len(), 3);
        assert_eq!(input["messages"][2]["source"], "external");
        let good = fixture()["episodes"][0]["output"].to_string();
        let wrong = submit(&f, &job.job, "not-the-lease", &good);
        assert_eq!(
            wrong.code,
            Some(agent_memory_core::proto::v1::ErrorCode::Conflict),
            "a wrong lease applies nothing"
        );
        assert!(extracted(&f).is_empty());
        assert!(submit(&f, &job.job, &job.lease, &good).ok());
        assert_eq!(extracted(&f).len(), 3);
        let again = submit(&f, &job.job, &job.lease, &good);
        assert_eq!(
            again.code,
            Some(agent_memory_core::proto::v1::ErrorCode::Conflict),
            "a duplicate finish applies nothing"
        );
        assert_eq!(extracted(&f).len(), 3);
        // Renewing a finished job's lease is a conflict too.
        let renew = agent_memory_core::proto::v1::ExtractRenewRequest {
            meta: Some(RequestMeta::default()),
            input: Some(agent_memory_core::proto::v1::ExtractRenewInput {
                job: job.job.clone(),
                lease: job.lease.clone(),
                lease_ms: None,
            }),
        };
        assert_eq!(
            f.engine.handle(&admin(), "ExtractRenew", &renew.encode_to_vec()).code,
            Some(agent_memory_core::proto::v1::ErrorCode::Conflict)
        );
    });
}

#[test]
fn an_invalid_payload_fails_the_job_once_then_it_is_dead() {
    on_both(|kind| {
        let f = fx(kind);
        ingest(&f, &fixture()["episodes"][0]).unwrap();
        let job = claim_one(&f);
        let r = submit(&f, &job.job, &job.lease, r#"{"memories": "nope"}"#);
        assert!(r.ok(), "the verdict travels in the output");
        let out = agent_memory_core::proto::v1::ExtractSubmitResponse::decode(r.response.as_slice())
            .unwrap()
            .data
            .unwrap();
        assert_eq!(out.memories, 0);
        assert!(out.rejected[0].reason.starts_with("invalid_payload"));
        assert!(extracted(&f).is_empty());
        let depth = store(&f).read().unwrap().pipeline_depth().unwrap();
        assert_eq!((depth.ready_jobs, depth.dead_jobs), (1, 0), "retryable once");
        // The retry becomes ready after the backoff; a second invalid payload kills it.
        f.clock.advance(5_000).unwrap();
        let job = claim_one(&f);
        assert!(submit(&f, &job.job, &job.lease, "[]").ok());
        let depth = store(&f).read().unwrap().pipeline_depth().unwrap();
        assert_eq!((depth.ready_jobs, depth.dead_jobs), (0, 1), "dead after the retry");
    });
}

#[test]
fn a_missing_recording_fails_the_job_without_a_model_call() {
    on_both(|kind| {
        let f = fx(kind);
        ingest(&f, &fixture()["episodes"][0]).unwrap();
        let dir = TempDir::new("agent-memory-empty-cache").unwrap();
        let (stats, reports) = Worker::new(&f.engine, &RecordedExtractor::replay(&dir.path), "t").run(1, &[AGENT.to_string()]);
        assert_eq!((stats.jobs, stats.failed), (1, 1));
        assert!(
            reports[0].error.as_deref().unwrap().contains("no recorded output"),
            "{:?}",
            reports[0].error
        );
        let depth = store(&f).read().unwrap().pipeline_depth().unwrap();
        assert_eq!(
            (depth.ready_jobs, depth.dead_jobs),
            (0, 1),
            "not retryable: dead, the episode with it"
        );
        assert!(extracted(&f).is_empty());
        // `fail` of a job that is no longer leased is a conflict.
        let req = ExtractFailRequest {
            meta: Some(RequestMeta::default()),
            input: Some(ExtractFailInput {
                job: reports[0].job.clone(),
                lease: "x".into(),
                error: "e".into(),
                retryable: true,
            }),
        };
        assert_eq!(
            f.engine.handle(&admin(), "ExtractFail", &req.encode_to_vec()).code,
            Some(agent_memory_core::proto::v1::ErrorCode::Conflict)
        );
    });
}

#[test]
fn capture_limits_and_trust() {
    on_both(|kind| {
        let f = fx(kind);
        let cap = |messages: Vec<CapturedMessage>| {
            let req = CaptureRequest {
                meta: Some(meta("s")),
                input: Some(CaptureInput {
                    events: vec![CaptureEvent {
                        at: None,
                        event: Some(capture_event::Event::Episode(EpisodeEvent { messages })),
                    }],
                    hook: None,
                }),
            };
            f.engine.handle(&admin(), "Capture", &req.encode_to_vec())
        };
        let m = |role: &str| CapturedMessage {
            role: role.into(),
            text: "hello there, this is a message".into(),
            ..Default::default()
        };
        assert_eq!(
            cap(vec![]).code,
            Some(agent_memory_core::proto::v1::ErrorCode::InvalidInput),
            "at least one message"
        );
        assert_eq!(
            cap(vec![m("wizard")]).code,
            Some(agent_memory_core::proto::v1::ErrorCode::InvalidInput),
            "a known role"
        );
        assert_eq!(
            cap((0..201).map(|_| m("user")).collect()).code,
            Some(agent_memory_core::proto::v1::ErrorCode::InvalidInput)
        );
        assert!(cap(vec![m("user"), m("assistant"), m("tool")]).ok());
        let r = store(&f).read().unwrap().episode(EpisodeRid(1)).unwrap().unwrap();
        let trusts: Vec<Trust> = r.1.iter().map(|x| x.source).collect();
        assert_eq!(
            trusts,
            vec![Trust::Person, Trust::Agent, Trust::External],
            "by role, user from the connection"
        );
        assert_eq!(r.0.min_trust, Trust::External);
        assert_eq!(r.0.state, EpisodeState::Queued, "a worker is configured");
    });
}

/// Two sessions of a person's life, one extracted fact each: where the user lives, said under two
/// synonyms of one registered single-valued predicate, and an event dated by its text.
fn life_episodes() -> Vec<Value> {
    let mem = |text: &str, kind: &str, predicate: &str, object: &str, valid_from: Value| {
        serde_json::json!({"text": text, "kind": kind, "about": ["User", object], "subject": "User", "predicate": predicate,
            "object": object, "confidence": 0.9, "valid_from": valid_from, "valid_to": null, "time_bounded": false,
            "stack": null, "evidence": [0], "supersedes": []})
    };
    let out = |memories: Vec<Value>, objects: &[&str]| {
        let mut entities = vec![serde_json::json!({"name": "User", "kind": "person", "match": null, "aliases": []})];
        entities.extend(
            objects
                .iter()
                .map(|o| serde_json::json!({"name": o, "kind": "place", "match": null, "aliases": []})),
        );
        serde_json::json!({"entities": entities, "memories": memories, "rule_proposals": [], "feedback": [], "opinion_updates": [], "watchpoints": []})
    };
    vec![
        serde_json::json!({"name": "a", "session": "s-a", "at": "2026-06-01T10:00:00Z", "raw_turns": false,
            "messages": [{"role": "user", "text": "I live in Seattle."}],
            "output": out(vec![mem("The user lives in Seattle.", "fact", "RESIDES_IN", "Seattle", Value::Null)], &["Seattle"])}),
        serde_json::json!({"name": "b", "session": "s-b", "at": "2026-09-01T10:00:00Z", "raw_turns": false,
            "messages": [{"role": "user", "text": "I moved to Portland two weeks ago."}],
            "output": out(vec![
                mem("The user lives in Portland.", "fact", "LIVES_IN", "Portland", Value::Null),
                mem("The user moved to Portland two weeks ago.", "event", "MOVED_TO", "Portland", Value::Null),
            ], &["Portland"])}),
    ]
}

fn run_life(f: &Fx) {
    let fixture = Fixture {
        episodes: life_episodes(),
        calls: AtomicUsize::new(0),
    };
    for ep in life_episodes() {
        ingest(f, &ep).unwrap();
        let (_, r) = Worker::new(&f.engine, &fixture, "test").run(1, &[AGENT.to_string()]);
        assert!(r.iter().all(|x| x.error.is_none() && !x.invalid_payload), "{r:?}");
        settle(f);
    }
}

#[test]
fn an_outdated_single_valued_fact_is_superseded_across_sessions_and_stays_in_the_history() {
    on_both(|kind| {
        let f = fx(kind);
        run_life(&f);
        let all = extracted(&f);
        let seattle = find(&all, "lives in Seattle");
        let portland = find(&all, "lives in Portland");
        let t = |s: &str| agent_memory_core::proto::time::parse_ms(s).unwrap();
        assert_eq!(
            seattle.triple.as_ref().map(|t| t.predicate.as_str()),
            Some("LIVES_IN"),
            "the synonym is read as the registered predicate"
        );
        assert_eq!(
            seattle.valid_to,
            Some(t("2026-09-01T10:00:00Z")),
            "ended at the new value's valid_from"
        );
        assert_eq!(portland.supersedes, Some(seattle.rid));
        assert_eq!(portland.valid_to, None);
        // The event is dated two weeks before the second session; the move's claim is not single-valued.
        let moved = find(&all, "moved to Portland two weeks ago");
        assert_eq!(moved.valid_from, t("2026-08-18T00:00:00Z"), "dated by its text");
        // Current recall holds the new value only; `as_of` the old time returns the old one.
        let recall = |as_of: Option<i64>| -> Vec<String> {
            let req = RecallRequest {
                meta: Some(RequestMeta {
                    agent: AGENT.into(),
                    ..Default::default()
                }),
                input: Some(RecallInput {
                    query: Some("Where does the user live?".into()),
                    k: Some(20),
                    as_of: as_of.map(ms_timestamp),
                    ..Default::default()
                }),
            };
            let reply = f.engine.handle(&Caller::agent(AGENT, "dev"), "Recall", &req.encode_to_vec());
            RecallResponse::decode(reply.response.as_slice())
                .unwrap()
                .data
                .unwrap()
                .memories
                .into_iter()
                .map(|m| m.text)
                .collect()
        };
        let now = recall(None);
        assert!(
            now.iter().any(|x| x.contains("lives in Portland")) && !now.iter().any(|x| x.contains("lives in Seattle")),
            "{now:?}"
        );
        let then = recall(Some(t("2026-07-01T00:00:00Z")));
        assert!(
            then.iter().any(|x| x.contains("lives in Seattle")) && !then.iter().any(|x| x.contains("lives in Portland")),
            "{then:?}"
        );
    });
}

#[test]
fn the_i3_levers_can_be_switched_off_to_reproduce_i2() {
    on_both(|kind| {
        let f = fx_with(kind, |c| {
            c.supersede_extracted = false;
            c.date_events = false;
        });
        run_life(&f);
        let all = extracted(&f);
        let (seattle, portland) = (find(&all, "lives in Seattle"), find(&all, "lives in Portland"));
        assert_eq!(seattle.valid_to, None, "both values stay current");
        // C5b: replay raises the contradiction the link stage left alone.
        agent_memory_core::pipeline::decay::sleep_cycle(&f.engine, &AGENT.to_string()).unwrap();
        let links = store(&f).read().unwrap().links(&[seattle.rid], Direction::In, None, 50).unwrap();
        assert!(
            links.iter().any(|l| l.from == portland.rid && l.kind == LinkType::Contradicts),
            "{links:?}"
        );
        let moved = find(&all, "moved to Portland two weeks ago");
        assert_eq!(
            moved.valid_from,
            agent_memory_core::proto::time::parse_ms("2026-09-01T10:00:00Z").unwrap()
        );
    });
}

/// A recall of named kinds draws its candidates from the whole store: with 120 events that match
/// as well as 40 facts, the top 50 of every list are events written first. The facts generator
/// (tuning `facts.generator_size`) widens the lists of such a recall.
#[test]
fn the_facts_generator_widens_a_recall_of_named_kinds() {
    use agent_memory_core::read::recall::tuning::{FactsTuning, RecallTuning};
    on_both(|kind| {
        let f = fx(kind);
        for (n, kind_word, count) in [("event", MemoryKind::Event, 120), ("fact", MemoryKind::Fact, 40)] {
            for i in 0..count {
                let req = RememberRequest {
                    meta: Some(meta("s-bulk")),
                    input: Some(RememberInput {
                        text: format!("The {n} number {i} concerned the harbour lighthouse repainting schedule."),
                        kind: Some(kind_word as i32),
                        valid_from: Some(ms_timestamp(T0 - 86_400_000)),
                        ..Default::default()
                    }),
                };
                assert!(f.engine.handle(&admin(), "Remember", &req.encode_to_vec()).ok());
            }
        }
        settle(&f);
        f.engine.set_recall_generators(Generators {
            lexical: true,
            vector: false,
            graph: false,
        });
        let facts_recalled = |size: usize, kinds: Vec<i32>| -> usize {
            f.engine.set_recall_tuning(Some(RecallTuning {
                facts: FactsTuning { generator_size: size },
                ..Default::default()
            }));
            let req = RecallRequest {
                meta: Some(RequestMeta {
                    agent: AGENT.into(),
                    ..Default::default()
                }),
                input: Some(RecallInput {
                    query: Some("harbour lighthouse repainting schedule".into()),
                    k: Some(100),
                    max_tokens: Some(8000),
                    kinds,
                    ..Default::default()
                }),
            };
            let reply = f.engine.handle(&Caller::agent(AGENT, "dev"), "Recall", &req.encode_to_vec());
            let resp = RecallResponse::decode(reply.response.as_slice()).unwrap();
            resp.data
                .unwrap()
                .memories
                .iter()
                .filter(|m| m.text.starts_with("The fact"))
                .count()
        };
        let fact = vec![MemoryKind::Fact as i32];
        let narrow = facts_recalled(0, fact.clone());
        let wide = facts_recalled(300, fact.clone());
        assert!(narrow < 40, "the shared 50 candidates hold {narrow} of the 40 facts");
        assert_eq!(wide, 40, "the facts generator reaches them all");
        assert_eq!(
            facts_recalled(300, vec![]),
            facts_recalled(0, vec![]),
            "a recall without kinds is unchanged"
        );
    });
}
