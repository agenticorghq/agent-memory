//! Engine tests through `Engine::handle` with binary requests: dispatch, authorization,
//! idempotency, intake, the writer lanes and the pipeline control.
#![forbid(unsafe_code)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_memory_core::pipeline::PipelineControl;
use agent_memory_core::ports::{SeqIds, VirtualClock};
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
    fx_with(EngineConfig::default())
}

fn fx_with(cfg: EngineConfig) -> Fx {
    let clock = Arc::new(VirtualClock::new(T0));
    let engine = Engine::open(cfg, Arc::new(MemoryBackend::new()), clock.clone(), Arc::new(SeqIds::new(1)));
    let f = Fx { engine, clock };
    for a in ["agt_a", "agt_b"] {
        let r = f.call(
            &admin(),
            "AgentCreate",
            meta(""),
            AgentCreateInput {
                agent_id: Some(a.into()),
                display_name: a.into(),
                ..Default::default()
            },
        );
        assert!(r.ok(), "{:?}", r.raw().error);
    }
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

/// Encodes `{meta = 1, input = 2}`: the shape of every `XRequest`.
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

    fn remember_ok(&self, c: &Caller, m: RequestMeta, input: RememberInput) -> String {
        let out: RememberOutput = Self::data(&self.call(c, "Remember", m, input));
        out.written[0].r#ref.clone()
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

    fn count(&self, a: &str) -> u64 {
        let out: ListOutput = Self::data(&self.call(
            &admin(),
            "List",
            meta(a),
            ListInput {
                mode: Some(ListMode::Count as i32),
                ..Default::default()
            },
        ));
        out.total
    }
}

fn code(r: &Reply) -> Option<ErrorCode> {
    r.code
}

fn field(r: &Reply) -> Option<String> {
    r.raw().error.and_then(|e| e.field)
}

#[test]
fn dispatch_unknown_garbage_unbuilt_and_paths() {
    let f = fx();
    let r = f.engine.handle(&admin(), "agentmemory.v1.AgentMemory/Nope", &[]);
    assert_eq!(code(&r), Some(ErrorCode::Unsupported));
    let r = f.engine.handle(&admin(), "Remember", &[0xff, 0xff, 0xff]);
    assert_eq!(code(&r), Some(ErrorCode::InvalidInput));
    let r = f.call(
        &agent("agt_a"),
        "agentmemory.v1.AgentMemory/Reflect",
        meta("agt_a"),
        ReflectInput {
            lesson: Some("a lesson for an identity facet".into()),
            core: true,
            ..Default::default()
        },
    );
    assert_eq!(code(&r), Some(ErrorCode::Unsupported), "a part not built yet is unsupported");
    let r = f.call(
        &agent("agt_a"),
        "agentmemory.v1.AgentMemory/Recall",
        meta("agt_a"),
        RecallInput::default(),
    );
    assert_eq!(code(&r), Some(ErrorCode::InvalidInput), "recall needs a query or about");
    let r = f.call(&agent("agt_a"), "Recall", meta("agt_b"), RecallInput::default());
    assert_eq!(code(&r), Some(ErrorCode::NotFound), "binding is checked before routing");
    let r = f.call(
        &agent("agt_a"),
        "Remember",
        RequestMeta {
            idempotency_key: "k".repeat(129),
            ..meta("agt_a")
        },
        remember("long enough"),
    );
    assert_eq!(field(&r).as_deref(), Some("meta.idempotency_key"));
    let r = f.call(&Caller::anonymous(), "Remember", meta("agt_a"), remember("long enough"));
    assert_eq!(code(&r), Some(ErrorCode::Unauthenticated));
    let r = f.call(&agent("agt_a"), "Remember", meta("agt_a"), remember("long enough"));
    assert!(r.ok());
    assert_eq!(r.raw().meta.unwrap().pending, 1);
}

#[test]
fn trust_follows_the_connection() {
    let f = fx();
    let cases = [
        (agent("agt_a"), RequestMeta::default(), Trust::Agent),
        (admin(), RequestMeta::default(), Trust::Admin),
        (
            admin(),
            RequestMeta {
                content_trust: Some(Trust::System as i32),
                ..Default::default()
            },
            Trust::System,
        ),
        (
            admin(),
            RequestMeta {
                content_trust: Some(Trust::External as i32),
                ..Default::default()
            },
            Trust::External,
        ),
        (
            admin(),
            RequestMeta {
                act_as: Some(ActAs::Agent as i32),
                ..Default::default()
            },
            Trust::Agent,
        ),
    ];
    for (i, (c, m, want)) in cases.into_iter().enumerate() {
        let r = f.remember_ok(
            &c,
            RequestMeta {
                agent: "agt_a".into(),
                ..m
            },
            remember(&format!("memory number {i}")),
        );
        assert_eq!(f.get("agt_a", &r, false).trust, want as i32, "case {i}");
    }
}

#[test]
fn agents_cannot_relay_name_others_or_call_admin_operations() {
    let f = fx();
    let a = agent("agt_a");
    for m in [
        RequestMeta {
            act_as: Some(ActAs::Agent as i32),
            ..meta("agt_a")
        },
        RequestMeta {
            content_trust: Some(Trust::System as i32),
            ..meta("agt_a")
        },
        RequestMeta {
            attribution: Some(Attribution {
                author: None,
                via: "x".into(),
            }),
            ..meta("agt_a")
        },
    ] {
        assert_eq!(
            code(&f.call(&a, "Remember", m, remember("relayed content"))),
            Some(ErrorCode::Forbidden)
        );
    }
    assert_eq!(f.count("agt_a"), 0, "refused calls write nothing");
    assert_eq!(
        code(&f.call(&a, "Remember", meta("agt_b"), remember("into b's store"))),
        Some(ErrorCode::NotFound)
    );
    assert_eq!(
        code(&f.call(&admin(), "Remember", meta("agt_missing"), remember("into nowhere"))),
        Some(ErrorCode::NotFound)
    );
    let rule = RuleAddInput {
        rule: Some(RuleSpec {
            text: "No Python.".into(),
            polarity: Polarity::Forbid as i32,
            target: "Python_Runtime".into(),
            ..Default::default()
        }),
    };
    assert_eq!(
        code(&f.call(&a, "RuleAdd", meta("agt_a"), rule.clone())),
        Some(ErrorCode::Forbidden)
    );
    let act = RequestMeta {
        act_as: Some(ActAs::Agent as i32),
        ..meta("agt_a")
    };
    assert_eq!(
        code(&f.call(&admin(), "RuleAdd", act, rule.clone())),
        Some(ErrorCode::Forbidden),
        "FX-31"
    );
    assert_eq!(
        code(&f.call(&a, "AgentList", meta("agt_a"), AgentListInput::default())),
        Some(ErrorCode::Forbidden)
    );
    assert!(f.call(&admin(), "RuleAdd", meta("agt_a"), rule).ok());
    // Trust caps: an agent cannot supersede or forget higher-trust memories.
    let sys = f.remember_ok(
        &admin(),
        RequestMeta {
            content_trust: Some(Trust::System as i32),
            ..meta("agt_a")
        },
        remember("CI verified the build"),
    );
    let r = f.call(
        &a,
        "Remember",
        meta("agt_a"),
        RememberInput {
            replaces: Some(sys.clone()),
            ..remember("the build is broken")
        },
    );
    assert_eq!((code(&r), field(&r).as_deref()), (Some(ErrorCode::Forbidden), Some("replaces")));
    let r = f.call(
        &a,
        "Forget",
        meta("agt_a"),
        ForgetInput {
            target: Some(forget_input::Target::Refs(RefList { refs: vec![sys] })),
            ..Default::default()
        },
    );
    assert_eq!(code(&r), Some(ErrorCode::Forbidden));
    let r = f.call(
        &a,
        "Forget",
        meta("agt_a"),
        ForgetInput {
            target: Some(forget_input::Target::AgentWide(true)),
            ..Default::default()
        },
    );
    assert_eq!(code(&r), Some(ErrorCode::Forbidden));
}

#[test]
fn idempotency_per_caller_with_conflict_and_window() {
    let f = fx();
    let a = agent("agt_a");
    let keyed = |k: &str| RequestMeta {
        idempotency_key: k.into(),
        ..meta("agt_a")
    };
    let first = f.call(&a, "Remember", keyed("k1"), remember("retry three times"));
    let again = f.call(&a, "Remember", keyed("k1"), remember("retry three times"));
    assert_eq!(first.raw().data, again.raw().data, "the stored response is returned");
    assert_eq!(f.count("agt_a"), 1);
    let other = f.call(&a, "Remember", keyed("k1"), remember("retry five times"));
    assert_eq!(
        (code(&other), field(&other).as_deref()),
        (Some(ErrorCode::Conflict), Some("meta.idempotency_key"))
    );
    // A refused call is not stored: the key can be retried with a valid input.
    assert_eq!(
        code(&f.call(&a, "Remember", keyed("k2"), remember("short"))),
        Some(ErrorCode::InvalidInput)
    );
    assert!(f.call(&a, "Remember", keyed("k2"), remember("now long enough")).ok());
    // Another caller (credential) with the same key is independent.
    let other_caller = Caller::agent("agt_a", "dev_other");
    let r = f.call(&other_caller, "Remember", keyed("k1"), remember("retry three times"));
    assert_ne!(r.raw().data, first.raw().data);
    assert_eq!(f.count("agt_a"), 3);
    // A dry run writes nothing and stores nothing.
    let dry = f.call(
        &a,
        "Remember",
        RequestMeta {
            dry_run: true,
            ..keyed("k3")
        },
        remember("only a dry run"),
    );
    assert_eq!(dry.raw().meta.unwrap().status, ResponseStatus::DryRun as i32);
    assert_eq!(f.count("agt_a"), 3);
    // After 24 h the key is free again.
    f.clock.advance(24 * 3600 * 1000).unwrap();
    let late = f.call(&a, "Remember", keyed("k1"), remember("retry three times"));
    assert_ne!(late.raw().data, first.raw().data);
    assert_eq!(f.count("agt_a"), 4);
}

#[test]
fn intake_validation_split_kinds_hints_and_redaction() {
    let f = fx();
    let a = agent("agt_a");
    let m = || meta("agt_a");
    let bad = |input: RememberInput| field(&f.call(&a, "Remember", m(), input));
    assert_eq!(bad(remember("7 bytes")).as_deref(), Some("text"));
    assert_eq!(bad(remember(&"x".repeat(65_537))).as_deref(), Some("text"));
    assert_eq!(
        bad(RememberInput {
            detail: Some("d".into()),
            ..remember(&"x".repeat(2_001))
        })
        .as_deref(),
        Some("text")
    );
    assert_eq!(
        bad(RememberInput {
            kind: Some(MemoryKind::Rule as i32),
            ..remember("always use HS256")
        })
        .as_deref(),
        Some("kind")
    );
    assert_eq!(
        bad(RememberInput {
            about: vec!["A".into(); 17],
            ..remember("too many entities")
        })
        .as_deref(),
        Some("about")
    );
    let hint = |k: &str, v: &str| RememberInput {
        about: vec!["Priya_Nair".into()],
        entity_kinds: [(k.to_string(), v.to_string())].into_iter().collect(),
        ..remember("Priya maintains the guide")
    };
    assert_eq!(bad(hint("Ana", "person")).as_deref(), Some("entity_kinds.Ana"));
    assert_eq!(bad(hint("Priya_Nair", "human")).as_deref(), Some("entity_kinds.Priya_Nair"));
    assert!(
        f.call(&a, "Remember", m(), hint("priya nair", "person")).ok(),
        "hints match by name key"
    );
    let r = f.call(
        &a,
        "Remember",
        m(),
        RememberInput {
            about: vec!["Billing".into(), "acme:member/0101".into()],
            ..remember("about an identity")
        },
    );
    assert_eq!(
        (code(&r), field(&r).as_deref()),
        (Some(ErrorCode::NotFound), Some("about[1]")),
        "FX-28"
    );
    let ts = |ms: i64| agent_memory_core::proto::time::ms_timestamp(ms);
    assert_eq!(
        bad(RememberInput {
            valid_to: Some(ts(T0)),
            ..remember("ends before it starts")
        })
        .as_deref(),
        Some("valid_to")
    );
    let long = format!("Postmortem of the outage. {}", "Timeline entry with details. ".repeat(80));
    let r = f.remember_ok(&a, m(), remember(&long));
    let got = f.get("agt_a", &r, true);
    assert_eq!(got.text, "Postmortem of the outage. Timeline entry with details. Timeline entry with details. Timeline entry with details. Timeline entry with details. Timeline entry with details. Timeline entry with details. Timeline entry with details. Timeline entry with details. Timeline entry with details.");
    assert!(got.text.len() <= 300);
    assert_eq!(got.detail.as_deref(), Some(long.as_str()));
    let s = f.remember_ok(
        &a,
        m(),
        remember("the deploy token is ghp_abcdefghijklmnopqrstuvwxyz0123456789 keep it"),
    );
    assert_eq!(f.get("agt_a", &s, false).text, "the deploy token is [REDACTED] keep it");
    let old = f.remember_ok(
        &a,
        m(),
        RememberInput {
            kind: Some(MemoryKind::Fact as i32),
            ..remember("Auth uses RS256")
        },
    );
    f.clock.advance(1000).unwrap();
    let out: RememberOutput = Fx::data(&f.call(
        &a,
        "Remember",
        m(),
        RememberInput {
            replaces: Some(old.clone()),
            ..remember("Auth uses EdDSA now")
        },
    ));
    assert_eq!(out.superseded, vec![old.clone()]);
    let o = f.get("agt_a", &old, false);
    assert_eq!(o.valid_to, Some(ts(T0 + 1000)));
    assert_eq!(o.status, Status::Active as i32, "a superseded memory stays active");
}

#[test]
fn pipeline_pause_and_drain() {
    let f = fx_with(EngineConfig {
        inline_pipeline: true,
        ..Default::default()
    });
    let a = agent("agt_a");
    f.engine.pause(None);
    let r = f.remember_ok(&a, meta("agt_a"), remember("paused at received"));
    assert_eq!(f.get("agt_a", &r, false).stage, Stage::Received as i32);
    let report = f
        .engine
        .drain(Some(&"agt_a".to_string()), Instant::now() + Duration::from_secs(5))
        .unwrap();
    assert_eq!(report.jobs_run, 4, "encode, appraise, link, consolidate");
    assert!(report.pending.is_empty());
    assert_eq!(f.get("agt_a", &r, false).stage, Stage::Consolidated as i32);
    f.engine.resume(None);
    let r2 = f.remember_ok(&a, meta("agt_a"), remember("inline pipeline runs now"));
    assert_eq!(f.get("agt_a", &r2, false).stage, Stage::Consolidated as i32);
}

#[test]
fn lanes_serialize_one_agent_and_group_commit() {
    let f = Arc::new(fx());
    let threads: Vec<_> = (0..8)
        .map(|t| {
            let f = f.clone();
            std::thread::spawn(move || {
                (0..20)
                    .map(|i| f.remember_ok(&agent("agt_a"), meta("agt_a"), remember(&format!("thread {t} memory {i}"))))
                    .collect::<Vec<_>>()
            })
        })
        .collect();
    let mut refs: Vec<String> = threads.into_iter().flat_map(|h| h.join().unwrap()).collect();
    refs.sort();
    refs.dedup();
    assert_eq!(refs.len(), 160);
    assert_eq!(f.count("agt_a"), 160);
    let stats = f.engine.lane_stats();
    assert!(stats.batches <= stats.ops, "{stats:?}");
}

#[test]
fn forget_revise_rules_and_list() {
    let f = fx();
    let (a, m) = (agent("agt_a"), || meta("agt_a"));
    let refs = |r: &str| ForgetInput {
        target: Some(forget_input::Target::Refs(RefList { refs: vec![r.into()] })),
        ..Default::default()
    };
    let x = f.remember_ok(&a, m(), remember("wrong bucket in eu-west-1"));
    let out: ForgetOutput = Fx::data(&f.call(&a, "Forget", m(), refs(&x)));
    assert_eq!((out.retracted, out.purged), (1, 0));
    assert_eq!(f.get("agt_a", &x, false).retired_reason, Some(RetiredReason::Retracted as i32));
    assert_eq!(f.count("agt_a"), 0, "list does not show retired memories by default");
    let restored: ReviseOutput = Fx::data(&f.call(
        &a,
        "Revise",
        m(),
        ReviseInput {
            r#ref: x.clone(),
            action: ReviseAction::Restore as i32,
            ..Default::default()
        },
    ));
    assert_eq!(restored.status, Status::Active as i32);
    let purge = ForgetInput { purge: true, ..refs(&x) };
    let out: ForgetOutput = Fx::data(&f.call(&a, "Forget", m(), purge));
    assert_eq!(out.purged, 1);
    assert_eq!(
        code(&f.call(
            &a,
            "Get",
            m(),
            GetInput {
                refs: vec![x],
                ..Default::default()
            }
        )),
        Some(ErrorCode::NotFound)
    );
    let rule = |text: &str, scope: RuleScope| RuleAddInput {
        rule: Some(RuleSpec {
            text: text.into(),
            polarity: Polarity::Require as i32,
            target: "T".into(),
            scope: Some(scope as i32),
            ..Default::default()
        }),
    };
    let big = "x".repeat(480);
    for i in 0..4 {
        assert!(f.call(&admin(), "RuleAdd", m(), rule(&format!("{i}{big}"), RuleScope::Always)).ok());
    }
    let r = f.call(&admin(), "RuleAdd", m(), rule(&format!("5{big}"), RuleScope::Always));
    assert_eq!(code(&r), Some(ErrorCode::TooLarge), "the always-rules budget");
    assert!(f.call(&admin(), "RuleAdd", m(), rule(&format!("6{big}"), RuleScope::OnMatch)).ok());
    let rules: RuleListOutput = Fx::data(&f.call(
        &a,
        "RuleList",
        m(),
        RuleListInput {
            scope: Some(RuleScope::Always as i32),
            ..Default::default()
        },
    ));
    assert_eq!(rules.rules.len(), 4);
    let retract: RuleRetractOutput = Fx::data(&f.call(
        &admin(),
        "RuleRetract",
        m(),
        RuleRetractInput {
            r#ref: Some(rules.rules[0].r#ref.clone()),
            ..Default::default()
        },
    ));
    assert_eq!(retract.results[0].effect, "retracted");
    let grouped: ListOutput = Fx::data(&f.call(
        &a,
        "List",
        m(),
        ListInput {
            mode: Some(ListMode::Count as i32),
            group_by: Some("kind".into()),
            ..Default::default()
        },
    ));
    assert_eq!(
        grouped.groups,
        vec![CountGroup {
            key: "rule".into(),
            count: 4
        }]
    );
    let r = f.call(
        &a,
        "List",
        m(),
        ListInput {
            group_by: Some("colour".into()),
            ..Default::default()
        },
    );
    assert_eq!(field(&r).as_deref(), Some("group_by"));
    let r = f.call(
        &a,
        "List",
        m(),
        ListInput {
            min_salience: Some(0.5),
            ..Default::default()
        },
    );
    assert_eq!(code(&r), None, "min_salience reads the appraisal (P1b)");
    let r = f.call(
        &a,
        "List",
        m(),
        ListInput {
            source: Some("doc".into()),
            ..Default::default()
        },
    );
    assert_eq!(code(&r), Some(ErrorCode::NotFound), "no source named doc (C4a)");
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
    impl agent_memory_core::ports::MemoryCurator for TestCurator {
        fn writes(&self) -> bool {
            self.writes
        }
        fn reconcile(
            &self,
            observation: &str,
            _existing: &[agent_memory_core::ports::ExistingMemoryView],
        ) -> std::result::Result<Vec<agent_memory_core::ports::CuratorAction>, String> {
            Ok(vec![agent_memory_core::ports::CuratorAction::Add {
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
