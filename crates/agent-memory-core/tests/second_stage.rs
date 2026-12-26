//! End-to-end tests for the opt-in second-stage answerability checker (T-A678) in `Recall`.
#![forbid(unsafe_code)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use agent_memory_core::ports::{EmbedError, QueryIntent, SecondStageChecker, SeqIds, Verifier, VerifierScores, VirtualClock};
use agent_memory_core::proto::v1::*;
use agent_memory_core::{Caller, Engine, EngineConfig, Reply};
use agent_memory_store_memory::MemoryBackend;
use prost::Message;

const AGENT: &str = "agt_s2_test";

struct AlwaysSupportVerifier;

impl Verifier for AlwaysSupportVerifier {
    fn ready(&self) -> bool {
        true
    }
    fn verify(&self, pairs: &[(&str, &str)]) -> std::result::Result<Vec<VerifierScores>, EmbedError> {
        Ok(pairs
            .iter()
            .map(|_| VerifierScores {
                support: 0.85,
                absent: 0.15,
                ..Default::default()
            })
            .collect())
    }
}

/// Supports `(query, memory)` pairs strongly, but returns low mutual entailment on `(memory, memory)`
/// pairwise checks so Stage 1 emits `Decision::Alternatives` when two facts both pass Stage 1.
struct AlternativesTriggerVerifier;

impl Verifier for AlternativesTriggerVerifier {
    fn ready(&self) -> bool {
        true
    }
    fn verify(&self, pairs: &[(&str, &str)]) -> std::result::Result<Vec<VerifierScores>, EmbedError> {
        Ok(pairs
            .iter()
            .map(|(a, _)| {
                if a.ends_with('?') {
                    VerifierScores {
                        support: 0.85,
                        absent: 0.15,
                        ..Default::default()
                    }
                } else {
                    VerifierScores {
                        support: 0.20,
                        contradict: 0.10,
                        absent: 0.70,
                        ..Default::default()
                    }
                }
            })
            .collect())
    }
}

struct ComparisonIntentVerifier;

impl Verifier for ComparisonIntentVerifier {
    fn ready(&self) -> bool {
        true
    }
    fn reads_intent(&self) -> bool {
        true
    }
    fn verify(&self, pairs: &[(&str, &str)]) -> std::result::Result<Vec<VerifierScores>, EmbedError> {
        Ok(pairs
            .iter()
            .map(|(_, b)| {
                if *b == QueryIntent::PAIR {
                    VerifierScores {
                        context_only: 0.95,
                        ..Default::default()
                    }
                } else {
                    VerifierScores {
                        support: 0.85,
                        absent: 0.15,
                        ..Default::default()
                    }
                }
            })
            .collect())
    }
}

struct FixedScoresVerifier(VerifierScores);

impl Verifier for FixedScoresVerifier {
    fn ready(&self) -> bool {
        true
    }
    fn verify(&self, pairs: &[(&str, &str)]) -> std::result::Result<Vec<VerifierScores>, EmbedError> {
        Ok(vec![self.0; pairs.len()])
    }
}

struct FixedSupportVerifier(f32);

impl Verifier for FixedSupportVerifier {
    fn ready(&self) -> bool {
        true
    }
    fn verify(&self, pairs: &[(&str, &str)]) -> std::result::Result<Vec<VerifierScores>, EmbedError> {
        Ok(pairs
            .iter()
            .map(|_| VerifierScores {
                support: self.0,
                absent: 1.0 - self.0,
                ..Default::default()
            })
            .collect())
    }
}

enum Stage2Behavior {
    ConfirmSubstring(&'static str),
    Fixed(f32),
    RejectAll,
    Saturated,
    NonFinite,
}

struct MockSecondStage {
    behavior: Stage2Behavior,
    calls: AtomicUsize,
    total_pairs: AtomicUsize,
}

impl MockSecondStage {
    fn new(behavior: Stage2Behavior) -> Arc<Self> {
        Arc::new(Self {
            behavior,
            calls: AtomicUsize::new(0),
            total_pairs: AtomicUsize::new(0),
        })
    }
}

impl SecondStageChecker for MockSecondStage {
    fn ready(&self) -> bool {
        true
    }
    fn check(&self, pairs: &[(&str, &str)]) -> std::result::Result<Vec<f32>, EmbedError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.total_pairs.fetch_add(pairs.len(), Ordering::SeqCst);
        Ok(pairs
            .iter()
            .map(|(_, text)| match self.behavior {
                Stage2Behavior::ConfirmSubstring(needle) => {
                    if text.contains(needle) {
                        0.92
                    } else {
                        0.12
                    }
                }
                Stage2Behavior::Fixed(p) => p,
                Stage2Behavior::RejectAll => 0.08,
                Stage2Behavior::Saturated => 0.90,
                Stage2Behavior::NonFinite => f32::NAN,
            })
            .collect())
    }
    fn check_within(&self, pairs: &[(&str, &str)], _max_wait: Duration) -> std::result::Result<Option<Vec<f32>>, EmbedError> {
        if matches!(self.behavior, Stage2Behavior::Saturated) {
            self.calls.fetch_add(1, Ordering::SeqCst);
            return Ok(None);
        }
        self.check(pairs).map(Some)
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
            id: "sess-1".into(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn call<I: Message, O: Message + Default>(engine: &Engine, method: &str, input: I) -> (O, ResponseMeta) {
    let caller = Caller::agent(AGENT, "s2-test");
    let r: Reply = engine.handle(&caller, method, &encode_req(meta(), input));
    assert!(r.ok(), "{method} failed: {:?}", r.raw().error);
    let out = O::decode(r.raw().data.unwrap_or_default().as_slice()).unwrap();
    (out, r.raw().meta.unwrap_or_default())
}

fn setup_engine_with_verifier(second_stage_check: bool, verifier: Arc<dyn Verifier>, s2: Arc<MockSecondStage>) -> Engine {
    let mut cfg = EngineConfig::default();
    cfg.recall.verify_on_read = true;
    cfg.recall.second_stage_check = second_stage_check;
    let engine = Engine::open(
        cfg,
        Arc::new(MemoryBackend::new()),
        Arc::new(VirtualClock::new(1_735_689_600_000)),
        Arc::new(SeqIds::new(42)),
    )
    .with_verifier(verifier)
    .with_second_stage(s2);

    let admin = Caller::admin("admin");
    let created = engine.handle(
        &admin,
        "AgentCreate",
        &encode_req(
            RequestMeta::default(),
            AgentCreateInput {
                agent_id: Some(AGENT.into()),
                display_name: "S2 Agent".into(),
                ..Default::default()
            },
        ),
    );
    assert!(created.ok(), "AgentCreate failed: {:?}", created.raw().error);

    for text in [
        "Elena promised Halvorsen a discount without asking.",
        "Elena promised Halvorsen a discount of five percent.",
    ] {
        let _: (RememberOutput, _) = call(
            &engine,
            "Remember",
            RememberInput {
                text: text.into(),
                kind: Some(MemoryKind::Fact as i32),
                about: vec!["Elena".into()],
                ..Default::default()
            },
        );
    }
    engine
}

fn setup_engine(second_stage_check: bool, s2: Arc<MockSecondStage>) -> Engine {
    setup_engine_with_verifier(second_stage_check, Arc::new(AlwaysSupportVerifier), s2)
}

fn recall(engine: &Engine, query: &str) -> (RecallOutput, Vec<String>) {
    let (out, rmeta): (RecallOutput, ResponseMeta) = call(
        engine,
        "Recall",
        RecallInput {
            query: Some(query.into()),
            about: vec!["Elena".into()],
            ..Default::default()
        },
    );
    (out, rmeta.degraded)
}

#[test]
fn second_stage_off_never_invokes_checker() {
    let s2 = MockSecondStage::new(Stage2Behavior::RejectAll);
    let engine = setup_engine(false, s2.clone());
    let (out, degraded) = recall(&engine, "How big is Elena's discount?");
    assert_eq!(s2.calls.load(Ordering::SeqCst), 0);
    assert_eq!(out.answer_status.as_deref(), Some("answerable"));
    assert_eq!(out.memories.len(), 2);
    assert!(!degraded.iter().any(|d| d.starts_with("second_stage")));
}

#[test]
fn second_stage_filters_false_positive_and_keeps_confirmed_memory_first() {
    let s2 = MockSecondStage::new(Stage2Behavior::ConfirmSubstring("five percent"));
    let engine = setup_engine(true, s2.clone());
    let (out, degraded) = recall(&engine, "How big is Elena's discount?");
    assert_eq!(s2.calls.load(Ordering::SeqCst), 1);
    assert_eq!(out.answer_status.as_deref(), Some("answerable"));
    assert!(!out.memories.is_empty());
    // Confirmed answering memory is placed first (related memories may follow per default recall).
    assert!(out.memories[0].text.contains("five percent"));
    assert!(!degraded.iter().any(|d| d.starts_with("second_stage")));
}

#[test]
fn second_stage_rejecting_all_candidates_abstains_cleanly() {
    let s2 = MockSecondStage::new(Stage2Behavior::RejectAll);
    let engine = setup_engine(true, s2.clone());
    let (out, _degraded) = recall(&engine, "How big is Elena's discount?");
    assert_eq!(s2.calls.load(Ordering::SeqCst), 1);
    assert_eq!(out.answer_status.as_deref(), Some("abstain"));
    assert!(out.memories.is_empty());
}

#[test]
fn second_stage_saturation_degrades_gracefully_to_stage1() {
    let s2 = MockSecondStage::new(Stage2Behavior::Saturated);
    let engine = setup_engine(true, s2.clone());
    let (out, degraded) = recall(&engine, "How big is Elena's discount?");
    assert_eq!(s2.calls.load(Ordering::SeqCst), 1);
    assert_eq!(out.answer_status.as_deref(), Some("answerable"));
    assert_eq!(out.memories.len(), 2);
    assert!(degraded.contains(&"second_stage_late".to_string()));
}

#[test]
fn second_stage_non_finite_scores_degrade_gracefully_to_stage1() {
    let s2 = MockSecondStage::new(Stage2Behavior::NonFinite);
    let engine = setup_engine(true, s2.clone());
    let (out, degraded) = recall(&engine, "How big is Elena's discount?");
    assert_eq!(s2.calls.load(Ordering::SeqCst), 1);
    assert_eq!(out.answer_status.as_deref(), Some("answerable"));
    assert_eq!(out.memories.len(), 2);
    assert!(degraded.contains(&"second_stage_unavailable".to_string()));
}

#[test]
fn second_stage_runs_before_pairwise_alternatives() {
    // Stage 1 alone returns `ambiguous` (Alternatives) when two facts both pass Stage 1 without
    // entailing each other.
    let s2_off = MockSecondStage::new(Stage2Behavior::RejectAll);
    let engine_off = setup_engine_with_verifier(false, Arc::new(AlternativesTriggerVerifier), s2_off.clone());
    let (out_off, _) = recall(&engine_off, "How big is Elena's discount?");
    assert_eq!(s2_off.calls.load(Ordering::SeqCst), 0);
    assert_eq!(out_off.answer_status.as_deref(), Some("ambiguous"));

    // With Stage 2 enabled and rejecting both Stage-1 false positives, Recall must abstain rather
    // than returning `ambiguous` early.
    let s2_reject = MockSecondStage::new(Stage2Behavior::RejectAll);
    let engine_reject = setup_engine_with_verifier(true, Arc::new(AlternativesTriggerVerifier), s2_reject.clone());
    let (out_reject, _) = recall(&engine_reject, "How big is Elena's discount?");
    assert_eq!(s2_reject.calls.load(Ordering::SeqCst), 1);
    assert_eq!(out_reject.answer_status.as_deref(), Some("abstain"));
    assert!(out_reject.memories.is_empty());

    // With Stage 2 confirming only the true answering memory, Recall returns `answerable` instead
    // of `ambiguous`.
    let s2_one = MockSecondStage::new(Stage2Behavior::ConfirmSubstring("five percent"));
    let engine_one = setup_engine_with_verifier(true, Arc::new(AlternativesTriggerVerifier), s2_one.clone());
    let (out_one, _) = recall(&engine_one, "How big is Elena's discount?");
    assert_eq!(s2_one.calls.load(Ordering::SeqCst), 1);
    assert_eq!(out_one.answer_status.as_deref(), Some("answerable"));
    assert!(out_one.memories[0].text.contains("five percent"));
}

#[test]
fn second_stage_open_fusion_rescues_stage1_false_negative() {
    // Stage 1 misses the answer (0.20 < SUPPORT_FLOOR 0.25), but Stage 2 strongly confirms
    // `five percent` (0.92 => fused ~0.63 >= 0.50).
    let s2_off = MockSecondStage::new(Stage2Behavior::ConfirmSubstring("five percent"));
    let engine_off = setup_engine_with_verifier(false, Arc::new(FixedSupportVerifier(0.20)), s2_off.clone());
    let (out_off, _) = recall(&engine_off, "How big is Elena's discount?");
    assert_eq!(out_off.answer_status.as_deref(), Some("abstain"));

    let s2_on = MockSecondStage::new(Stage2Behavior::ConfirmSubstring("five percent"));
    let engine_on = setup_engine_with_verifier(true, Arc::new(FixedSupportVerifier(0.20)), s2_on.clone());
    let (out_on, _) = recall(&engine_on, "How big is Elena's discount?");
    assert_eq!(s2_on.calls.load(Ordering::SeqCst), 1);
    assert_eq!(out_on.answer_status.as_deref(), Some("answerable"));
    assert!(out_on.memories[0].text.contains("five percent"));
}

#[test]
fn second_stage_open_fusion_avoids_additive_fn_when_stage1_is_confident() {
    // Stage 1 is very confident (0.95) and Stage 2 is mildly uncertain (0.35 < 0.50 hard veto):
    // log-odds fusion (~0.76 >= 0.50) keeps the answer instead of adding a false negative.
    let s2 = MockSecondStage::new(Stage2Behavior::Fixed(0.35));
    let engine = setup_engine_with_verifier(true, Arc::new(FixedSupportVerifier(0.95)), s2.clone());
    let (out, _) = recall(&engine, "How big is Elena's discount?");
    assert_eq!(s2.calls.load(Ordering::SeqCst), 1);
    assert_eq!(out.answer_status.as_deref(), Some("answerable"));
}

#[test]
fn second_stage_skips_obvious_stage1_abstentions() {
    // Stage 1 is near-zero (0.0002 < SECOND_STAGE_MIN_P1 0.001): Stage 2 is skipped to save CPU.
    let s2 = MockSecondStage::new(Stage2Behavior::Fixed(0.95));
    let engine = setup_engine_with_verifier(true, Arc::new(FixedSupportVerifier(0.0002)), s2.clone());
    let (out, _) = recall(&engine, "How big is Elena's discount?");
    assert_eq!(s2.calls.load(Ordering::SeqCst), 0);
    assert_eq!(out.answer_status.as_deref(), Some("abstain"));
}

#[test]
fn second_stage_open_fusion_rescues_when_stage1_context_only_is_high() {
    // Stage 1 assigns high `context_only` (0.68) and borderline `support` (0.25), while Stage 2
    // strongly confirms `five percent` (0.92 => fused ~0.66 >= 0.50). Fusion must match
    // `fused_open_w050` (`fused >= 0.50`) rather than comparing fused binary prob against raw
    // Stage-1 `context_only`.
    let sc = VerifierScores {
        support: 0.25,
        context_only: 0.68,
        absent: 0.07,
        ..Default::default()
    };
    let s2 = MockSecondStage::new(Stage2Behavior::ConfirmSubstring("five percent"));
    let engine = setup_engine_with_verifier(true, Arc::new(FixedScoresVerifier(sc)), s2.clone());
    let (out, _) = recall(&engine, "How big is Elena's discount?");
    assert_eq!(s2.calls.load(Ordering::SeqCst), 1);
    assert_eq!(out.answer_status.as_deref(), Some("answerable"));
    assert!(out.memories[0].text.contains("five percent"));
}

#[test]
fn second_stage_skips_when_comparison_pair_is_already_verified() {
    let mut cfg = EngineConfig::default();
    cfg.recall.verify_on_read = true;
    cfg.recall.second_stage_check = true;
    let s2 = MockSecondStage::new(Stage2Behavior::Saturated);
    let clock = Arc::new(VirtualClock::new(1_735_689_600_000));
    let engine = Engine::open(cfg, Arc::new(MemoryBackend::new()), clock.clone(), Arc::new(SeqIds::new(42)))
        .with_verifier(Arc::new(ComparisonIntentVerifier))
        .with_second_stage(s2.clone());

    let admin = Caller::admin("admin");
    let created = engine.handle(
        &admin,
        "AgentCreate",
        &encode_req(
            RequestMeta::default(),
            AgentCreateInput {
                agent_id: Some(AGENT.into()),
                display_name: "S2 Agent".into(),
                ..Default::default()
            },
        ),
    );
    assert!(created.ok(), "AgentCreate failed: {:?}", created.raw().error);

    for text in [
        "Elena launched project Aurora on January 1.",
        "Elena shipped project Aurora on January 8.",
    ] {
        let _: (RememberOutput, _) = call(
            &engine,
            "Remember",
            RememberInput {
                text: text.into(),
                kind: Some(MemoryKind::Event as i32),
                about: vec!["Elena".into()],
                ..Default::default()
            },
        );
        clock.advance(7 * 86_400_000).unwrap();
    }

    let (out, degraded) = recall(&engine, "How many days passed between launching and shipping project Aurora?");
    assert_eq!(out.answer_status.as_deref(), Some("answerable"));
    assert_eq!(s2.calls.load(Ordering::SeqCst), 0);
    assert!(!degraded.iter().any(|d| d.starts_with("second_stage")));
}

struct SubstringSupportVerifier {
    needle: &'static str,
    match_support: f32,
    other_support: f32,
}

impl Verifier for SubstringSupportVerifier {
    fn ready(&self) -> bool {
        true
    }
    fn verify(&self, pairs: &[(&str, &str)]) -> std::result::Result<Vec<VerifierScores>, EmbedError> {
        Ok(pairs
            .iter()
            .map(|(_, b)| {
                let p = if b.contains(self.needle) {
                    self.match_support
                } else {
                    self.other_support
                };
                VerifierScores {
                    support: p,
                    absent: 1.0 - p,
                    ..Default::default()
                }
            })
            .collect())
    }
}

#[test]
fn second_stage_skips_near_certain_stage1_confirmations() {
    // Symmetric upper-tail skip: Stage 1 is near-certain (0.9995 > SECOND_STAGE_MAX_P1 0.999),
    // so Stage 2 is skipped to save CPU while keeping the answerable decision.
    let s2 = MockSecondStage::new(Stage2Behavior::RejectAll);
    let engine = setup_engine_with_verifier(true, Arc::new(FixedSupportVerifier(0.9995)), s2.clone());
    let (out, _) = recall(&engine, "How big is Elena's discount?");
    assert_eq!(s2.calls.load(Ordering::SeqCst), 0);
    assert_eq!(out.answer_status.as_deref(), Some("answerable"));
}

#[test]
fn second_stage_skips_upper_tail_while_fusing_borderline_candidate() {
    // Candidate 1 ("five percent") has p1 = 0.9995 (> SECOND_STAGE_MAX_P1) and skips Stage 2.
    // Candidate 2 ("without asking") has borderline p1 = 0.60 and still runs through Stage 2,
    // where p2 = 0.12 fuses below 0.50 and rejects it.
    let verifier = Arc::new(SubstringSupportVerifier {
        needle: "five percent",
        match_support: 0.9995,
        other_support: 0.60,
    });
    let s2 = MockSecondStage::new(Stage2Behavior::ConfirmSubstring("five percent"));
    let engine = setup_engine_with_verifier(true, verifier, s2.clone());
    let (out, _) = recall(&engine, "How big is Elena's discount?");
    assert_eq!(s2.calls.load(Ordering::SeqCst), 1);
    assert_eq!(s2.total_pairs.load(Ordering::SeqCst), 1);
    assert_eq!(out.answer_status.as_deref(), Some("answerable"));
    assert!(!out.memories.is_empty());
    assert!(out.memories[0].text.contains("five percent"));
}

#[test]
fn second_stage_batches_memories_and_snippets_in_single_call() {
    // When both Stage-1 memories and Stage-1 snippets are present, Stage 2 evaluates both
    // pools in a single batched `check_within` call rather than two separate forward passes.
    let s2 = MockSecondStage::new(Stage2Behavior::ConfirmSubstring("five percent"));
    let engine = setup_engine(true, s2.clone());
    let _: (CaptureOutput, _) = call(
        &engine,
        "Capture",
        CaptureInput {
            events: vec![CaptureEvent {
                event: Some(capture_event::Event::Episode(EpisodeEvent {
                    messages: vec![CapturedMessage {
                        role: "user".into(),
                        author: Some(Author {
                            identity: Some("people:elena".into()),
                            name: "Elena".into(),
                            kind: "person".into(),
                        }),
                        text: "I confirmed Elena's discount is five percent on enterprise deals.".into(),
                        ..Default::default()
                    }],
                })),
                ..Default::default()
            }],
            ..Default::default()
        },
    );

    let (out, degraded) = recall(&engine, "How big is Elena's discount?");
    assert_eq!(
        s2.calls.load(Ordering::SeqCst),
        1,
        "memory + snippet pools must share one batched Stage-2 call"
    );
    assert_eq!(
        s2.total_pairs.load(Ordering::SeqCst),
        3,
        "expected 2 memories + 1 snippet in the single batch"
    );
    assert_eq!(out.answer_status.as_deref(), Some("answerable"));
    assert!(!degraded.iter().any(|d| d.starts_with("second_stage")));
    assert!(!out.memories.is_empty());
    assert!(out.memories[0].text.contains("five percent"));
}
