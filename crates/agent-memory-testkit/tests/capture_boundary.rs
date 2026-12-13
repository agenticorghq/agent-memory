//! Capture episode byte boundaries and whole-call rejection on both storage backends.
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::proto::v1::*;
use agent_memory_core::storage::*;
use agent_memory_core::{Caller, Engine, EngineConfig, Reply};
use agent_memory_testkit::BackendKind;
use prost::Message;

const A: &str = "agt_capture_boundary";
const T0: i64 = 1_772_355_600_000;
const MAX_BYTES: usize = 262_144;

fn request<I: Message>(meta: RequestMeta, input: I) -> Vec<u8> {
    let mut b = Vec::new();
    prost::encoding::message::encode(1, &meta, &mut b);
    prost::encoding::message::encode(2, &input, &mut b);
    b
}

struct Fx {
    engine: Engine,
    _clock: Arc<VirtualClock>,
    _inst: agent_memory_testkit::backends::Instance,
}

fn fx(kind: BackendKind) -> Fx {
    let inst = kind.make().unwrap();
    let clock = Arc::new(VirtualClock::new(T0));
    let engine = Engine::open(
        EngineConfig::default(),
        inst.backend.clone(),
        clock.clone(),
        Arc::new(SeqIds::new(19)),
    );
    let f = Fx {
        engine,
        _clock: clock,
        _inst: inst,
    };
    let created = f.admin_call(
        "AgentCreate",
        "",
        RequestMeta::default(),
        AgentCreateInput {
            agent_id: Some(A.into()),
            display_name: A.into(),
            ..Default::default()
        },
    );
    assert!(created.ok(), "{:?}", created.raw().error);
    f
}

fn both(f: fn(BackendKind)) {
    f(BackendKind::Memory);
    f(BackendKind::Sqlite);
}

fn episode(texts: Vec<String>) -> CaptureEvent {
    CaptureEvent {
        at: None,
        event: Some(capture_event::Event::Episode(EpisodeEvent {
            messages: texts
                .into_iter()
                .map(|text| CapturedMessage {
                    role: "user".into(),
                    text,
                    ..Default::default()
                })
                .collect(),
        })),
    }
}

impl Fx {
    fn admin_call<I: Message>(&self, method: &str, agent: &str, mut meta: RequestMeta, input: I) -> Reply {
        meta.agent = agent.into();
        self.engine
            .handle(&Caller::admin("adm_capture_boundary"), method, &request(meta, input))
    }

    fn capture(&self, events: Vec<CaptureEvent>, key: &str) -> Reply {
        self.admin_call(
            "Capture",
            A,
            RequestMeta {
                idempotency_key: key.into(),
                ..Default::default()
            },
            CaptureInput { events, hook: None },
        )
    }

    fn episodes(&self) -> Vec<(EpisodeRid, Vec<agent_memory_core::storage::EpisodeMessage>)> {
        let store = self.engine.store(A).unwrap().unwrap();
        let read = store.read().unwrap();
        // Episode RIDs start at one and are monotonically assigned by these fresh test stores.
        (1..=16)
            .filter_map(|rid| {
                read.episode(EpisodeRid(rid))
                    .unwrap()
                    .map(|(_, messages)| (EpisodeRid(rid), messages))
            })
            .collect()
    }
}

#[test]
fn capture_keeps_final_ascii_and_multibyte_markers_at_both_raw_boundaries() {
    both(|kind| {
        let f = fx(kind);
        for (n, marker) in [(MAX_BYTES - 1, "!"), (MAX_BYTES, "é")] {
            let text = format!("{}{}", "a".repeat(n - marker.len()), marker);
            let reply = f.capture(vec![episode(vec![text.clone()])], &format!("boundary-{n}"));
            assert!(reply.ok(), "{kind:?}: {:?}", reply.raw().error);
            let episodes = f.episodes();
            let stored = episodes.last().unwrap().1[0].text.clone();
            assert!(stored.ends_with(marker), "{kind:?}: final marker must survive intact");
            assert_eq!(stored, text, "{kind:?}");
        }
    });
}

#[test]
fn capture_rejects_262145_raw_bytes_without_truncating_or_writing() {
    both(|kind| {
        let f = fx(kind);
        let before = f.episodes().len();
        let text = "x".repeat(MAX_BYTES + 1);
        let reply = f.capture(vec![episode(vec![text])], "too-large");
        assert_eq!(reply.code, Some(ErrorCode::InvalidInput), "{kind:?}");
        assert_eq!(reply.raw().error.unwrap().message, "episode exceeds the 262144-byte limit");
        assert_eq!(f.episodes().len(), before, "{kind:?}");
        assert!(
            f.capture(vec![episode(vec!["retry works".into()])], "too-large").ok(),
            "{kind:?}: rejected calls must not consume their idempotency key"
        );
    });
}

#[test]
fn capture_checks_post_redaction_size_and_rejects_the_entire_batch() {
    both(|kind| {
        let f = fx(kind);
        // This sensitive-value form expands when its short value becomes [REDACTED].
        let prefix = "password=x\n";
        let expanding = format!("{prefix}{}", "a".repeat(MAX_BYTES - prefix.len()));
        assert_eq!(expanding.len(), MAX_BYTES);
        let invalid_second = episode(vec![expanding]);
        let valid_first = episode(vec!["must not be committed".into()]);
        let before = f.episodes().len();
        let reply = f.capture(vec![valid_first, invalid_second], "redaction-batch");
        assert_eq!(reply.code, Some(ErrorCode::InvalidInput), "{kind:?}");
        assert_eq!(f.episodes().len(), before, "{kind:?}");
    });
}
