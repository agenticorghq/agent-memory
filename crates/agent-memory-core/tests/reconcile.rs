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
    CuratorAction, EmbedError, ExistingMemoryView, MemoryCurator, SeqIds, Verifier, VerifierScores, VirtualClock,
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
    fn verify(&self, pairs: &[(&str, &str)]) -> std::result::Result<Vec<VerifierScores>, EmbedError> {
        Ok(pairs
            .iter()
            .map(|(a, b)| {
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
