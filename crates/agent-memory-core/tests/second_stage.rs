//! End-to-end tests for the opt-in second-stage answerability checker (T-A678) in `Recall`.
#![forbid(unsafe_code)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use agent_memory_core::ports::{EmbedError, SecondStageChecker, SeqIds, Verifier, VerifierScores, VirtualClock};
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

enum Stage2Behavior {
    ConfirmSubstring(&'static str),
    RejectAll,
    Saturated,
}

struct MockSecondStage {
    behavior: Stage2Behavior,
    calls: AtomicUsize,
}

impl MockSecondStage {
    fn new(behavior: Stage2Behavior) -> Arc<Self> {
        Arc::new(Self {
            behavior,
            calls: AtomicUsize::new(0),
        })
    }
}

impl SecondStageChecker for MockSecondStage {
    fn ready(&self) -> bool {
        true
    }
    fn check(&self, pairs: &[(&str, &str)]) -> std::result::Result<Vec<f32>, EmbedError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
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
                Stage2Behavior::RejectAll => 0.08,
                Stage2Behavior::Saturated => 0.90,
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

fn setup_engine(second_stage_check: bool, s2: Arc<MockSecondStage>) -> Engine {
    let mut cfg = EngineConfig::default();
    cfg.recall.verify_on_read = true;
    cfg.recall.second_stage_check = second_stage_check;
    let engine = Engine::open(
        cfg,
        Arc::new(MemoryBackend::new()),
        Arc::new(VirtualClock::new(1_735_689_600_000)),
        Arc::new(SeqIds::new(42)),
    )
    .with_verifier(Arc::new(AlwaysSupportVerifier))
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
