//! The live pipeline end to end on both backends, with a deterministic fake embedder (the real
//! model's parity is tested in agent-memory-embed): encode writes vectors and centred codes and
//! the resident code index finds them; without a ready embedder memories are encoded without a
//! vector, flagged for `reembed`, and recall's vector generator degrades; an encode result
//! computed on an older `row_version` is discarded and recomputed; a restored memory becomes a
//! candidate again; and link-stage supersession and entity kinds through `Engine::handle`.
#![forbid(unsafe_code)]

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent_memory_core::model::vectors::centred_code;
use agent_memory_core::pipeline::PipelineControl;
use agent_memory_core::ports::*;
use agent_memory_core::runtime::codes::Knn;
use agent_memory_core::storage::*;
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_testkit::BackendKind;
use serde_json::{json, Value};

const DIMS: usize = 32;
const T0: i64 = 1_772_355_600_000;

type Hook = Box<dyn Fn(&[&str]) + Send + Sync>;

/// Bag-of-words vectors over a shared offset (lopsided, like the real model's).
struct FakeEmbedder {
    spec: EmbeddingSpaceSpec,
    ready: AtomicBool,
    calls: AtomicUsize,
    hook: Mutex<Option<Hook>>,
}

fn word_vec(w: &str) -> Vec<f32> {
    let mut h = blake3::hash(w.to_lowercase().as_bytes()).as_bytes().to_vec();
    h.extend_from_slice(blake3::hash(&h).as_bytes());
    h.iter().take(DIMS).map(|b| f32::from(*b) / 255.0 - 0.5).collect()
}

impl FakeEmbedder {
    fn new() -> Self {
        Self::with_center(vec![0.3; DIMS])
    }

    fn with_center(code_center: Vec<f32>) -> Self {
        Self {
            spec: EmbeddingSpaceSpec {
                model: "fake".into(),
                weights_hash: "f".repeat(64),
                dims: DIMS as u32,
                pooling: "cls".into(),
                query_prefix: String::new(),
                doc_prefix: String::new(),
                max_tokens: 512,
                code_center,
            },
            ready: AtomicBool::new(true),
            calls: AtomicUsize::new(0),
            hook: Mutex::new(None),
        }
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
        if self.ready.load(Ordering::SeqCst) {
            EmbedderState::Ready
        } else {
            EmbedderState::Unloaded
        }
    }
    fn embed(&self, _: Purpose, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
        self.calls.fetch_add(texts.len(), Ordering::SeqCst);
        if let Some(h) = self.hook.lock().unwrap().as_ref() {
            h(texts);
        }
        Ok(texts
            .iter()
            .map(|t| {
                let mut v = [0.3f32; DIMS];
                for w in t.split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() > 2) {
                    for (x, y) in v.iter_mut().zip(word_vec(w)) {
                        *x += y;
                    }
                }
                let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
                v.iter().map(|x| x / n).collect()
            })
            .collect())
    }
}

struct Fx {
    engine: Arc<Engine>,
    embedder: Arc<FakeEmbedder>,
    _dir: Option<agent_memory_testkit::backends::TempDir>,
}

fn fx(kind: BackendKind) -> Fx {
    let inst = kind.make().unwrap();
    let embedder = Arc::new(FakeEmbedder::new());
    let engine = Engine::open(
        EngineConfig::default(),
        inst.backend,
        Arc::new(VirtualClock::new(T0)),
        Arc::new(SeqIds::new(5)),
    )
    .with_embedder(embedder.clone());
    let f = Fx {
        engine: Arc::new(engine),
        embedder,
        _dir: inst.dir,
    };
    let r = f.call(
        &Caller::admin("adm"),
        "AgentCreate",
        json!({"meta": {}, "input": {"agent_id": "agt", "display_name": "A"}}),
    );
    assert!(r["error"].is_null(), "{r}");
    f
}

impl Fx {
    fn call(&self, c: &Caller, method: &str, req: Value) -> Value {
        let reply = self.engine.handle_json(c, method, &req.to_string());
        reply.to_amp_json().to_value()
    }

    fn remember(&self, input: Value) -> String {
        let r = self.call(
            &Caller::agent("agt", "dev_agt"),
            "Remember",
            json!({"meta": {"agent": "agt"}, "input": input}),
        );
        assert!(r["error"].is_null(), "{r}");
        r["data"]["written"][0]["ref"].as_str().unwrap().to_string()
    }

    fn get(&self, r: &str) -> Value {
        let out = self.call(
            &Caller::agent("agt", "dev_agt"),
            "Get",
            json!({"meta": {"agent": "agt"}, "input": {"refs": [r]}}),
        );
        out["data"]["memories"][0].clone()
    }

    fn drain(&self) {
        self.engine
            .drain(Some(&"agt".to_string()), Instant::now() + Duration::from_secs(30))
            .unwrap();
    }

    fn knn(&self, q: &str, k: usize) -> Knn {
        let f = MemoryFilter::current(T0 + 1);
        self.engine.vector_knn(&"agt".to_string(), q, k, &f, false).unwrap()
    }

    /// The refs of KNN hits.
    fn hits(&self, q: &str, k: usize) -> Vec<String> {
        let Knn::Hits(h) = self.knn(q, k) else {
            panic!("vector search unavailable")
        };
        let refs: Vec<String> = h.iter().map(|(rid, _)| format!("{}", rid.0)).collect();
        refs
    }
}

fn both(test: fn(BackendKind)) {
    test(BackendKind::Memory);
    test(BackendKind::SqliteNormal);
}

#[test]
fn encode_writes_vectors_and_the_code_index_finds_them() {
    both(|kind| {
        let f = fx(kind);
        let texts = [
            "Billing service retries invoices nightly",
            "Postgres replica lag alarms during failover",
            "Kafka consumers must be idempotent",
        ];
        for t in texts {
            f.remember(json!({"text": t}));
        }
        assert!(matches!(f.knn("anything", 3), Knn::Unavailable(_)), "no vectors before encode");
        f.drain();
        let h = f.hits("Kafka consumers must be idempotent", 1);
        assert_eq!(h, vec!["3".to_string()], "{kind:?}: the exact text is its own nearest");
        let all = f.hits("Postgres replica lag", 3);
        assert_eq!(all.first().map(String::as_str), Some("2"), "{kind:?}");
        assert_eq!(
            f.embedder.calls.load(Ordering::SeqCst),
            3 + 3,
            "one embedding per memory, plus the queries"
        );
    });
}

#[test]
fn without_a_ready_embedder_memories_wait_for_reembed() {
    both(|kind| {
        let f = fx(kind);
        f.embedder.ready.store(false, Ordering::SeqCst);
        let r = f.remember(json!({"text": "Redis cluster failover drill"}));
        f.drain();
        assert_eq!(
            f.get(&r)["stage"],
            "consolidated",
            "{kind:?}: the pipeline never blocks on the model"
        );
        assert_eq!(f.knn("Redis", 1), Knn::Unavailable("vector_unavailable"));
        assert_eq!(f.embedder.calls.load(Ordering::SeqCst), 0);
        f.embedder.ready.store(true, Ordering::SeqCst);
        f.drain();
        assert_eq!(
            f.hits("Redis cluster failover drill", 1),
            vec!["1".to_string()],
            "{kind:?}: reembed added the vector"
        );
    });
}

#[test]
fn an_encode_computed_on_an_older_row_version_is_discarded() {
    both(|kind| {
        let f = fx(kind);
        let r = f.remember(json!({"text": "The deploy pipeline uses blue green switches"}));
        let engine = Arc::downgrade(&f.engine);
        let once = AtomicBool::new(false);
        let target = r.clone();
        *f.embedder.hook.lock().unwrap() = Some(Box::new(move |_| {
            // While the vector is computed outside any transaction, a foreground write changes
            // the memory (retract, then restore: two row_version bumps).
            if once.swap(true, Ordering::SeqCst) {
                return;
            }
            let e = engine.upgrade().unwrap();
            for action in ["retract", "restore"] {
                let req = json!({"meta": {"agent": "agt"}, "input": {"ref": target, "action": action}});
                let reply = e.handle_json(&Caller::agent("agt", "dev_agt"), "Revise", &req.to_string());
                assert!(reply.ok());
            }
        }));
        f.drain();
        assert_eq!(
            f.embedder.calls.load(Ordering::SeqCst),
            2,
            "{kind:?}: the stale result was recomputed"
        );
        assert_eq!(f.get(&r)["stage"], "consolidated");
        assert_eq!(f.hits("The deploy pipeline uses blue green switches", 1), vec!["1".to_string()]);
        *f.embedder.hook.lock().unwrap() = None;
    });
}

#[test]
fn a_restored_memory_is_a_vector_candidate_again() {
    both(|kind| {
        let f = fx(kind);
        let r = f.remember(json!({"text": "Feature flags guard every migration"}));
        f.drain();
        assert_eq!(f.hits("Feature flags guard every migration", 1), vec!["1".to_string()]);
        let agent = Caller::agent("agt", "dev_agt");
        let req = |a: &str| json!({"meta": {"agent": "agt"}, "input": {"ref": r, "action": a}});
        assert!(f.call(&agent, "Revise", req("retract"))["error"].is_null());
        assert!(f.hits("Feature flags guard every migration", 1).is_empty(), "{kind:?}: retracted");
        assert!(f.call(&agent, "Revise", req("restore"))["error"].is_null());
        assert_eq!(
            f.hits("Feature flags guard every migration", 1),
            vec!["1".to_string()],
            "{kind:?}: restored"
        );
    });
}

#[test]
fn link_stage_supersedes_and_types_entities_through_the_engine() {
    both(|kind| {
        let f = fx(kind);
        f.engine.pause(None);
        let old = f.remember(json!({"text": "Billing_Service runs release 2.3.", "kind": "fact",
            "triple": {"subject": "Billing_Service", "predicate": "VERSION", "object": "2.3"}}));
        // A back-dated value: it loses to the newer one and ends where that one starts.
        let new = f.remember(json!({"text": "Billing_Service runs release 2.4.", "kind": "fact",
            "triple": {"subject": "Billing_Service", "predicate": "VERSION", "object": "2.4"},
            "valid_from": "2026-03-01T10:00:00.000Z"}));
        let back = f.remember(json!({"text": "Billing_Service ran release 2.2.", "kind": "fact",
            "triple": {"subject": "Billing_Service", "predicate": "VERSION", "object": "2.2"},
            "valid_from": "2026-02-01T00:00:00.000Z"}));
        let typed = f.remember(
            json!({"text": "Ana_Ruiz reviews the Style_Guide.", "about": ["Ana_Ruiz", "Style_Guide"],
            "entity_kinds": {"Ana_Ruiz": "person", "Style_Guide": "document"}}),
        );
        let dup = f.remember(json!({"text": "Ana_Ruiz reviews the  STYLE_GUIDE.", "about": ["Ana_Ruiz"]}));
        assert_eq!(f.get(&old)["valid_to"], Value::Null, "nothing supersedes before the link stage");
        f.drain();
        assert_eq!(f.get(&old)["valid_to"], "2026-03-01T10:00:00.000Z", "{kind:?}");
        assert_eq!(f.get(&new)["valid_to"], Value::Null);
        assert_eq!(
            f.get(&back)["valid_to"],
            "2026-03-01T09:00:00.000Z",
            "{kind:?}: a back-dated value never cuts a newer one"
        );
        assert_eq!(f.get(&old)["status"], "active");
        let m = f.get(&typed);
        let mentions = m["mentions"].as_array().unwrap().len();
        assert_eq!(mentions, 2, "{kind:?}: {m}");
        let d = f.get(&dup);
        assert_eq!(d["status"], "retired", "{kind:?}: a content duplicate is merged: {d}");
        assert_eq!(d["retired_reason"], "merged");
        let about = f.call(
            &Caller::agent("agt", "dev_agt"),
            "List",
            json!({"meta": {"agent": "agt"}, "input": {"about": "ana_ruiz"}}),
        );
        assert_eq!(about["data"]["total"], 1, "{kind:?}: {about}");
    });
}

#[test]
fn reopen_after_eviction_sees_every_write() {
    for kind in [BackendKind::Memory, BackendKind::Sqlite] {
        let inst = kind.make().unwrap();
        let cfg = EngineConfig {
            max_open_stores: 1,
            ..Default::default()
        };
        let engine = Engine::open(cfg, inst.backend.clone(), Arc::new(VirtualClock::new(T0)), Arc::new(SeqIds::new(9)));
        let call = |c: &Caller, m: &str, v: Value| engine.handle_json(c, m, &v.to_string()).to_amp_json().to_value();
        for a in ["agt_1", "agt_2"] {
            let r = call(
                &Caller::admin("adm"),
                "AgentCreate",
                json!({"meta": {}, "input": {"agent_id": a, "display_name": a}}),
            );
            assert!(r["error"].is_null(), "{r}");
        }
        for i in 0..6 {
            let a = if i % 2 == 0 { "agt_1" } else { "agt_2" };
            let r = call(
                &Caller::agent(a, format!("dev_{a}")),
                "Remember",
                json!({"meta": {"agent": a}, "input": {"text": format!("write number {i} of {a}")}}),
            );
            assert!(r["error"].is_null(), "{r}");
        }
        // The memory backend keeps its own handle of every store, so only SQLite's are evicted.
        if kind == BackendKind::Sqlite {
            assert!(engine.open_stores() <= 1, "LRU eviction at max_open");
        }
        for a in ["agt_1", "agt_2"] {
            let r = call(
                &Caller::agent(a, format!("dev_{a}")),
                "List",
                json!({"meta": {"agent": a}, "input": {"mode": "count"}}),
            );
            assert_eq!(r["data"]["total"], 3, "{kind:?} {a}: {r}");
        }
        drop(inst);
    }
}

#[test]
fn a_two_sentence_gist_gets_an_aside_key_that_vector_recall_searches() {
    both(|kind| {
        let f = fx(kind);
        // The fact said in passing is the second sentence: the aside key holds it alone.
        let aside = f.remember(
            json!({"text": "Can you suggest breakfast recipes for busy mornings? By the way, an otolaryngologist diagnosed my sinusitis."}),
        );
        for t in [
            "Breakfast recipes for busy mornings with oats",
            "Suggest quick recipes for weekday mornings",
            "Busy mornings need simple breakfast ideas",
        ] {
            f.remember(json!({"text": t}));
        }
        f.drain();
        assert_eq!(
            f.embedder.calls.load(Ordering::SeqCst),
            4 + 1,
            "{kind:?}: four gists and one aside key"
        );
        f.engine.set_recall_generators(agent_memory_core::read::recall::Generators {
            lexical: false,
            vector: true,
            graph: false,
        });
        let r = f.call(
            &Caller::agent("agt", "dev_agt"),
            "Recall",
            json!({"meta": {"agent": "agt"}, "input": {"query": "otolaryngologist diagnosed sinusitis", "k": 1}}),
        );
        assert!(r["error"].is_null(), "{r}");
        assert_eq!(r["data"]["memories"][0]["ref"].as_str(), Some(aside.as_str()), "{kind:?}: {r}");
    });
}

#[test]
fn a_restored_memory_is_an_aside_candidate_again() {
    both(|kind| {
        let f = fx(kind);
        let aside = f.remember(
            json!({"text": "Can you suggest breakfast recipes for busy mornings? By the way, an otolaryngologist diagnosed my sinusitis."}),
        );
        for t in [
            "Breakfast recipes for busy mornings with oats",
            "Suggest quick recipes for weekday mornings",
            "Busy mornings need simple breakfast ideas",
            // Closer than the memory's main key, farther than its aside key.
            "A doctor diagnosed my sinusitis",
        ] {
            f.remember(json!({"text": t}));
        }
        f.drain();
        f.engine.set_recall_generators(agent_memory_core::read::recall::Generators {
            lexical: false,
            vector: true,
            graph: false,
        });
        let agent = Caller::agent("agt", "dev_agt");
        let top = || {
            let r = f.call(
                &agent,
                "Recall",
                json!({"meta": {"agent": "agt"}, "input": {"query": "otolaryngologist diagnosed sinusitis", "k": 1}}),
            );
            assert!(r["error"].is_null(), "{r}");
            r["data"]["memories"][0]["ref"].as_str().map(str::to_string)
        };
        let req = |a: &str| json!({"meta": {"agent": "agt"}, "input": {"ref": aside, "action": a}});
        // Retracted before the first recall: both indexes are built with it flagged retired.
        assert!(f.call(&agent, "Revise", req("retract"))["error"].is_null());
        assert_ne!(top().as_deref(), Some(aside.as_str()), "{kind:?}: retracted");
        // The restore must reach the aside index too, not only the main one: through its main key
        // alone the memory ranks below the decoy.
        assert!(f.call(&agent, "Revise", req("restore"))["error"].is_null());
        assert_eq!(top().as_deref(), Some(aside.as_str()), "{kind:?}: restored");
        assert_eq!(top().as_deref(), Some(aside.as_str()), "{kind:?}: and stays found");
    });
}

#[test]
fn existing_bank_keeps_stored_centre_while_new_bank_uses_new_centre() {
    let dir = agent_memory_testkit::backends::TempDir::new("centre-upgrade").unwrap();
    let old_center = vec![0.3; DIMS];
    let new_center = vec![0.25; DIMS];
    let old_embedder = Arc::new(FakeEmbedder::with_center(old_center.clone()));
    let new_embedder = Arc::new(FakeEmbedder::with_center(new_center.clone()));
    let old_space_name = old_embedder.space().space_name();
    let new_space_name = new_embedder.space().space_name();
    assert_ne!(old_space_name, new_space_name);

    let open = |emb: Arc<FakeEmbedder>| {
        let backend =
            agent_memory_store_sqlite::SqliteBackend::open(agent_memory_store_sqlite::SqliteConfig::new(dir.path.clone())).unwrap();
        let engine = Engine::open(
            EngineConfig::default(),
            Arc::new(backend),
            Arc::new(VirtualClock::new(T0)),
            Arc::new(SeqIds::new(100)),
        )
        .with_embedder(emb);
        engine.set_recall_generators(agent_memory_core::read::recall::Generators {
            lexical: false,
            vector: true,
            graph: false,
        });
        Arc::new(engine)
    };
    let call_engine = |engine: &Engine, caller: &Caller, method: &str, req: Value| -> Value {
        engine.handle_json(caller, method, &req.to_string()).to_amp_json().to_value()
    };
    let drain_agent = |engine: &Engine, agent: &str| {
        engine
            .drain(Some(&agent.to_string()), Instant::now() + Duration::from_secs(30))
            .unwrap();
    };

    // 1. Create an existing bank under the old centre and encode a multi-sentence memory (exercising
    // both the main space and its `#aside` space).
    let existing_mem = {
        let engine = open(old_embedder.clone());
        let r = call_engine(
            &engine,
            &Caller::admin("adm"),
            "AgentCreate",
            json!({"meta": {}, "input": {"agent_id": "agt_old", "display_name": "Old"}}),
        );
        assert!(r["error"].is_null(), "{r}");
        let r = call_engine(
            &engine,
            &Caller::agent("agt_old", "dev_agt_old"),
            "Remember",
            json!({"meta": {"agent": "agt_old"}, "input": {"text": "The lighthouse lens rotates every twelve seconds. By the way, the keeper stores spare kerosene lanterns in the cellar."}}),
        );
        assert!(r["error"].is_null(), "{r}");
        drain_agent(&engine, "agt_old");
        r["data"]["written"][0]["ref"].as_str().unwrap().to_string()
    };

    // 2. Reopen the same data root with the new centre (simulating an upgrade).
    let added_mem = {
        let engine = open(new_embedder.clone());
        // Pre-existing memory is found via vector-only recall (both main and `#aside`) without
        // rewriting stored data.
        let r = call_engine(
            &engine,
            &Caller::agent("agt_old", "dev_agt_old"),
            "Recall",
            json!({"meta": {"agent": "agt_old"}, "input": {"query": "lighthouse lens rotates", "k": 1}}),
        );
        assert!(r["error"].is_null(), "{r}");
        assert_eq!(r["data"]["memories"][0]["ref"].as_str(), Some(existing_mem.as_str()), "{r}");

        // New multi-sentence memory in the existing bank reuses the old main + `#aside` pair
        // (no second pair created).
        let r = call_engine(
            &engine,
            &Caller::agent("agt_old", "dev_agt_old"),
            "Remember",
            json!({"meta": {"agent": "agt_old"}, "input": {"text": "Harbor foghorn sounds twice at dusk. Also, the ferry dock repairs finish on Thursday."}}),
        );
        assert!(r["error"].is_null(), "{r}");
        let added_mem = r["data"]["written"][0]["ref"].as_str().unwrap().to_string();
        drain_agent(&engine, "agt_old");

        // A brand-new bank created after the upgrade gets the new centre for both main and `#aside`.
        let r = call_engine(
            &engine,
            &Caller::admin("adm"),
            "AgentCreate",
            json!({"meta": {}, "input": {"agent_id": "agt_new", "display_name": "New"}}),
        );
        assert!(r["error"].is_null(), "{r}");
        let r = call_engine(
            &engine,
            &Caller::agent("agt_new", "dev_agt_new"),
            "Remember",
            json!({"meta": {"agent": "agt_new"}, "input": {"text": "Tide charts are posted near the pier. Incidentally, the harbormaster opens at seven."}}),
        );
        assert!(r["error"].is_null(), "{r}");
        drain_agent(&engine, "agt_new");

        // Verify single main + `#aside` space pair on both banks directly.
        let old_aside_name = format!("{old_space_name}{}", agent_memory_core::model::vectors::ASIDE_SUFFIX);
        let old_store = engine.store("agt_old").unwrap().unwrap();
        let mut old_spaces = old_store.read().unwrap().spaces().unwrap();
        old_spaces.sort_by(|a, b| a.name.cmp(&b.name));
        assert_eq!(old_spaces.len(), 2, "existing bank keeps a single main+#aside pair: {old_spaces:?}");
        assert_eq!(old_spaces[0].name, old_space_name);
        assert_eq!(old_spaces[0].code_center, old_center);
        assert_eq!(old_spaces[1].name, old_aside_name);
        assert_eq!(old_spaces[1].code_center, old_center);

        let new_aside_name = format!("{new_space_name}{}", agent_memory_core::model::vectors::ASIDE_SUFFIX);
        let new_store = engine.store("agt_new").unwrap().unwrap();
        let mut new_spaces = new_store.read().unwrap().spaces().unwrap();
        new_spaces.sort_by(|a, b| a.name.cmp(&b.name));
        assert_eq!(new_spaces.len(), 2, "new bank uses new main+#aside pair: {new_spaces:?}");
        assert_eq!(new_spaces[0].name, new_space_name);
        assert_eq!(new_spaces[0].code_center, new_center);
        assert_eq!(new_spaces[1].name, new_aside_name);
        assert_eq!(new_spaces[1].code_center, new_center);
        added_mem
    };

    // 3. Reopen under the old centre (simulating downgrade): existing bank finds both pre-upgrade
    // and post-upgrade memories (including `#aside`) via vector-only recall.
    {
        let engine = open(old_embedder);
        for query in ["harbor foghorn dusk", "ferry dock repairs finish Thursday"] {
            let r = call_engine(
                &engine,
                &Caller::agent("agt_old", "dev_agt_old"),
                "Recall",
                json!({"meta": {"agent": "agt_old"}, "input": {"query": query, "k": 1}}),
            );
            assert!(r["error"].is_null(), "{query}: {r}");
            assert_eq!(r["data"]["memories"][0]["ref"].as_str(), Some(added_mem.as_str()), "{query}: {r}");
        }
    }
}

/// A bank that a program with a new centre began and an older one went on with: the older one finds its space only by its
/// own name, so it began a second one. Its engine is opened by the program with the new centre again, with nothing run yet.
struct TwoCentres {
    engine: Arc<Engine>,
    older: Arc<FakeEmbedder>,
    newer: Arc<FakeEmbedder>,
    dir: agent_memory_testkit::backends::TempDir,
}

impl TwoCentres {
    fn new(first: &[String], later: &[String]) -> Self {
        let mut f = TwoCentres {
            engine: fx(BackendKind::Memory).engine,
            older: Arc::new(FakeEmbedder::new()),
            newer: Arc::new(FakeEmbedder::with_center(vec![0.25; DIMS])),
            dir: agent_memory_testkit::backends::TempDir::new("two-centres").unwrap(),
        };
        f.reopen();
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
        let config = agent_memory_store_sqlite::SqliteConfig::new(self.dir.path.clone());
        let backend = agent_memory_store_sqlite::SqliteBackend::open(config).unwrap();
        let clock = Arc::new(VirtualClock::new(T0));
        let engine =
            Engine::open(EngineConfig::default(), Arc::new(backend), clock, Arc::new(SeqIds::new(100))).with_embedder(self.newer.clone());
        engine.set_recall_generators(agent_memory_core::read::recall::Generators {
            lexical: false,
            vector: true,
            graph: false,
        });
        self.engine = Arc::new(engine);
    }

    fn remember(&self, texts: &[String]) {
        for t in texts {
            let req = json!({"meta": {"agent": "agt"}, "input": {"text": t}}).to_string();
            let r = self.engine.handle_json(&Caller::agent("agt", "dev_agt"), "Remember", &req);
            assert!(r.to_amp_json().to_value()["error"].is_null());
        }
        self.settle();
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

#[test]
fn moving_to_one_space_goes_on_after_a_restart_and_hides_nothing_meanwhile() {
    let mut f = TwoCentres::new(&notes(0, 300), &notes(300, 302));
    for _ in 0..8 {
        assert_eq!(f.found("bravo299 charlie299"), notes(299, 300)[0]);
        if f.spaces().len() == 1 {
            break;
        }
        agent_memory_core::pipeline::run_round(&f.engine, &"agt".to_string(), true).unwrap();
        f.reopen();
    }
    f.settle();
    assert_eq!(f.spaces(), [f.older.space().space_name()]);
    for i in [0, 150, 299, 301] {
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
