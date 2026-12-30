//! Integration tests for redaction notices across write RPCs.
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::ports::{CuratorAction, ExistingMemoryView, MemoryCurator, SeqIds, VirtualClock};
use agent_memory_core::proto::v1::*;
use agent_memory_core::{Caller, Engine, EngineConfig, Reply};
use agent_memory_store_memory::MemoryBackend;
use prost::Message;

const T0: i64 = 1_772_355_600_000; // 2026-03-01T09:00:00Z

struct Fx {
    engine: Engine,
    clock: Arc<VirtualClock>,
}

fn fx() -> Fx {
    let clock = Arc::new(VirtualClock::new(T0));
    let engine = Engine::open(
        EngineConfig::default(),
        Arc::new(MemoryBackend::new()),
        clock.clone(),
        Arc::new(SeqIds::new(1)),
    );
    let f = Fx { engine, clock };
    let r = f.call(
        &admin(),
        "AgentCreate",
        meta(""),
        AgentCreateInput {
            agent_id: Some("agt_a".into()),
            display_name: "agt_a".into(),
            ..Default::default()
        },
    );
    assert!(r.ok(), "{:?}", r.raw().error);
    f
}

fn admin() -> Caller {
    Caller::admin("adm_test")
}

fn agent(a: &str) -> Caller {
    Caller::agent(a, format!("dev_{a}"))
}

fn meta(agent: &str) -> RequestMeta {
    RequestMeta {
        agent: agent.into(),
        ..Default::default()
    }
}

fn remember(text: &str) -> RememberInput {
    RememberInput {
        text: text.into(),
        ..Default::default()
    }
}

fn request<I: Message>(meta: RequestMeta, input: I) -> Vec<u8> {
    let mut b = Vec::new();
    prost::encoding::message::encode(1, &meta, &mut b);
    prost::encoding::message::encode(2, &input, &mut b);
    b
}

impl Fx {
    fn call<I: Message>(&self, c: &Caller, method: &str, m: RequestMeta, input: I) -> Reply {
        self.engine.handle(c, method, &request(m, input))
    }

    fn data<O: Message + Default>(r: &Reply) -> O {
        assert!(r.ok(), "{:?}", r.raw().error);
        O::decode(r.raw().data.unwrap_or_default().as_slice()).unwrap()
    }

    fn get(&self, a: &str, r: &str, detail: bool) -> Memory {
        let out: GetOutput = Self::data(&self.call(
            &admin(),
            "Get",
            meta(a),
            GetInput {
                refs: vec![r.into()],
                detail,
                signals: false,
                ..Default::default()
            },
        ));
        out.memories.into_iter().next().unwrap()
    }
}

#[test]
fn save_keeps_harmless_settings_and_reports_when_redacted() {
    let f = fx();
    let a = agent("agt_a");
    let text_meta = || RequestMeta {
        agent: "agt_a".into(),
        render: Some(Render::Text as i32),
        ..Default::default()
    };
    let warnings = |r: &Reply| r.raw().meta.unwrap_or_default().warnings;

    // Harmless config values stay intact and emit no redaction warning.
    let harmless = "Auth config sets refreshToken:true, apiKey: null, auth: enabled, token: 3600.";
    let reply = f.call(&a, "Remember", text_meta(), remember(harmless));
    assert!(warnings(&reply).is_empty(), "unexpected warnings: {:?}", warnings(&reply));
    let rendered = reply.rendered.as_deref().unwrap_or("");
    assert!(rendered.starts_with("ok m-"), "rendered: {rendered:?}");
    assert!(!rendered.contains("redacted"), "rendered: {rendered:?}");
    let out: RememberOutput = Fx::data(&reply);
    assert_eq!(f.get("agt_a", &out.written[0].r#ref, false).text, harmless);

    // Real secrets are redacted, and the save answer tells the caller (both text and warnings)
    // without echoing the secret.
    let secret = "refreshToken: ghp_abcdefghijklmnopqrstuvwxyz0123456789 and api_key: s3cr3t";
    let reply = f.call(&a, "Remember", text_meta(), remember(secret));
    assert_eq!(warnings(&reply), vec!["redacted: 2 values replaced with [REDACTED]".to_string()]);
    let rendered = reply.rendered.as_deref().unwrap_or("");
    assert!(rendered.starts_with("ok m-"), "rendered: {rendered:?}");
    assert!(
        rendered.contains("redacted: 2 values replaced with [REDACTED]"),
        "rendered: {rendered:?}"
    );
    assert!(!rendered.contains("ghp_") && !rendered.contains("s3cr3t"), "rendered: {rendered:?}");
    let out: RememberOutput = Fx::data(&reply);
    let saved_ref = out.written[0].r#ref.clone();
    assert_eq!(
        f.get("agt_a", &saved_ref, false).text,
        "refreshToken: [REDACTED] and api_key: [REDACTED]"
    );

    // Redaction in detail also notifies the caller.
    let reply = f.call(
        &a,
        "Remember",
        text_meta(),
        RememberInput {
            detail: Some("password: hunter2".into()),
            ..remember("Deployment note without secrets in gist")
        },
    );
    assert_eq!(warnings(&reply), vec!["redacted: 1 value replaced with [REDACTED]".to_string()]);
    assert!(reply
        .rendered
        .as_deref()
        .unwrap_or("")
        .contains("redacted: 1 value replaced with [REDACTED]"));

    // Revise (supersede) and Reflect (lesson) also notify on redaction.
    f.clock.advance(1000).unwrap();
    let rev = f.call(
        &a,
        "Revise",
        text_meta(),
        ReviseInput {
            r#ref: saved_ref,
            action: ReviseAction::Supersede as i32,
            replacement: Some(remember("updated client_secret='xyz'")),
            ..Default::default()
        },
    );
    assert_eq!(warnings(&rev), vec!["redacted: 1 value replaced with [REDACTED]".to_string()]);
    assert!(rev
        .rendered
        .as_deref()
        .unwrap_or("")
        .contains("redacted: 1 value replaced with [REDACTED]"));

    let refl = f.call(
        &a,
        "Reflect",
        text_meta(),
        ReflectInput {
            lesson: Some("Never log DB_PASSWORD=s3cr3t in traces".into()),
            ..Default::default()
        },
    );
    assert_eq!(warnings(&refl), vec!["redacted: 1 value replaced with [REDACTED]".to_string()]);
    assert!(refl
        .rendered
        .as_deref()
        .unwrap_or("")
        .contains("redacted: 1 value replaced with [REDACTED]"));

    // Capture, Reconcile, NoteSet, NoteAppend, WatchAdd, RuleAdd, and IdentityEdit also report
    // redaction notices when values are replaced.
    let one_notice = vec!["redacted: 1 value replaced with [REDACTED]".to_string()];

    let cap = f.call(
        &a,
        "Capture",
        text_meta(),
        CaptureInput {
            events: vec![CaptureEvent {
                at: None,
                event: Some(capture_event::Event::Episode(EpisodeEvent {
                    messages: vec![CapturedMessage {
                        role: "user".into(),
                        text: "Use password: hunter2 on staging".into(),
                        ..Default::default()
                    }],
                })),
            }],
            hook: None,
        },
    );
    assert_eq!(warnings(&cap), one_notice);
    assert!(cap
        .rendered
        .as_deref()
        .unwrap_or("")
        .contains("redacted: 1 value replaced with [REDACTED]"));

    struct TestCurator {
        writes: bool,
    }
    impl MemoryCurator for TestCurator {
        fn writes(&self) -> bool {
            self.writes
        }
        fn reconcile(&self, observation: &str, _existing: &[ExistingMemoryView]) -> std::result::Result<Vec<CuratorAction>, String> {
            Ok(vec![CuratorAction::Add {
                text: observation.to_string(),
                kind: agent_memory_core::model::enums::Kind::Fact,
                about: vec![],
                triple: None,
                valid_from_ms: None,
                salience: None,
            }])
        }
    }
    for writes in [false, true] {
        let clock = Arc::new(VirtualClock::new(T0));
        let engine = Engine::open(
            EngineConfig::default(),
            Arc::new(MemoryBackend::new()),
            clock.clone(),
            Arc::new(SeqIds::new(1)),
        )
        .with_curator(Arc::new(TestCurator { writes }));
        let rf = Fx { engine, clock };
        let created = rf.call(
            &admin(),
            "AgentCreate",
            meta(""),
            AgentCreateInput {
                agent_id: Some("agt_a".into()),
                display_name: "agt_a".into(),
                ..Default::default()
            },
        );
        assert!(created.ok(), "{:?}", created.raw().error);
        let rec = rf.call(
            &a,
            "Reconcile",
            text_meta(),
            ReconcileInput {
                text: "Staging uses otp_token: 48291".into(),
                ..Default::default()
            },
        );
        assert!(rec.ok(), "writes={writes} err={:?}", rec.raw().error);
        assert_eq!(warnings(&rec), one_notice, "writes={writes}");
        assert!(
            rec.rendered
                .as_deref()
                .unwrap_or("")
                .contains("redacted: 1 value replaced with [REDACTED]"),
            "writes={writes} rendered={:?}",
            rec.rendered
        );
    }

    let nset = f.call(
        &a,
        "NoteSet",
        text_meta(),
        NoteSetInput {
            scope: Some(NoteScope::Agent as i32),
            section: "ops".into(),
            text: "Rotate db_pwd: 1234 weekly".into(),
            if_etag: None,
        },
    );
    assert_eq!(warnings(&nset), one_notice);
    assert!(nset
        .rendered
        .as_deref()
        .unwrap_or("")
        .contains("redacted: 1 value replaced with [REDACTED]"));

    let napp = f.call(
        &a,
        "NoteAppend",
        text_meta(),
        NoteAppendInput {
            scope: Some(NoteScope::Agent as i32),
            section: "ops".into(),
            text: "Also check card_pin: 5678".into(),
        },
    );
    assert_eq!(warnings(&napp), one_notice);
    assert!(napp
        .rendered
        .as_deref()
        .unwrap_or("")
        .contains("redacted: 1 value replaced with [REDACTED]"));

    let watch = f.call(
        &a,
        "WatchAdd",
        text_meta(),
        WatchAddInput {
            text: "Rotate aws_secret_key: default".into(),
            on_tool: Some("deploy".into()),
            ..Default::default()
        },
    );
    assert!(watch.ok(), "{:?}", watch.raw().error);
    assert_eq!(warnings(&watch), one_notice);
    assert!(watch
        .rendered
        .as_deref()
        .unwrap_or("")
        .contains("redacted: 1 value replaced with [REDACTED]"));

    let rule = f.call(
        &admin(),
        "RuleAdd",
        text_meta(),
        RuleAddInput {
            rule: Some(RuleSpec {
                polarity: Polarity::Forbid as i32,
                target: "secrets".into(),
                text: "Never share vaultPin: 1234".into(),
                ..Default::default()
            }),
        },
    );
    assert!(rule.ok(), "{:?}", rule.raw().error);
    assert_eq!(warnings(&rule), one_notice);
    assert!(rule
        .rendered
        .as_deref()
        .unwrap_or("")
        .contains("redacted: 1 value replaced with [REDACTED]"));

    let id_edit = f.call(
        &admin(),
        "IdentityEdit",
        text_meta(),
        IdentityEditInput {
            facet: Facet::SelfKnowledge as i32,
            text: Some("Backup passcode: 9999 is stored in vault".into()),
            ..Default::default()
        },
    );
    assert!(id_edit.ok(), "{:?}", id_edit.raw().error);
    assert_eq!(warnings(&id_edit), one_notice);
    assert!(id_edit
        .rendered
        .as_deref()
        .unwrap_or("")
        .contains("redacted: 1 value replaced with [REDACTED]"));
}
