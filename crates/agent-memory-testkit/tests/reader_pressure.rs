//! SQLite keeps Recall capacity available while a cold query waits for its embedding.
#![forbid(unsafe_code)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use agent_memory_core::ports::{EmbedError, Embedder, EmbedderState, EmbeddingSpaceSpec, Purpose, SeqIds, VirtualClock};
use agent_memory_core::proto::v1::{
    forget_input, AgentCreateInput, ErrorCode, ForgetInput, RecallInput, RecallOutput, RememberInput, RequestMeta,
};
use agent_memory_core::storage::{Store, READER_WAIT};
use agent_memory_core::{Caller, Engine, EngineConfig, Reply};
use agent_memory_testkit::{backends::Instance, BackendKind};
use prost::Message;

const AGENT: &str = "agt_pressure";
const QUERY: &str = "quokka stencil";
const MEMORY: &str = "The workshop uses the quokka stencil for every plate.";

struct BlockingEmbedder {
    spec: EmbeddingSpaceSpec,
    calls: AtomicUsize,
    started: mpsc::Sender<()>,
    release: Mutex<mpsc::Receiver<()>>,
}

impl Embedder for BlockingEmbedder {
    fn space(&self) -> &EmbeddingSpaceSpec {
        &self.spec
    }

    fn max_batch(&self) -> usize {
        16
    }

    fn state(&self) -> EmbedderState {
        EmbedderState::Ready
    }

    fn embed(&self, purpose: Purpose, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
        if purpose == Purpose::Query && self.calls.fetch_add(1, Ordering::Relaxed) == 0 {
            self.started.send(()).unwrap();
            self.release.lock().unwrap().recv_timeout(Duration::from_secs(8)).unwrap();
        }
        Ok(texts.iter().map(|_| vec![1.0; 16]).collect())
    }
}

struct Fixture {
    engine: Engine,
    embedder: Arc<BlockingEmbedder>,
    started: mpsc::Receiver<()>,
    release: mpsc::Sender<()>,
    _backend: Instance,
}

impl Fixture {
    fn new() -> Self {
        let backend = BackendKind::Sqlite.make().unwrap();
        let (started_tx, started) = mpsc::channel();
        let (release, release_rx) = mpsc::channel();
        let embedder = Arc::new(BlockingEmbedder {
            spec: EmbeddingSpaceSpec {
                model: "test".into(),
                weights_hash: "0123456789abcdef0123".into(),
                dims: 16,
                pooling: "mean".into(),
                query_prefix: String::new(),
                doc_prefix: String::new(),
                max_tokens: 512,
                code_center: vec![0.0; 16],
            },
            calls: AtomicUsize::new(0),
            started: started_tx,
            release: Mutex::new(release_rx),
        });
        let engine = Engine::open(
            EngineConfig::default(),
            backend.backend.clone(),
            Arc::new(VirtualClock::new(1_772_355_600_000)),
            Arc::new(SeqIds::new(2)),
        )
        .with_embedder(embedder.clone());
        call(
            &engine,
            &Caller::admin("admin"),
            "AgentCreate",
            RequestMeta::default(),
            AgentCreateInput {
                agent_id: Some(AGENT.into()),
                display_name: "Pressure test".into(),
                ..Default::default()
            },
        );
        // Recall embeds a query only when the bank has vectors, so one unrelated memory has one.
        call(
            &engine,
            &Caller::agent(AGENT, "device"),
            "Remember",
            request_meta(),
            RememberInput {
                text: "The kiln cools overnight.".into(),
                ..Default::default()
            },
        );
        agent_memory_core::pipeline::run_pending(&engine, &AGENT.to_string(), true).unwrap();
        Self {
            engine,
            embedder,
            started,
            release,
            _backend: backend,
        }
    }

    fn remember(&self) {
        call(
            &self.engine,
            &Caller::agent(AGENT, "device"),
            "Remember",
            request_meta(),
            RememberInput {
                text: MEMORY.into(),
                ..Default::default()
            },
        );
    }

    fn recall_during<T>(&self, held_recalls: usize, action: impl FnOnce(&dyn Store) -> T) -> (RecallOutput, T) {
        let store = self.engine.store(AGENT).unwrap().unwrap();
        // SQLite's six pooled readers allow five concurrent Recall snapshots.
        let held: Vec<_> = (0..held_recalls).map(|_| store.read_recall().unwrap()).collect();
        let (reply, result) = std::thread::scope(|s| {
            let engine = &self.engine;
            let worker = s.spawn(move || recall(engine));
            self.started.recv_timeout(Duration::from_secs(3)).unwrap();
            let result = action(store.as_ref());
            assert!(!worker.is_finished(), "the Recall is still waiting for the encoder");
            self.release.send(()).unwrap();
            (worker.join().unwrap(), result)
        });
        drop(held);
        (reply, result)
    }
}

fn request_meta() -> RequestMeta {
    RequestMeta {
        agent: AGENT.into(),
        deadline_ms: Some(5_000),
        ..Default::default()
    }
}

fn request(meta: RequestMeta, input: impl Message) -> Vec<u8> {
    let mut request = Vec::new();
    prost::encoding::message::encode(1, &meta, &mut request);
    prost::encoding::message::encode(2, &input, &mut request);
    request
}

fn call(engine: &Engine, caller: &Caller, method: &str, meta: RequestMeta, input: impl Message) -> Reply {
    let reply = engine.handle(caller, method, &request(meta, input));
    assert!(reply.ok(), "{method}: {:?}", reply.raw().error);
    reply
}

fn recall(engine: &Engine) -> RecallOutput {
    let reply = call(
        engine,
        &Caller::agent(AGENT, "device"),
        "Recall",
        request_meta(),
        RecallInput {
            query: Some(QUERY.into()),
            ..Default::default()
        },
    );
    RecallOutput::decode(reply.raw().data.unwrap().as_slice()).unwrap()
}

#[test]
fn a_blocked_cold_query_frees_the_last_recall_slot_and_reads_fresh_evidence() {
    let f = Fixture::new();
    let (output, revision) = f.recall_during(4, |store| {
        let probe = store.read_recall();
        assert!(
            probe.is_ok(),
            "a competing Recall can use the last slot while the encoder is blocked"
        );
        drop(probe);
        f.remember();
        store.read().unwrap().knowledge_revision().unwrap()
    });
    assert_eq!(output.knowledge_revision, Some(revision.0));
    assert!(output.memories.iter().any(|m| m.text == MEMORY), "{output:?}");
    assert_eq!(f.embedder.calls.load(Ordering::Relaxed), 1);
    recall(&f.engine);
    assert_eq!(f.embedder.calls.load(Ordering::Relaxed), 1, "the admitted job filled the cache");
}

#[test]
fn an_isolated_cold_query_keeps_its_snapshot_for_concurrent_lexical_search() {
    let f = Fixture::new();
    let (_, capacity) = f.recall_during(0, |store| {
        let recalls = [
            store.read_recall()?,
            store.read_recall()?,
            store.read_recall()?,
            store.read_recall()?,
        ];
        let ordinary = store.read()?;
        let full = store
            .read_recall_with_wait(Duration::ZERO)
            .err()
            .expect("the first Recall still holds a reader");
        assert_eq!(full.kind, agent_memory_core::storage::StoreErrorKind::Busy);
        drop((recalls, ordinary));
        Ok::<(), agent_memory_core::storage::StoreError>(())
    });
    capacity.expect("four Recall readers and the ordinary reserve remain available");
}

#[test]
fn a_second_blocked_cold_query_yields_while_one_recall_slot_is_still_free() {
    let f = Fixture::new();
    let (_, capacity) = f.recall_during(3, |store| {
        let recalls = [store.read_recall()?, store.read_recall()?];
        let ordinary = store.read()?;
        drop((recalls, ordinary));
        Ok::<(), agent_memory_core::storage::StoreError>(())
    });
    capacity.expect("three held readers plus two new Recalls and the ordinary reserve during encoding");
}

#[test]
fn a_privacy_change_retries_without_reusing_or_caching_the_admitted_vector() {
    let f = Fixture::new();
    f.remember();
    let (output, ()) = f.recall_during(4, |_| {
        call(
            &f.engine,
            &Caller::admin("admin"),
            "Forget",
            request_meta(),
            ForgetInput {
                target: Some(forget_input::Target::AgentWide(true)),
                ..Default::default()
            },
        );
    });
    assert!(output.memories.is_empty(), "{output:?}");
    assert_eq!(f.embedder.calls.load(Ordering::Relaxed), 2, "one job per privacy attempt");
    recall(&f.engine);
    recall(&f.engine);
    assert_eq!(
        f.embedder.calls.load(Ordering::Relaxed),
        3,
        "only the new call can populate the cache"
    );
}

#[test]
fn a_saturated_initial_checkout_obeys_the_call_deadline() {
    let f = Fixture::new();
    let store = f.engine.store(AGENT).unwrap().unwrap();
    let _held: Vec<_> = (0..5).map(|_| store.read_recall().unwrap()).collect();
    let request = request(
        RequestMeta {
            deadline_ms: Some(20),
            ..request_meta()
        },
        RecallInput {
            query: Some(QUERY.into()),
            ..Default::default()
        },
    );
    let reply = f.engine.handle(&Caller::agent(AGENT, "device"), "Recall", &request);
    assert_eq!(reply.code, Some(ErrorCode::DeadlineExceeded), "{:?}", reply.raw().error);
    assert_eq!(f.embedder.calls.load(Ordering::Relaxed), 0);
}

#[test]
fn a_recall_waits_for_the_agents_other_recalls_instead_of_failing() {
    let f = Fixture::new();
    f.remember();
    f.release.send(()).unwrap();
    let store = f.engine.store(AGENT).unwrap().unwrap();
    let held: Vec<_> = (0..5).map(|_| store.read_recall().unwrap()).collect();
    let reply = std::thread::scope(|s| {
        let waiting = s.spawn(|| recall(&f.engine));
        // Longer than any other read would wait.
        std::thread::sleep(READER_WAIT * 5 / 2);
        assert!(!waiting.is_finished(), "all of the agent's Recall slots are taken");
        drop(held);
        waiting.join().unwrap()
    });
    assert_eq!(reply.memories[0].text, MEMORY);
}
