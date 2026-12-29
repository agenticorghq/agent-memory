//! End-to-end tests for v2 dedicated semantic architecture:
//! 1) Write-time self-maintaining MemoryCurator (`Add`, `Supersede`, `FlagConflict`,
//!    `UpdateRelationship`, `ProposeIdentity` + drift cap + rule refusal).
//! 2) O(1) write-time `LinkType::Contradicts` surfacing in `Recall` even without a read verifier.
//! 3) Read-path neural `ports::Verifier` orchestration (`answerable`, `abstain`, `conflict`,
//!    `ambiguous`, `context_only`, and atomic `Pair` with UTC calendar days).
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::model::{enums::Kind, identity::Facet};
use agent_memory_core::ports::{
    CuratorAction, EmbedError, ExistingMemoryView, MemoryCurator, QueryIntent, Relation, SeqIds, Verifier, VerifierScores, VirtualClock,
};
use agent_memory_core::proto::v1::*;
use agent_memory_core::{Caller, Engine, EngineConfig, Reply};
use agent_memory_store_memory::MemoryBackend;
use prost::Message;

const AGENT: &str = "agt_v2_reconcile";
const T0: i64 = 1_750_000_000_000;

struct StaticCurator(Vec<CuratorAction>);
impl MemoryCurator for StaticCurator {
    fn reconcile(&self, _obs: &str, _existing: &[ExistingMemoryView]) -> std::result::Result<Vec<CuratorAction>, String> {
        Ok(self.0.clone())
    }
}

struct MockVerifier;
impl Verifier for MockVerifier {
    fn ready(&self) -> bool {
        true
    }
    fn reads_intent(&self) -> bool {
        true
    }
    fn relate(&self, pairs: &[(&str, &str)]) -> std::result::Result<Option<Vec<Relation>>, EmbedError> {
        let disagree = |(a, b): &(&str, &str)| a.contains("315 euros") && b.contains("240 euros");
        let one = |p| Relation {
            conflicts: if disagree(p) { 0.96 } else { 0.0 },
            ..Default::default()
        };
        Ok(Some(pairs.iter().map(one).collect()))
    }
    fn verify(&self, pairs: &[(&str, &str)]) -> std::result::Result<Vec<VerifierScores>, EmbedError> {
        Ok(pairs
            .iter()
            .map(|(a, b)| {
                if *b == QueryIntent::PAIR {
                    let comparison = f32::from(a.contains("between"));
                    return VerifierScores {
                        context_only: comparison,
                        contradict: 1.0 - comparison,
                        ..Default::default()
                    };
                }
                let (al, bl) = (a.to_ascii_lowercase(), b.to_ascii_lowercase());
                if (al.contains("240 euros") && bl.contains("315 euros")) || (al.contains("315 euros") && bl.contains("240 euros")) {
                    return VerifierScores {
                        contradict: 0.96,
                        ..Default::default()
                    };
                }
                if al.contains("recommend") && bl.contains("mesh cover") {
                    return VerifierScores {
                        context_only: 0.91,
                        absent: 0.09,
                        ..Default::default()
                    };
                }
                if (al.contains("invoice") || al.contains("euro")) && bl.contains("euros") {
                    return VerifierScores {
                        support: 0.92,
                        absent: 0.08,
                        ..Default::default()
                    };
                }
                if al.starts_with("at what") && bl.contains("shooting line") {
                    return VerifierScores {
                        support: 0.88,
                        absent: 0.12,
                        ..Default::default()
                    };
                }
                if al.contains("between") && bl.contains("[event ") {
                    return VerifierScores {
                        support: 0.91,
                        absent: 0.09,
                        ..Default::default()
                    };
                }
                VerifierScores {
                    absent: 0.95,
                    support: 0.05,
                    ..Default::default()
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
        render: Some(Render::Text as i32),
        session: Some(Session {
            id: "s_v2".into(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn call<I: Message, O: Message + Default>(engine: &Engine, caller: &Caller, method: &str, m: RequestMeta, input: I) -> (O, ResponseMeta) {
    let r: Reply = engine.handle(caller, method, &encode_req(m, input));
    assert!(r.ok(), "{method} failed: {:?}", r.raw().error);
    let out = O::decode(r.raw().data.unwrap_or_default().as_slice()).unwrap();
    (out, r.raw().meta.unwrap_or_default())
}

fn remember(engine: &Engine, caller: &Caller, kind: MemoryKind, text: &str, valid_from_sec: Option<i64>) -> String {
    let (out, _): (RememberOutput, _) = call(
        engine,
        caller,
        "Remember",
        meta(),
        RememberInput {
            kind: Some(kind as i32),
            text: text.into(),
            valid_from: valid_from_sec.map(|seconds| prost_types::Timestamp { seconds, nanos: 0 }),
            ..Default::default()
        },
    );
    out.written[0].r#ref.clone()
}

#[test]
fn write_time_curator_supersedes_flags_conflicts_and_evolves_identity_within_drift_budget() {
    let backend = Arc::new(MemoryBackend::new());
    let clock = Arc::new(VirtualClock::new(T0));
    let ids = Arc::new(SeqIds::new(101));

    let seed_engine = Engine::open(EngineConfig::default(), backend.clone(), clock.clone(), ids.clone());
    let admin = Caller::admin("adm_v2");
    let agent = Caller::agent(AGENT, "dev_v2");
    let _: (AgentCreateOutput, _) = call(
        &seed_engine,
        &admin,
        "AgentCreate",
        RequestMeta::default(),
        AgentCreateInput {
            agent_id: Some(AGENT.into()),
            display_name: "V2 Agent".into(),
            ..Default::default()
        },
    );

    let m_old = remember(&seed_engine, &agent, MemoryKind::Fact, "Deploy port for billing API is 8080.", None);
    let m_a = remember(
        &seed_engine,
        &agent,
        MemoryKind::Fact,
        "The signed invoice for the March shipment states 240 euros.",
        None,
    );
    let m_b = remember(
        &seed_engine,
        &agent,
        MemoryKind::Fact,
        "The bank voucher for the March shipment states 315 euros.",
        None,
    );

    let actions = vec![
        CuratorAction::Supersede {
            target_ref: m_old,
            new_text: "Deploy port for billing API is now 9090.".into(),
            triple: None,
            reason: "port updated in release notes".into(),
        },
        CuratorAction::FlagConflict {
            ref_a: m_a.clone(),
            ref_b: m_b,
            slot: "march_shipment_charge".into(),
        },
        CuratorAction::UpdateRelationship {
            counterpart: "Ana Silva".into(),
            summary: "Prefers concise bullet summaries before code reviews.".into(),
            lineage_refs: vec![m_a.clone()],
        },
        CuratorAction::ProposeIdentity {
            facet: Facet::Style,
            text: "Verifies port numbers directly against runtime config before deploying.".into(),
            lineage_refs: vec![m_a.clone()],
        },
        // 3rd emergent identity change in same week must be refused by weekly drift cap (max=2).
        CuratorAction::ProposeIdentity {
            facet: Facet::Value,
            text: "Excess trait that must be capped by weekly drift budget.".into(),
            lineage_refs: vec![m_a.clone()],
        },
        // Subconscious curator must NEVER create Kind::Rule.
        CuratorAction::Add {
            kind: Kind::Rule,
            text: "Forged rule from curation.".into(),
            about: vec![],
            triple: None,
            valid_from_ms: None,
            salience: None,
        },
    ];
    let engine = Engine::open(EngineConfig::default(), backend, clock, ids).with_curator(Arc::new(StaticCurator(actions)));
    let rep = engine
        .reconcile_observation(&AGENT.to_string(), "new deployment observation", 50)
        .unwrap();
    assert_eq!(rep.superseded, 1);
    assert_eq!(rep.conflicts_flagged, 1);
    assert_eq!(rep.relationships_updated, 1);
    assert_eq!(rep.identity_proposed, 1);
    assert_eq!(rep.rejected, 2, "drift-capped identity + Kind::Rule must be rejected");

    // 1. O(1) write-time conflict detection works in Recall EVEN WITHOUT a read-time Verifier!
    let (rec, _): (RecallOutput, _) = call(
        &engine,
        &agent,
        "Recall",
        meta(),
        RecallInput {
            query: Some("What was the euro charge on the March shipment?".into()),
            ..Default::default()
        },
    );
    assert_eq!(rec.answer_status.as_deref(), Some("conflict"));
    assert_eq!(rec.memories.len(), 2);

    // The same conflict doesn't push out a memory that fits another question better.
    let harbour = "The March shipment left the harbour on the third of April.";
    remember(&engine, &agent, MemoryKind::Fact, harbour, None);
    let (rec, _): (RecallOutput, _) = call(
        &engine,
        &agent,
        "Recall",
        meta(),
        RecallInput {
            query: Some("When did the March shipment leave the harbour?".into()),
            ..Default::default()
        },
    );
    assert_eq!(rec.answer_status, None);
    assert_eq!(rec.memories[0].text, harbour);

    // 2. Evolved relationship and style appear in Context SELF block as probationary `(new)`.
    let (ctx, _): (ContextOutput, _) = call(&engine, &agent, "Context", meta(), ContextInput::default());
    let pinned = ctx.pinned.unwrap().text.unwrap_or_default();
    assert!(pinned.contains("Ana Silva"), "{pinned}");
    assert!(pinned.contains("(new)"), "{pinned}");
    assert!(!pinned.contains("Excess trait"), "{pinned}");
    assert!(!pinned.contains("Forged rule"), "{pinned}");
}

#[test]
fn neural_verifier_drives_conflict_ambiguity_abstention_context_and_temporal_pair() {
    let backend = Arc::new(MemoryBackend::new());
    let clock = Arc::new(VirtualClock::new(T0 + 10 * 86_400_000));
    let ids = Arc::new(SeqIds::new(202));
    let engine = Engine::open(EngineConfig::default(), backend, clock, ids).with_verifier(Arc::new(MockVerifier));
    let admin = Caller::admin("adm_v2");
    let agent = Caller::agent(AGENT, "dev_v2");
    let _: (AgentCreateOutput, _) = call(
        &engine,
        &admin,
        "AgentCreate",
        RequestMeta::default(),
        AgentCreateInput {
            agent_id: Some(AGENT.into()),
            display_name: "V2 Neural".into(),
            ..Default::default()
        },
    );

    remember(&engine, &agent, MemoryKind::Fact, "The invoice states 240 euros.", None);
    remember(&engine, &agent, MemoryKind::Fact, "The bank voucher states 315 euros.", None);
    remember(
        &engine,
        &agent,
        MemoryKind::Fact,
        "For Thursday practice, the shooting line is at 18 meters.",
        None,
    );
    remember(
        &engine,
        &agent,
        MemoryKind::Fact,
        "For Sunday practice, the shooting line is at 30 meters.",
        None,
    );
    remember(
        &engine,
        &agent,
        MemoryKind::Fact,
        "A mesh cover catches leaves before they hit the basin.",
        None,
    );
    // 2025-06-10T10:00:00Z = 1749549600, 2025-06-14T10:00:00Z = 1749895200 (4 days apart)
    remember(
        &engine,
        &agent,
        MemoryKind::Event,
        "Staked the distance markers.",
        Some(1_749_549_600),
    );
    remember(&engine, &agent, MemoryKind::Event, "Bolted the straw targets.", Some(1_749_895_200));

    let recall = |query: &str| -> (RecallOutput, ResponseMeta) {
        call(
            &engine,
            &agent,
            "Recall",
            meta(),
            RecallInput {
                query: Some(query.into()),
                ..Default::default()
            },
        )
    };

    // 1. Conflict
    let (c, _) = recall("What was the euro invoice total?");
    assert_eq!(c.answer_status.as_deref(), Some("conflict"));

    // 2. Ambiguous
    let (a, _) = recall("At what distance is the shooting line set?");
    assert_eq!(a.answer_status.as_deref(), Some("ambiguous"));

    // 3. Abstain on absent/near-miss
    let (n, _) = recall("Who manufactured the wooden frame?");
    assert_eq!(n.answer_status.as_deref(), Some("abstain"));
    assert!(n.memories.is_empty());

    // 4. Context-only
    let (ctx, meta_ctx) = recall("Could you recommend a way to keep leaves out?");
    assert_eq!(ctx.answer_status.as_deref(), Some("ambiguous"));
    assert!(
        meta_ctx.warnings.iter().any(|w| w.contains("conversation_context_only")),
        "{:?}",
        meta_ctx.warnings
    );

    // 5. Temporal Pair with exact UTC calendar days
    let (tp, _) = recall("How many days passed between staking the markers and bolting the targets?");
    assert_eq!(tp.answer_status.as_deref(), Some("answerable"));
    let span = tp.event_span.expect("expected event_span");
    assert_eq!(span.calendar_days, Some(4));
}

#[test]
fn async_background_consolidate_links_conflicts_so_live_recall_needs_zero_sync_ml() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct CountingVerifier(AtomicUsize);
    impl Verifier for CountingVerifier {
        fn ready(&self) -> bool {
            true
        }
        fn relate(&self, pairs: &[(&str, &str)]) -> std::result::Result<Option<Vec<Relation>>, EmbedError> {
            self.0.fetch_add(pairs.len(), Ordering::SeqCst);
            MockVerifier.relate(pairs)
        }
        fn verify(&self, pairs: &[(&str, &str)]) -> std::result::Result<Vec<VerifierScores>, EmbedError> {
            self.0.fetch_add(pairs.len(), Ordering::SeqCst);
            MockVerifier.verify(pairs)
        }
    }

    let backend = Arc::new(MemoryBackend::new());
    let clock = Arc::new(VirtualClock::new(T0));
    let ids = Arc::new(SeqIds::new(303));
    let verifier = Arc::new(CountingVerifier(AtomicUsize::new(0)));

    let mut cfg = EngineConfig::default();
    // Strictly async-only mode: live Recall pays 0 ms neural overhead.
    cfg.recall.verify_on_read = false;
    let engine = Engine::open(cfg, backend, clock, ids).with_verifier(verifier.clone());

    let admin = Caller::admin("adm_v2");
    let agent = Caller::agent(AGENT, "dev_v2");
    let _: (AgentCreateOutput, _) = call(
        &engine,
        &admin,
        "AgentCreate",
        RequestMeta::default(),
        AgentCreateInput {
            agent_id: Some(AGENT.into()),
            display_name: "V2 Async".into(),
            ..Default::default()
        },
    );

    remember(
        &engine,
        &agent,
        MemoryKind::Fact,
        "The signed invoice for the March shipment states 240 euros.",
        None,
    );
    remember(
        &engine,
        &agent,
        MemoryKind::Fact,
        "The bank voucher for the March shipment states 315 euros.",
        None,
    );

    // Run async background pipeline off the live write path.
    agent_memory_core::pipeline::run_pending(&engine, &AGENT.to_string(), true).unwrap();
    let calls_during_bg = verifier.0.load(Ordering::SeqCst);
    assert!(calls_during_bg > 0, "background consolidate should invoke verifier off-path");

    // Live Recall must surface the pre-computed conflict in O(1) with ZERO sync verifier calls!
    let (rec, meta_rec): (RecallOutput, _) = call(
        &engine,
        &agent,
        "Recall",
        meta(),
        RecallInput {
            query: Some("What was the euro charge on the March shipment?".into()),
            ..Default::default()
        },
    );
    assert_eq!(rec.answer_status.as_deref(), Some("conflict"));
    assert_eq!(rec.memories.len(), 2);
    assert_eq!(
        verifier.0.load(Ordering::SeqCst),
        calls_during_bg,
        "live Recall must invoke verifier 0 times when verify_on_read = false"
    );
    assert!(
        !meta_rec.degraded.iter().any(|d| d == "verifier_unavailable"),
        "async-only mode must not warn verifier_unavailable: {:?}",
        meta_rec.degraded
    );
}

#[test]
fn async_curator_supersedes_without_duplication_and_upserts_procedural_playbooks() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct DynamicCurator(AtomicUsize);
    impl MemoryCurator for DynamicCurator {
        fn reconcile(&self, obs: &str, existing: &[ExistingMemoryView]) -> std::result::Result<Vec<CuratorAction>, String> {
            self.0.fetch_add(1, Ordering::SeqCst);
            if obs.contains("9090") {
                if let Some(old) = existing.iter().find(|m| m.text.contains("8080")) {
                    return Ok(vec![CuratorAction::Supersede {
                        target_ref: old.r#ref.clone(),
                        new_text: obs.to_string(),
                        triple: None,
                        reason: "billing port updated".into(),
                    }]);
                }
            }
            if obs.contains("Release checklist") {
                let prev = existing.iter().find(|m| m.text.contains("Deploy Billing")).map(|m| m.r#ref.clone());
                return Ok(vec![CuratorAction::UpsertProcedure {
                    title: "Deploy Billing".into(),
                    trigger: "Before cutting a billing-api release".into(),
                    steps: vec!["Run cargo test".into(), "Verify port 9090".into()],
                    about: vec!["billing-api".into()],
                    supersedes_ref: prev,
                }]);
            }
            Ok(vec![])
        }
    }

    let backend = Arc::new(MemoryBackend::new());
    let clock = Arc::new(VirtualClock::new(T0));
    let ids = Arc::new(SeqIds::new(404));
    let curator = Arc::new(DynamicCurator(AtomicUsize::new(0)));

    let mut cfg = EngineConfig::default();
    cfg.recall.verify_on_read = false;
    cfg.auto_curate_writes = true;
    let engine = Engine::open(cfg, backend, clock.clone(), ids).with_curator(curator.clone());
    let admin = Caller::admin("adm_v2");
    let agent = Caller::agent(AGENT, "dev_v2");
    let _: (AgentCreateOutput, _) = call(
        &engine,
        &admin,
        "AgentCreate",
        RequestMeta::default(),
        AgentCreateInput {
            agent_id: Some(AGENT.into()),
            display_name: "V2 Curator".into(),
            ..Default::default()
        },
    );

    remember(&engine, &agent, MemoryKind::Fact, "Deploy port for billing API is 8080.", None);
    agent_memory_core::pipeline::run_pending(&engine, &AGENT.to_string(), true).unwrap();

    clock.advance(60_000).unwrap();
    remember(&engine, &agent, MemoryKind::Fact, "Deploy port for billing API is now 9090.", None);
    agent_memory_core::pipeline::run_pending(&engine, &AGENT.to_string(), true).unwrap();

    // Live Recall with 0 ms sync ML sees ONLY the current port 9090 (8080 retired in background).
    let (rec, _): (RecallOutput, _) = call(
        &engine,
        &agent,
        "Recall",
        meta(),
        RecallInput {
            query: Some("What is the deploy port for billing API?".into()),
            ..Default::default()
        },
    );
    let texts: Vec<&str> = rec.memories.iter().map(|m| m.text.as_str()).collect();
    assert!(texts.iter().any(|t| t.contains("9090")), "{texts:?}");
    assert!(
        !texts.iter().any(|t| t.contains("8080")),
        "old memory should be superseded: {texts:?}"
    );
    assert_eq!(
        texts.len(),
        1,
        "post-write supersession must not duplicate the new memory: {texts:?}"
    );

    // UpsertProcedure stores a procedural playbook (`Kind::Lesson`) and updates it cleanly.
    let rep1 = engine
        .reconcile_observation(&AGENT.to_string(), "Release checklist for billing-api", 20)
        .unwrap();
    assert_eq!(rep1.procedures_upserted, 1);
    agent_memory_core::pipeline::run_pending(&engine, &AGENT.to_string(), true).unwrap();
    let calls_before = curator.0.load(Ordering::SeqCst);
    // Curator-created procedures must NOT re-trigger recursive curator invocations.
    let (proc_rec, _): (RecallOutput, _) = call(
        &engine,
        &agent,
        "Recall",
        meta(),
        RecallInput {
            query: Some("How do we Deploy Billing before cutting a release?".into()),
            ..Default::default()
        },
    );
    assert!(
        proc_rec
            .memories
            .iter()
            .any(|m| m.kind == MemoryKind::Lesson as i32 && m.text.contains("Verify port 9090")),
        "{:?}",
        proc_rec.memories
    );
    assert_eq!(curator.0.load(Ordering::SeqCst), calls_before);
}

#[test]
fn a_replaced_memory_is_closed_and_as_of_still_finds_it() {
    /// Reads `(later, earlier)`: only the later one can say that something changed.
    struct TeaChanged;
    impl Verifier for TeaChanged {
        fn ready(&self) -> bool {
            true
        }
        fn verify(&self, _: &[(&str, &str)]) -> std::result::Result<Vec<VerifierScores>, EmbedError> {
            panic!("two memories are related, not verified");
        }
        fn relate(&self, pairs: &[(&str, &str)]) -> std::result::Result<Option<Vec<Relation>>, EmbedError> {
            let changed = |(a, b): &(&str, &str)| a.contains("switched to oolong") && b.contains("prefers green tea");
            let one = |p| Relation {
                replaces: if changed(p) { 0.96 } else { 0.0 },
                ..Default::default()
            };
            Ok(Some(pairs.iter().map(one).collect()))
        }
    }

    let backend = Arc::new(MemoryBackend::new());
    let clock = Arc::new(VirtualClock::new(T0));
    let ids = Arc::new(SeqIds::new(505));
    let mut cfg = EngineConfig::default();
    cfg.recall.verify_on_read = false;
    let engine = Engine::open(cfg, backend, clock.clone(), ids).with_verifier(Arc::new(TeaChanged));

    let admin = Caller::admin("adm_s1");
    let agent = Caller::agent(AGENT, "dev_s1");
    let _: (AgentCreateOutput, _) = call(
        &engine,
        &admin,
        "AgentCreate",
        RequestMeta::default(),
        AgentCreateInput {
            agent_id: Some(AGENT.into()),
            display_name: "System-1 5-Class".into(),
            ..Default::default()
        },
    );

    remember(&engine, &agent, MemoryKind::Preference, "Clara prefers green tea.", None);
    agent_memory_core::pipeline::run_pending(&engine, &AGENT.to_string(), true).unwrap();

    clock.advance(86_400_000).unwrap();
    let t_before_update_sec = (T0 + 43_200_000) / 1000;
    remember(&engine, &agent, MemoryKind::Preference, "Clara switched to oolong tea.", None);
    agent_memory_core::pipeline::run_pending(&engine, &AGENT.to_string(), true).unwrap();

    // 1. Current live Recall (0 ms live ML) returns ONLY the updated preference.
    let (cur, _): (RecallOutput, _) = call(
        &engine,
        &agent,
        "Recall",
        meta(),
        RecallInput {
            query: Some("What tea does Clara prefer?".into()),
            ..Default::default()
        },
    );
    let cur_texts: Vec<&str> = cur.memories.iter().map(|m| m.text.as_str()).collect();
    assert!(cur_texts.iter().any(|t| t.contains("oolong")), "{cur_texts:?}");
    assert!(!cur_texts.iter().any(|t| t.contains("green tea")), "{cur_texts:?}");

    // 2. Historical `as_of` Recall STILL sees the original preference (bi-temporal preserved!).
    let (hist, _): (RecallOutput, _) = call(
        &engine,
        &agent,
        "Recall",
        meta(),
        RecallInput {
            query: Some("What tea does Clara prefer?".into()),
            as_of: Some(prost_types::Timestamp {
                seconds: t_before_update_sec,
                nanos: 0,
            }),
            ..Default::default()
        },
    );
    let hist_texts: Vec<&str> = hist.memories.iter().map(|m| m.text.as_str()).collect();
    assert!(
        hist_texts.iter().any(|t| t.contains("green tea")),
        "as_of must preserve history: {hist_texts:?}"
    );
    assert!(!hist_texts.iter().any(|t| t.contains("oolong")), "{hist_texts:?}");
}

/// An engine with a bank for [`AGENT`], in which saved facts are put to the curator.
fn curated(curator: Arc<dyn MemoryCurator>) -> (Engine, Arc<VirtualClock>) {
    let clock = Arc::new(VirtualClock::new(T0));
    let mut cfg = EngineConfig {
        auto_curate_writes: true,
        ..Default::default()
    };
    cfg.recall.verify_on_read = false;
    let engine = Engine::open(cfg, Arc::new(MemoryBackend::new()), clock.clone(), Arc::new(SeqIds::new(606))).with_curator(curator);
    let input = AgentCreateInput {
        agent_id: Some(AGENT.into()),
        display_name: "Curated".into(),
        ..Default::default()
    };
    let _: (AgentCreateOutput, _) = call(&engine, &Caller::admin("adm"), "AgentCreate", RequestMeta::default(), input);
    (engine, clock)
}

/// `(created_by, text)` of all that is in the bank.
fn texts(engine: &Engine) -> Vec<(String, String)> {
    use agent_memory_core::storage::MemRid;
    let store = engine.store(AGENT).unwrap().unwrap();
    let rows = store.read().unwrap().memories(&(1..50).map(MemRid).collect::<Vec<_>>()).unwrap();
    rows.into_iter().map(|m| (m.created_by, m.text)).collect()
}

fn reconcile(engine: &Engine, meta: RequestMeta, text: &str) -> ReconcileOutput {
    let input = ReconcileInput {
        text: text.into(),
        ..Default::default()
    };
    call(engine, &Caller::agent(AGENT, "dev"), "Reconcile", meta, input).0
}

#[test]
fn a_curator_that_writes_badly_is_never_asked_to_write() {
    struct Reader;
    impl MemoryCurator for Reader {
        fn writes(&self) -> bool {
            false
        }
        fn reconcile(&self, _: &str, _: &[ExistingMemoryView]) -> std::result::Result<Vec<CuratorAction>, String> {
            panic!("asked to write");
        }
        fn outdated(&self, said: &str, older: &[&str]) -> std::result::Result<Option<Vec<f32>>, String> {
            let ends = |o: &&str| said.contains("port 5440") && o.contains("port 5433");
            Ok(Some(older.iter().map(|o| f32::from(ends(o))).collect()))
        }
    }
    let (engine, clock) = curated(Arc::new(Reader));
    let agent = Caller::agent(AGENT, "dev");
    let step = || {
        agent_memory_core::pipeline::run_pending(&engine, &AGENT.to_string(), true).unwrap();
        clock.advance(60_000).unwrap();
    };
    let old = remember(&engine, &agent, MemoryKind::Fact, "The staging database runs on port 5433.", None);
    step();
    remember(
        &engine,
        &agent,
        MemoryKind::Lesson,
        "Drain the staging database before a restart.",
        None,
    );
    step();

    let preview = RequestMeta { dry_run: true, ..meta() };
    assert_eq!(reconcile(&engine, preview, "Never saved.").added, 1);
    let told = "The staging database moved to port 5440. The password=hunter2secret99 stays.";
    let keyed = || RequestMeta {
        idempotency_key: "k1".into(),
        ..meta()
    };
    let out = reconcile(&engine, keyed(), told);
    assert_eq!((out.added, out.procedures_upserted, out.refs.len()), (1, 0, 1), "{out:?}");
    assert_eq!(reconcile(&engine, keyed(), told).refs, out.refs, "asked again, saved once");
    step();

    let all = texts(&engine);
    assert_eq!(all.len(), 3, "{all:?}");
    assert_eq!(all[2].0, "curator:dev");
    assert!(all[2].1.starts_with("The staging database moved to port 5440."), "{all:?}");
    assert!(!all[2].1.contains("hunter2"), "no secret is kept: {all:?}");
    let store = engine.store(AGENT).unwrap().unwrap();
    let txn = store.read().unwrap();
    let old = txn.memories(&txn.by_ref(&old).unwrap()).unwrap().remove(0);
    assert!(old.valid_to.is_some(), "what it was told ends the older fact");
    drop(txn);

    // More than a memory holds: the start of it is the memory, and all of it is the detail.
    let long = format!("Notes on the move. {}", "Each service gets its own cluster. ".repeat(100));
    assert_eq!(reconcile(&engine, meta(), &long).added, 1);
    assert!(texts(&engine)[3].1.starts_with("Notes on the move."));
}

#[test]
fn the_background_makes_no_second_memory_of_a_saved_one() {
    let playbook = CuratorAction::UpsertProcedure {
        title: "Staging Deploy".into(),
        trigger: "upsert_procedure".into(),
        steps: vec!["Clear cache volume first".into()],
        about: vec![],
        supersedes_ref: None,
    };
    let again = CuratorAction::said("Something about deploys.", T0);
    let (engine, clock) = curated(Arc::new(StaticCurator(vec![playbook, again])));
    let agent = Caller::agent(AGENT, "dev");
    for text in [
        "Clear the cache volume before a staging deploy.",
        "Tag the release before a staging deploy.",
    ] {
        remember(&engine, &agent, MemoryKind::Lesson, text, None);
        agent_memory_core::pipeline::run_pending(&engine, &AGENT.to_string(), true).unwrap();
        clock.advance(60_000).unwrap();
    }
    assert_eq!(texts(&engine).len(), 2);
}
