//! A bank that programs with different code centres wrote to ends in one space, and everything in it is found by meaning
//! again (AM-ADR-178): what an older program saved, across restarts, with pauses for the calls of others, and without a
//! write to a bank that has only one space.
#![forbid(unsafe_code)]

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_memory_core::model::vectors::centred_code;
use agent_memory_core::pipeline::encode::Added;
use agent_memory_core::pipeline::PipelineControl;
use agent_memory_core::ports::*;
use agent_memory_core::runtime::codes::{Codes, Knn, VectorQuery};
use agent_memory_core::runtime::workers::PipelinePool;
use agent_memory_core::storage::*;
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_testkit::backends::TempDir;
use serde_json::json;

const DIMS: usize = 32;
const T0: i64 = 1_772_355_600_000;

/// Bag-of-words vectors over a shared offset, with the program's own code centre.
struct FakeEmbedder {
    spec: EmbeddingSpaceSpec,
    ready: AtomicBool,
}

fn word_vec(w: &str) -> Vec<f32> {
    let mut h = blake3::hash(w.to_lowercase().as_bytes()).as_bytes().to_vec();
    h.extend_from_slice(blake3::hash(&h).as_bytes());
    h.iter().take(DIMS).map(|b| f32::from(*b) / 255.0 - 0.5).collect()
}

impl FakeEmbedder {
    fn with_center(center: f32) -> Arc<Self> {
        Arc::new(Self {
            spec: EmbeddingSpaceSpec {
                model: "fake".into(),
                weights_hash: "f".repeat(64),
                dims: DIMS as u32,
                pooling: "cls".into(),
                query_prefix: String::new(),
                doc_prefix: String::new(),
                max_tokens: 512,
                code_center: vec![center; DIMS],
            },
            ready: AtomicBool::new(true),
        })
    }
}

impl Embedder for FakeEmbedder {
    fn space(&self) -> &EmbeddingSpaceSpec {
        &self.spec
    }
    fn max_batch(&self) -> usize {
        8
    }
    fn state(&self) -> EmbedderState {
        match self.ready.load(Ordering::SeqCst) {
            true => EmbedderState::Ready,
            false => EmbedderState::Unloaded,
        }
    }
    fn embed(&self, _: Purpose, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
        let vector = |t: &&str| {
            let mut v = [0.3f32; DIMS];
            for w in t.split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() > 2) {
                for (x, y) in v.iter_mut().zip(word_vec(w)) {
                    *x += y;
                }
            }
            let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
            v.iter().map(|x| x / n).collect()
        };
        Ok(texts.iter().map(vector).collect())
    }
}

/// A bank that a program with a new centre began and an older one went on with: the older one finds its space only by its
/// own name, so it began a second one. Its engine is opened by the program with the new centre again, with nothing run yet.
struct TwoCentres {
    engine: Arc<Engine>,
    older: Arc<FakeEmbedder>,
    newer: Arc<FakeEmbedder>,
    dir: TempDir,
}

/// An engine over the stores in `dir` that recalls by meaning only.
fn open(dir: &TempDir, embedder: &Arc<FakeEmbedder>) -> Arc<Engine> {
    let config = agent_memory_store_sqlite::SqliteConfig::new(dir.path.clone());
    let backend = Arc::new(agent_memory_store_sqlite::SqliteBackend::open(config).unwrap());
    let clock = Arc::new(VirtualClock::new(T0));
    static OPENED: AtomicU64 = AtomicU64::new(1);
    let ids = Arc::new(SeqIds::new(OPENED.fetch_add(1, Ordering::SeqCst)));
    let engine = Engine::open(EngineConfig::default(), backend, clock, ids).with_embedder(embedder.clone());
    engine.set_recall_generators(agent_memory_core::read::recall::Generators {
        lexical: false,
        vector: true,
        graph: false,
    });
    Arc::new(engine)
}

impl TwoCentres {
    fn new(first: &[String], later: &[String]) -> Self {
        let dir = TempDir::new("two-centres").unwrap();
        let newer = FakeEmbedder::with_center(0.25);
        let mut f = TwoCentres {
            engine: open(&dir, &newer),
            older: FakeEmbedder::with_center(0.3),
            newer,
            dir,
        };
        let new = f.engine.handle_json(
            &Caller::admin("adm"),
            "AgentCreate",
            &json!({"meta": {}, "input": {"agent_id": "agt", "display_name": "A"}}).to_string(),
        );
        assert!(new.to_amp_json().to_value()["error"].is_null());
        f.remember(first);
        // The older program: no vector in the space it doesn't know, all of them in its own.
        f.newer.ready.store(false, Ordering::SeqCst);
        f.remember(later);
        f.newer.ready.store(true, Ordering::SeqCst);
        let store = f.engine.store("agt").unwrap().unwrap();
        let mut txn = store.write(WriteOpts::default()).unwrap();
        let worker = "older".to_string();
        for l in txn.claim(&worker, &[JobKind::Reembed], T0 + 60_000, 60_000, 10_000).unwrap() {
            assert!(txn.finish(l.job, &l.token, &JobOutcome::Done).unwrap());
        }
        for text in later {
            f.encode(&f.older, txn.as_mut(), text, text);
        }
        txn.commit().unwrap();
        drop(store);
        f.reopen();
        f
    }

    fn reopen(&mut self) {
        self.engine = open(&self.dir, &self.newer);
    }

    fn remember(&self, texts: &[String]) {
        self.save(texts);
        self.settle();
    }

    fn save(&self, texts: &[String]) {
        for t in texts {
            let req = json!({"meta": {"agent": "agt"}, "input": {"text": t}}).to_string();
            let r = self.engine.handle_json(&Caller::agent("agt", "dev_agt"), "Remember", &req);
            assert!(r.to_amp_json().to_value()["error"].is_null());
        }
    }

    fn settle(&self) {
        self.engine
            .drain(Some(&"agt".to_string()), Instant::now() + Duration::from_secs(30))
            .unwrap();
    }

    /// Gives the memory with this text the vector of `says`, in the space that `program` calls its own.
    fn encode(&self, program: &FakeEmbedder, txn: &mut dyn WriteTxn, text: &str, says: &str) {
        let spec = program.space();
        let space = EmbeddingSpace {
            id: 0,
            name: spec.space_name(),
            model: spec.model.clone(),
            weights_hash: spec.weights_hash.clone(),
            dims: spec.dims,
            pooling: spec.pooling.clone(),
            query_prefix: String::new(),
            doc_prefix: String::new(),
            max_tokens: spec.max_tokens,
            code_center: spec.code_center.clone(),
            center_hash: agent_memory_core::model::vectors::center_hash(&spec.code_center),
            state: SpaceState::Active,
            created_at: T0,
        };
        let id = txn.put_space(&space).unwrap();
        let rids = txn.export_rids(ExportTable::Memory, 0, 10_000).unwrap();
        let rids: Vec<MemRid> = rids.into_iter().map(MemRid).collect();
        let memory = txn.memories(&rids).unwrap().into_iter().find(|m| m.text == text).unwrap().rid;
        let vec = program.embed(Purpose::Document, &[says]).unwrap().remove(0);
        let code = centred_code(&vec, &spec.code_center);
        txn.put_vectors(id, &[VectorWrite { memory, vec, code }]).unwrap();
    }

    fn found(&self, query: &str) -> String {
        let req = json!({"meta": {"agent": "agt"}, "input": {"query": query, "k": 1}}).to_string();
        let r = self.engine.handle_json(&Caller::agent("agt", "dev_agt"), "Recall", &req);
        let r = r.to_amp_json().to_value();
        assert!(r["error"].is_null(), "{r}");
        r["data"]["memories"][0]["text"].as_str().unwrap_or_default().to_string()
    }

    fn spaces(&self) -> Vec<String> {
        let store = self.engine.store("agt").unwrap().unwrap();
        let spaces = store.read().unwrap().spaces().unwrap();
        spaces.into_iter().map(|s| s.name).collect()
    }
}

/// Texts that share no word, so that a recall by meaning tells them apart.
fn notes(from: usize, to: usize) -> Vec<String> {
    (from..to).map(|i| format!("alpha{i} bravo{i} charlie{i}")).collect()
}

#[test]
fn what_an_older_program_saved_is_found_by_meaning_and_ends_in_one_space() {
    let mut first = notes(0, 200);
    first.push("The lighthouse lens rotates every twelve seconds. By the way, the keeper stores kerosene lanterns in the cellar.".into());
    let f = TwoCentres::new(&first, &notes(200, 203));
    let older = f.older.space().space_name();
    assert_eq!(f.spaces().len(), 3, "a space and its aside space, and the older program's");
    assert_ne!(f.found("bravo201 charlie201"), notes(201, 202)[0], "the gap that this closes");
    f.settle();
    // The one that every version finds: the older one looks for its name, the newer one for its model.
    assert_eq!(f.spaces(), [older.clone(), format!("{older}#aside")]);
    for i in [0, 137, 199, 201] {
        assert_eq!(f.found(&format!("bravo{i} charlie{i}")), notes(i, i + 1)[0]);
    }
    assert_eq!(f.found("keeper stores kerosene lanterns cellar"), first[200]);
    let store = f.engine.store("agt").unwrap().unwrap();
    let txn = store.read().unwrap();
    for (space, count) in txn.spaces().unwrap().iter().zip([204, 1]) {
        let rows = txn.vector_rows(space.id, VecRid(0), 1_000).unwrap();
        assert_eq!(rows.len(), count);
        let codes = txn.codes_of(space.id, &rows.iter().map(|r| r.memory).collect::<Vec<_>>()).unwrap();
        for r in &rows {
            let (_, code) = codes.iter().find(|(m, _)| *m == r.memory).unwrap();
            assert_eq!(code.code, centred_code(&r.vec, &f.older.spec.code_center));
        }
    }
}

/// One step in each process: what is there already is passed at once, so even a server that is often stopped gets on.
#[test]
fn each_restart_gets_on_with_the_move_and_hides_nothing_meanwhile() {
    let mut f = TwoCentres::new(&notes(0, 700), &notes(700, 702));
    let (agent, own) = ("agt".to_string(), f.newer.space().space_name());
    let (mut steps, mut emptied) = (0, 0);
    while f.spaces().len() > 1 {
        steps += 1;
        assert!(steps < 20, "stuck: {:?}", f.spaces());
        assert!(agent_memory_core::pipeline::run_round(&f.engine, &agent, true).unwrap() > 0);
        f.reopen();
        for i in [0, 650, 699] {
            assert_eq!(f.found(&format!("bravo{i} charlie{i}")), notes(i, i + 1)[0], "after step {steps}");
        }
        let spaces = f.engine.store("agt").unwrap().unwrap().read().unwrap().spaces().unwrap();
        if spaces.iter().any(|s| s.name == own && s.state == SpaceState::Retiring) {
            emptied += 1;
            assert_eq!(f.found("bravo701 charlie701"), notes(701, 702)[0], "from the switch on");
        }
    }
    assert!(
        steps >= 8 && emptied >= 1,
        "{steps} steps, {emptied} with the first space half empty"
    );
}

/// Should the built-in centre change once more, a bank can have two spaces and neither is the program's own.
#[test]
fn a_program_with_a_third_centre_ends_in_one_space_too() {
    let mut f = TwoCentres::new(&notes(0, 5), &notes(5, 7));
    f.newer = FakeEmbedder::with_center(0.2);
    f.reopen();
    f.settle();
    assert_eq!(f.spaces().len(), 1);
    for i in [0, 4, 6] {
        assert_eq!(f.found(&format!("bravo{i} charlie{i}")), notes(i, i + 1)[0]);
    }
}

#[test]
fn of_two_vectors_of_a_memory_the_later_one_stays() {
    let f = TwoCentres::new(&notes(0, 4), &notes(4, 6));
    {
        let store = f.engine.store("agt").unwrap().unwrap();
        let mut txn = store.write(WriteOpts::default()).unwrap();
        f.encode(&f.older, txn.as_mut(), &notes(1, 2)[0], "delta1 echo1 foxtrot1");
        f.encode(&f.newer, txn.as_mut(), &notes(5, 6)[0], "delta5 echo5 foxtrot5");
        txn.commit().unwrap();
    }
    f.settle();
    let store = f.engine.store("agt").unwrap().unwrap();
    for i in [1, 5] {
        let (agent, query) = ("agt".to_string(), format!("delta{i} echo{i} foxtrot{i}"));
        let hits = f.engine.vector_knn(&agent, &query, 1, &MemoryFilter::current(T0), true).unwrap();
        let Knn::Hits(hits) = hits else { panic!("{hits:?}") };
        assert!(hits[0].1 > 0.99, "{hits:?}");
        assert_eq!(store.read().unwrap().memories(&[hits[0].0]).unwrap()[0].text, notes(i, i + 1)[0]);
    }
}

#[test]
fn a_bank_with_one_space_is_left_alone() {
    let mut f = TwoCentres::new(&notes(0, 3), &notes(3, 4));
    f.settle();
    f.reopen();
    f.settle();
    let agent = "agt".to_string();
    let before = (f.spaces(), f.engine.lanes().written(&agent));
    assert_eq!(agent_memory_core::pipeline::run_round(&f.engine, &agent, true).unwrap(), 0);
    f.settle();
    assert_eq!((f.spaces(), f.engine.lanes().written(&agent)), before);
}

/// Row ids start over in an emptied bank, so the place up to which vectors were copied says nothing any more.
#[test]
fn what_is_saved_after_the_bank_was_emptied_is_copied_too() {
    let f = TwoCentres::new(&notes(0, 100), &notes(100, 101));
    let agent = "agt".to_string();
    assert!(agent_memory_core::pipeline::run_round(&f.engine, &agent, true).unwrap() > 0);
    let store = f.engine.store("agt").unwrap().unwrap();
    let mut txn = store.write(WriteOpts::default()).unwrap();
    let rids = txn.export_rids(ExportTable::Memory, 0, 10_000).unwrap();
    let rids: Vec<MemRid> = rids.into_iter().map(MemRid).collect();
    let (kind, reason) = ("memory", "test".to_string());
    let gone = Tombstone {
        kind,
        deleted_at: T0,
        reason,
    };
    assert_eq!(txn.delete_memories(&rids, &gone).unwrap(), 101);
    txn.commit().unwrap();
    // A round that only encodes: the move rests.
    let saved = notes(200, 201);
    f.save(&saved);
    let mut txn = store.write(WriteOpts::default()).unwrap();
    for l in txn.claim("test", &[JobKind::Encode], T0 + 60_000, 60_000, 10).unwrap() {
        assert!(txn.finish(l.job, &l.token, &JobOutcome::Done).unwrap());
    }
    f.encode(&f.newer, txn.as_mut(), &saved[0], &saved[0]);
    txn.commit().unwrap();
    f.settle();
    assert_eq!(f.spaces(), [f.older.space().space_name()]);
    let hits = f.engine.vector_knn(&agent, &saved[0], 1, &MemoryFilter::current(T0), true).unwrap();
    assert!(matches!(&hits, Knn::Hits(h) if h.len() == 1), "{hits:?}");
}

/// The server's workers: each step is followed by a pause, and nobody has to call for the next one.
#[test]
fn a_worker_moves_step_by_step_with_pauses() {
    let f = TwoCentres::new(&notes(0, 600), &notes(600, 602));
    let pool = PipelinePool::start(f.engine.clone(), 2, |a, e| panic!("round of {a} failed: {e}"));
    let (agent, before) = ("agt".to_string(), f.engine.lanes().written(&"agt".to_string()));
    f.engine.pause(Some(&agent));
    pool.first_touch("agt");
    assert!(pool.idle(Duration::from_secs(10)));
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(
        f.engine.lanes().written(&agent),
        before + 1,
        "only the leases: a paused agent waits"
    );
    f.engine.resume(Some(&agent));
    let start = Instant::now();
    pool.notify("agt");
    while f.spaces().len() > 1 {
        assert!(start.elapsed() < Duration::from_secs(60), "not finished: {:?}", f.spaces());
        std::thread::sleep(Duration::from_millis(5));
    }
    // Five batches are copied and five deleted, so there are at least nine pauses of 20 ms or more.
    assert!(start.elapsed() >= Duration::from_millis(180), "{:?}", start.elapsed());
    assert!(pool.rounds() < 40, "a pause costs no rounds: {}", pool.rounds());
    pool.stop();
    assert_eq!(f.found("bravo601 charlie601"), notes(601, 602)[0]);
}

/// A fault in the move is reported and holds up no job; the move goes on once it is gone.
#[test]
fn a_fault_in_the_move_holds_up_no_job() {
    let f = TwoCentres::new(&notes(0, 40), &notes(40, 42));
    f.save(&notes(100, 170));
    let file = std::fs::read_dir(f.dir.path.join("agents")).unwrap().next().unwrap().unwrap();
    let other = rusqlite::Connection::open(file.path().join("memory.db")).unwrap();
    let to = f.older.space().space_name();
    let sql = format!(
        "CREATE TRIGGER fault BEFORE INSERT ON memory_vectors
           WHEN new.space_id = (SELECT id FROM embedding_spaces WHERE name = '{to}') BEGIN SELECT RAISE(ABORT, 'fault'); END"
    );
    other.execute_batch(&sql).unwrap();
    let faults = Arc::new(AtomicUsize::new(0));
    let seen = faults.clone();
    let pool = PipelinePool::start(f.engine.clone(), 1, move |_, _| {
        seen.fetch_add(1, Ordering::SeqCst);
    });
    pool.first_touch("agt");
    assert!(pool.idle(Duration::from_secs(30)));
    assert!(faults.load(Ordering::SeqCst) > 0 && pool.failing() && f.spaces().len() == 2);
    assert_eq!(
        f.found("bravo169 charlie169"),
        notes(169, 170)[0],
        "the last of three batches of jobs"
    );
    other.execute_batch("DROP TRIGGER fault").unwrap();
    pool.notify("agt");
    let start = Instant::now();
    while f.spaces().len() > 1 {
        assert!(start.elapsed() < Duration::from_secs(60), "not finished: {:?}", f.spaces());
        std::thread::sleep(Duration::from_millis(5));
    }
    pool.stop();
    assert_eq!(f.found("bravo41 charlie41"), notes(41, 42)[0]);
}

/// A search may read the index of a space in a snapshot from before the last vectors.
#[test]
fn a_vector_that_comes_while_the_index_is_read_is_found() {
    let f = TwoCentres::new(&notes(0, 3), &[]);
    let (codes, agent) = (Codes::default(), "agt".to_string());
    let store = f.engine.store("agt").unwrap().unwrap();
    let before = store.read().unwrap();
    f.save(&notes(3, 4));
    let mut txn = store.write(WriteOpts::default()).unwrap();
    f.encode(&f.newer, txn.as_mut(), &notes(3, 4)[0], &notes(3, 4)[0]);
    txn.commit().unwrap();
    let now = store.read().unwrap();
    let space = now.spaces().unwrap().remove(0);
    let memory = now.by_text_hash(agent_memory_core::text::text_hash(&notes(3, 4)[0])).unwrap()[0];
    let row = now.codes_of(space.id, &[memory]).unwrap().remove(0).1;
    let name = space.name.clone();
    codes.added(&agent, &[Added { space: name, memory, row }]);
    let vector = f.newer.embed(Purpose::Query, &[&notes(3, 4)[0]]).unwrap().remove(0);
    let filter = MemoryFilter::current(T0);
    let query = VectorQuery {
        space: &space.name,
        vector: &vector,
        k: 1,
        filter: &filter,
        deep: true,
        max_candidates: 0,
    };
    assert_ne!(codes.search(&agent, before.as_ref(), &query).unwrap().unwrap()[0].0, memory);
    assert_eq!(codes.search(&agent, now.as_ref(), &query).unwrap().unwrap()[0].0, memory);
}
