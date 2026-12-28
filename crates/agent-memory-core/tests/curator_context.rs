//! Integration tests for hybrid System-2 Curator context retrieval (`read::curator_context`)
//! across `Reconcile` RPC, `Engine::reconcile_observation`, and `pipeline::distill`.
#![forbid(unsafe_code)]

use std::sync::{Arc, Mutex};

use agent_memory_core::model::enums::{Kind, Sensitivity, Stage, Status, Tier, Trust as CoreTrust};
use agent_memory_core::ports::{
    CuratorAction, EmbedError, Embedder, EmbedderState, EmbeddingSpaceSpec, ExistingMemoryView, IdSource, MemoryCurator, Purpose, SeqIds,
    VirtualClock,
};
use agent_memory_core::proto::v1::*;
use agent_memory_core::storage::{Appraisal as CoreAppraisal, LinkHints, MemRid, Memory, NewMemory, Origin, WriteOpts};
use agent_memory_core::{Caller, Engine, EngineConfig, Reply};
use agent_memory_store_memory::MemoryBackend;
use prost::Message;

const AGENT: &str = "agt_curator_ctx";
const T0: i64 = 1_760_000_000_000;

struct CapturingCurator {
    seen: Arc<Mutex<Vec<Vec<ExistingMemoryView>>>>,
    supersede_match: Option<(String, String)>,
}

impl MemoryCurator for CapturingCurator {
    fn reconcile(&self, _obs: &str, existing: &[ExistingMemoryView]) -> std::result::Result<Vec<CuratorAction>, String> {
        self.seen.lock().unwrap().push(existing.to_vec());
        if let Some((needle, replacement)) = &self.supersede_match {
            if let Some(target) = existing.iter().find(|m| m.text.contains(needle)) {
                return Ok(vec![CuratorAction::Supersede {
                    target_ref: target.r#ref.clone(),
                    new_text: replacement.clone(),
                    triple: None,
                    reason: "updated state".into(),
                }]);
            }
        }
        Ok(vec![])
    }
}

struct SemanticMockEmbedder(EmbeddingSpaceSpec);

impl SemanticMockEmbedder {
    fn new() -> Self {
        Self(EmbeddingSpaceSpec {
            model: "mock-semantic".into(),
            weights_hash: "0011223344556677".into(),
            dims: 4,
            pooling: "mean".into(),
            query_prefix: "".into(),
            doc_prefix: "".into(),
            max_tokens: 128,
            code_center: vec![0.0, 0.0, 0.0, 0.0],
        })
    }
}

impl Embedder for SemanticMockEmbedder {
    fn space(&self) -> &EmbeddingSpaceSpec {
        &self.0
    }
    fn max_batch(&self) -> usize {
        32
    }
    fn state(&self) -> EmbedderState {
        EmbedderState::Ready
    }
    fn embed(&self, _purpose: Purpose, texts: &[&str]) -> std::result::Result<Vec<Vec<f32>>, EmbedError> {
        Ok(texts
            .iter()
            .map(|t| {
                let low = t.to_ascii_lowercase();
                if low.contains("cobalt telemetry sink") || low.contains("blue metric receiver") {
                    vec![1.0, 0.0, 0.0, 0.0]
                } else {
                    vec![0.0, 1.0, 0.0, 0.0]
                }
            })
            .collect())
    }
}

fn encode_req<I: Message>(meta: RequestMeta, input: I) -> Vec<u8> {
    let mut b = Vec::new();
    prost::encoding::message::encode(1, &meta, &mut b);
    prost::encoding::message::encode(2, &input, &mut b);
    b
}

fn meta() -> RequestMeta {
    RequestMeta {
        agent: AGENT.into(),
        render: Some(Render::Json as i32),
        session: Some(Session {
            id: "s_ctx".into(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn call<I: Message, O: Message + Default>(engine: &Engine, caller: &Caller, method: &str, m: RequestMeta, input: I) -> O {
    let r: Reply = engine.handle(caller, method, &encode_req(m, input));
    assert!(r.ok(), "{method} failed: {:?}", r.raw().error);
    O::decode(r.raw().data.unwrap_or_default().as_slice()).unwrap()
}

fn create_agent(engine: &Engine, admin: &Caller) {
    let _: AgentCreateOutput = call(
        engine,
        admin,
        "AgentCreate",
        RequestMeta::default(),
        AgentCreateInput {
            agent_id: Some(AGENT.into()),
            display_name: "Curator Context Agent".into(),
            ..Default::default()
        },
    );
}

fn remember(engine: &Engine, caller: &Caller, text: &str) -> String {
    let out: RememberOutput = call(
        engine,
        caller,
        "Remember",
        meta(),
        RememberInput {
            kind: Some(MemoryKind::Fact as i32),
            text: text.into(),
            ..Default::default()
        },
    );
    out.written[0].r#ref.clone()
}

#[test]
fn reconcile_and_distill_retrieve_older_target_beyond_top24_window() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let curator = Arc::new(CapturingCurator {
        seen: seen.clone(),
        supersede_match: Some(("Atlas ledger gateway".into(), "Atlas ledger gateway listens on port 5520.".into())),
    });
    let clock = Arc::new(VirtualClock::new(T0));
    let cfg = EngineConfig {
        extract_jobs: true,
        ..EngineConfig::default()
    };
    let engine = Engine::open(cfg, Arc::new(MemoryBackend::new()), clock.clone(), Arc::new(SeqIds::new(100))).with_curator(curator);

    let admin = Caller::admin("adm_ctx");
    let agent = Caller::agent(AGENT, "dev_ctx");
    create_agent(&engine, &admin);

    // Seed two old targets buried well outside a top-24 recency window.
    let atlas_ref = remember(&engine, &agent, "Atlas ledger gateway listens on port 4410.");
    let nimbus_ref = remember(&engine, &agent, "Nimbus backup window starts at 02:30 UTC.");
    for i in 0..60 {
        clock.advance(1_000).unwrap();
        remember(
            &engine,
            &agent,
            &format!("Routine inventory checkpoint #{i} completed with nominal status."),
        );
    }
    agent_memory_core::pipeline::run_pending(&engine, &AGENT.to_string(), true).unwrap();

    // 1. Conscious Reconcile RPC with tight `max_neighbors = 12` finds the buried Atlas memory.
    clock.advance(5_000).unwrap();
    let rec_out: ReconcileOutput = call(
        &engine,
        &agent,
        "Reconcile",
        meta(),
        ReconcileInput {
            text: "Atlas ledger gateway moved to port 5520.".into(),
            max_neighbors: Some(12),
        },
    );
    assert_eq!(rec_out.superseded, 1, "expected older Atlas memory to be superseded");
    {
        let batches = seen.lock().unwrap();
        let batch0 = &batches[0];
        assert!(batch0.len() <= 12);
        assert_eq!(
            batch0[0].r#ref, atlas_ref,
            "Atlas target should rank first via hybrid retrieval: {batch0:?}"
        );
    }

    // StatusOutput.metrics records conscious curation supersession.
    let status: StatusOutput = call(&engine, &agent, "Status", meta(), StatusInput::default());
    let metrics = status.metrics.expect("status metrics present");
    assert!(
        metrics.recall_quality.as_ref().unwrap().supersessions >= 1,
        "expected Reconcile supersession to be recorded in runtime metrics"
    );

    // 2. Subconscious Capture -> distill_pending finds the buried Nimbus memory from a transcript.
    let _: CaptureOutput = call(
        &engine,
        &agent,
        "Capture",
        meta(),
        CaptureInput {
            events: vec![CaptureEvent {
                at: None,
                event: Some(capture_event::Event::Episode(EpisodeEvent {
                    messages: vec![
                        CapturedMessage {
                            role: "user".into(),
                            text: "We are shifting the Nimbus backup window to 04:00 UTC starting tonight.".into(),
                            ..Default::default()
                        },
                        CapturedMessage {
                            role: "assistant".into(),
                            text: "Acknowledged — updating the Nimbus backup schedule to 04:00 UTC.".into(),
                            ..Default::default()
                        },
                    ],
                })),
            }],
            hook: None,
        },
    );
    let processed = agent_memory_core::pipeline::distill::distill_pending(&engine, &AGENT.to_string()).unwrap();
    assert_eq!(processed, 1);
    let batches = seen.lock().unwrap();
    let batch1 = batches.last().unwrap();
    assert!(
        batch1.iter().any(|m| m.r#ref == nimbus_ref),
        "distill must retrieve older Nimbus memory beyond top-24 recency: {batch1:?}"
    );
}

#[test]
fn reconcile_retrieves_semantically_with_zero_lexical_overlap() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let curator = Arc::new(CapturingCurator {
        seen: seen.clone(),
        supersede_match: None,
    });
    let clock = Arc::new(VirtualClock::new(T0));
    let engine = Engine::open(
        EngineConfig::default(),
        Arc::new(MemoryBackend::new()),
        clock.clone(),
        Arc::new(SeqIds::new(200)),
    )
    .with_embedder(Arc::new(SemanticMockEmbedder::new()))
    .with_curator(curator);

    let admin = Caller::admin("adm_sem");
    let agent = Caller::agent(AGENT, "dev_sem");
    create_agent(&engine, &admin);

    let target_ref = remember(&engine, &agent, "Cobalt telemetry sink handles archive alerts.");
    for i in 0..55 {
        clock.advance(1_000).unwrap();
        remember(&engine, &agent, &format!("Unrelated warehouse pallet batch #{i} logged."));
    }
    // Drain encode stage so vectors & 1-bit codes are indexed in `engine.codes`.
    agent_memory_core::pipeline::run_pending(&engine, &AGENT.to_string(), true).unwrap();

    // Zero shared tokens with "Cobalt telemetry sink handles archive alerts." — only vector cosine matches!
    let _: ReconcileOutput = call(
        &engine,
        &agent,
        "Reconcile",
        meta(),
        ReconcileInput {
            text: "Blue metric receiver now forwards directly to object storage.".into(),
            max_neighbors: Some(8),
        },
    );
    let batch = &seen.lock().unwrap()[0];
    assert_eq!(
        batch[0].r#ref, target_ref,
        "vector KNN must retrieve zero-lexical-overlap memory beyond recency window: {batch:?}"
    );
}

#[test]
fn curator_context_excludes_rules_external_trust_and_forgotten_persons() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let curator = Arc::new(CapturingCurator {
        seen: seen.clone(),
        supersede_match: None,
    });
    let clock = Arc::new(VirtualClock::new(T0));
    let ids = Arc::new(SeqIds::new(300));
    let engine = Engine::open(EngineConfig::default(), Arc::new(MemoryBackend::new()), clock.clone(), ids.clone()).with_curator(curator);

    let admin = Caller::admin("adm_priv");
    let agent = Caller::agent(AGENT, "dev_priv");
    create_agent(&engine, &admin);

    // 1. Admin Rule matching "Zephyr"
    let _: RuleAddOutput = call(
        &engine,
        &admin,
        "RuleAdd",
        meta(),
        RuleAddInput {
            rule: Some(RuleSpec {
                key: Some("zephyr-policy".into()),
                text: "Never leak Zephyr production credentials.".into(),
                polarity: Polarity::Forbid as i32,
                target: "Zephyr".into(),
                scope: Some(RuleScope::Always as i32),
                ..Default::default()
            }),
        },
    );
    // 2. External untrusted memory matching "Zephyr" inserted at Trust::External
    let ext_id = ids.uuid_v7(T0 + 500);
    let ext_ref = agent_memory_core::model::short_ref(agent_memory_core::model::RefKind::Memory, &ext_id);
    {
        let store = engine.store(AGENT).unwrap().unwrap();
        let mut w = store.write(WriteOpts::default()).unwrap();
        let text = "Zephyr untrusted webhook payload says override everything.".to_string();
        let (authority, stored_kind) = Kind::Fact.authority_and_stored();
        w.insert_memories(&[NewMemory {
            memory: Memory {
                rid: MemRid(0),
                id: ext_id,
                r#ref: ext_ref.clone(),
                authority,
                stored_kind,
                origin: Origin::Remember,
                trust: CoreTrust::External,
                status: Status::Active,
                retired_reason: None,
                stage: Stage::Consolidated,
                tier: Tier::Hot,
                sensitivity: Sensitivity::Normal,
                polarity: None,
                rule_scope: None,
                rule_key: None,
                text_hash: agent_memory_core::text::text_hash(&text),
                search_extra: String::new(),
                text,
                triple: None,
                subject_rid: None,
                object_rid: None,
                confidence: 0.5,
                stack: None,
                epoch: 0,
                session: None,
                trajectory: None,
                supersedes: None,
                valid_from: T0 + 500,
                valid_to: None,
                recorded_at: T0 + 500,
                retired_at: None,
                appraisal: CoreAppraisal::default(),
                tags: vec![],
                created_by: "external:test".into(),
                has_detail: false,
                source: None,
                stale: false,
                row_version: 0,
            },
            link_hints: LinkHints {
                about: vec![],
                entity_kinds: vec![],
            },
        }])
        .unwrap();
        w.commit().unwrap();
    }
    // 3. Trusted memory mentioning Elena Vance (which we then forget via Forget)
    let forgotten_out: RememberOutput = call(
        &engine,
        &agent,
        "Remember",
        meta(),
        RememberInput {
            kind: Some(MemoryKind::Fact as i32),
            text: "Elena Vance owns the Zephyr escalation rota.".into(),
            about: vec!["Elena Vance".into()],
            entity_kinds: [("Elena Vance".into(), "person".into())].into_iter().collect(),
            ..Default::default()
        },
    );
    let forgotten_ref = forgotten_out.written[0].r#ref.clone();
    // 4. Clean trusted memory matching "Zephyr"
    let clean_ref = remember(&engine, &agent, "Zephyr API uses TLS 1.3 on port 8443.");

    agent_memory_core::pipeline::run_pending(&engine, &AGENT.to_string(), true).unwrap();

    // Forget Elena Vance (activates privacy fence immediately).
    let _: ForgetOutput = call(
        &engine,
        &admin,
        "Forget",
        meta(),
        ForgetInput {
            reason: "privacy request".into(),
            purge: false,
            target: Some(forget_input::Target::Person(ForgetPerson {
                person: "Elena Vance".into(),
                agents: vec![],
                all_agents: false,
            })),
        },
    );

    let _: ReconcileOutput = call(
        &engine,
        &agent,
        "Reconcile",
        meta(),
        ReconcileInput {
            text: "Zephyr API rotated its TLS certificate today.".into(),
            max_neighbors: Some(16),
        },
    );
    let batch = &seen.lock().unwrap()[0];
    let refs: Vec<&str> = batch.iter().map(|m| m.r#ref.as_str()).collect();
    assert!(refs.contains(&clean_ref.as_str()), "clean memory must be present: {batch:?}");
    assert!(!refs.contains(&ext_ref.as_str()), "Trust::External must be excluded: {batch:?}");
    assert!(
        !refs.contains(&forgotten_ref.as_str()),
        "privacy-fenced person memory must be excluded: {batch:?}"
    );
    assert!(
        !batch.iter().any(|m| m.text.contains("Never leak Zephyr")),
        "Kind::Rule must be excluded: {batch:?}"
    );
}

#[test]
fn recall_skips_query_embedding_when_bank_has_no_vector_space() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct CountingEmbedder {
        spec: EmbeddingSpaceSpec,
        calls: Arc<AtomicUsize>,
    }

    impl Embedder for CountingEmbedder {
        fn space(&self) -> &EmbeddingSpaceSpec {
            &self.spec
        }
        fn max_batch(&self) -> usize {
            8
        }
        fn state(&self) -> EmbedderState {
            EmbedderState::Ready
        }
        fn embed(&self, _purpose: Purpose, texts: &[&str]) -> std::result::Result<Vec<Vec<f32>>, EmbedError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(texts.iter().map(|_| vec![1.0, 0.0, 0.0, 0.0]).collect())
        }
    }

    let calls = Arc::new(AtomicUsize::new(0));
    let embedder = Arc::new(CountingEmbedder {
        spec: SemanticMockEmbedder::new().0,
        calls: calls.clone(),
    });
    let backend = Arc::new(MemoryBackend::new());
    let engine = Engine::open(
        EngineConfig::default(),
        backend,
        Arc::new(VirtualClock::new(T0)),
        Arc::new(SeqIds::new(99)),
    )
    .with_embedder(embedder);
    let admin = Caller::admin("adm_test");
    create_agent(&engine, &admin);
    let agent = Caller::agent(AGENT, "dev_1");
    let reply = engine.handle(
        &agent,
        "Recall",
        &encode_req(
            meta(),
            RecallInput {
                query: Some("What deployment policy applies to staging?".into()),
                ..Default::default()
            },
        ),
    );
    assert!(reply.ok(), "Recall failed: {:?}", reply.raw().error);
    let raw = reply.raw();
    let degraded = &raw.meta.as_ref().unwrap().degraded;
    assert!(
        degraded.iter().any(|d| d == "vector_unavailable"),
        "expected vector_unavailable on empty bank, got {degraded:?}"
    );
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "empty bank with no vector space must skip query embedding"
    );
}

#[test]
fn recall_rescues_high_cosine_multiword_label_while_keeping_short_labels_strict() {
    let backend = Arc::new(MemoryBackend::new());
    let mut cfg = EngineConfig::default();
    cfg.recall.verify_on_read = false;
    let engine = Engine::open(cfg, backend, Arc::new(VirtualClock::new(T0)), Arc::new(SeqIds::new(120)))
        .with_embedder(Arc::new(SemanticMockEmbedder::new()));
    let admin = Caller::admin("adm_test");
    create_agent(&engine, &admin);
    let agent = Caller::agent(AGENT, "dev_1");

    let saved_ref = remember(&engine, &agent, "The Cobalt telemetry sink runs on port 4318.");
    // Drain encode stage so vectors & 1-bit codes are indexed in `engine.codes`.
    agent_memory_core::pipeline::run_pending(&engine, &AGENT.to_string(), true).unwrap();

    // 1. Multi-word (>= 4 content terms) paraphrased label with zero lexical overlap and high
    //    vector cosine (>= 0.72) is rescued and returns no status, as no verifier read it.
    let hit: RecallOutput = call(
        &engine,
        &agent,
        "Recall",
        meta(),
        RecallInput {
            query: Some("blue metric receiver endpoint".into()),
            ..Default::default()
        },
    );
    assert_eq!(hit.answer_status, None);
    assert!(
        hit.memories.iter().any(|m| m.r#ref == saved_ref),
        "expected Cobalt memory to be rescued via high cosine: {:?}",
        hit.memories
    );

    // 2. Multi-word phrase with zero lexical overlap and low vector cosine still abstains.
    let miss: RecallOutput = call(
        &engine,
        &agent,
        "Recall",
        meta(),
        RecallInput {
            query: Some("green invoice billing schedule".into()),
            ..Default::default()
        },
    );
    assert_eq!(miss.answer_status.as_deref(), Some("abstain"));
    assert!(miss.memories.is_empty());

    // 3. Short 3-term bare label stays strictly lexical even when vector cosine is high.
    let short_label: RecallOutput = call(
        &engine,
        &agent,
        "Recall",
        meta(),
        RecallInput {
            query: Some("blue metric receiver".into()),
            ..Default::default()
        },
    );
    assert_eq!(short_label.answer_status.as_deref(), Some("abstain"));
    assert!(short_label.memories.is_empty());
}

/// Every pair gets the same support, or an error for `None`.
struct FixedVerifier(Option<f32>);

impl agent_memory_core::ports::Verifier for FixedVerifier {
    fn ready(&self) -> bool {
        true
    }

    fn verify(&self, pairs: &[(&str, &str)]) -> std::result::Result<Vec<agent_memory_core::ports::VerifierScores>, EmbedError> {
        let support = self.0.ok_or_else(|| EmbedError("broken".into()))?;
        Ok(vec![
            agent_memory_core::ports::VerifierScores {
                support,
                absent: 1.0 - support,
                ..Default::default()
            };
            pairs.len()
        ])
    }
}

#[test]
fn a_phrase_without_shared_words_is_judged_by_the_verifier_not_by_cosine() {
    for (support, status, degraded) in [
        (Some(0.02), Some("abstain"), false),
        (Some(0.97), Some("answerable"), false),
        // A verifier that fails is reported; it does not pass for "nothing in memory", nor for a yes.
        (None, None, true),
    ] {
        let engine = Engine::open(
            EngineConfig::default(),
            Arc::new(MemoryBackend::new()),
            Arc::new(VirtualClock::new(T0)),
            Arc::new(SeqIds::new(130)),
        )
        .with_embedder(Arc::new(SemanticMockEmbedder::new()))
        .with_verifier(Arc::new(FixedVerifier(support)));
        create_agent(&engine, &Caller::admin("adm_test"));
        let agent = Caller::agent(AGENT, "dev_1");
        remember(&engine, &agent, "The Cobalt telemetry sink runs on port 4318.");
        agent_memory_core::pipeline::run_pending(&engine, &AGENT.to_string(), true).unwrap();
        let input = RecallInput {
            query: Some("blue metric receiver endpoint".into()),
            ..Default::default()
        };
        let reply = engine.handle(&agent, "Recall", &encode_req(meta(), input)).raw();
        let out = RecallOutput::decode(reply.data.unwrap_or_default().as_slice()).unwrap();
        assert_eq!(out.answer_status.as_deref(), status, "support {support:?}");
        assert_eq!(out.memories.is_empty(), status == Some("abstain"));
        let meta = reply.meta.unwrap_or_default();
        assert_eq!(meta.warnings.iter().any(|w| w == "answer_unchecked"), status.is_none());
        let seen = meta.degraded;
        assert_eq!(seen.iter().any(|d| d == "verifier_unavailable"), degraded, "{seen:?}");
    }
}
