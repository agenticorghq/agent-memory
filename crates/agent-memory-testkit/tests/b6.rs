//! P1b B6 through the engine on both backends: `identity edit`, `show`, `explain`, `changes` and
//! `revert` (the exact earlier self-model), the SELF section of `context` and its etag (I-10), the
//! `core_*` events in order (I-12's outbox half), a core memory suppressed by a rule, and the
//! relationship and appraisal sections of `about`.
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::model::identity::{CoreMemory, CoreRid, CoreStatus, Facet as F};
use agent_memory_core::ports::{Clock, SeqIds, VirtualClock};
use agent_memory_core::proto::v1::*;
use agent_memory_core::storage::{EventSeq, WriteOpts};
use agent_memory_core::{Caller, Engine, EngineConfig, Reply};
use agent_memory_testkit::BackendKind;
use prost::Message;

const A: &str = "agt_i";
const T0: i64 = 1_772_355_600_000;

fn request<I: Message>(meta: RequestMeta, input: I) -> Vec<u8> {
    let mut b = Vec::new();
    prost::encoding::message::encode(1, &meta, &mut b);
    prost::encoding::message::encode(2, &input, &mut b);
    b
}

fn data<O: Message + Default>(r: &Reply) -> O {
    assert!(r.ok(), "{:?}", r.raw().error);
    O::decode(r.raw().data.unwrap_or_default().as_slice()).unwrap()
}

fn code(r: &Reply) -> i32 {
    r.raw().error.expect("an error").code
}

struct Fx {
    engine: Engine,
    clock: Arc<VirtualClock>,
    _inst: agent_memory_testkit::backends::Instance,
}

fn fx(kind: BackendKind) -> Fx {
    let inst = kind.make().unwrap();
    let clock = Arc::new(VirtualClock::new(T0));
    let engine = Engine::open(
        EngineConfig::default(),
        inst.backend.clone(),
        clock.clone(),
        Arc::new(SeqIds::new(33)),
    );
    let f = Fx {
        engine,
        clock,
        _inst: inst,
    };
    let r = f.admin(
        "AgentCreate",
        "",
        AgentCreateInput {
            agent_id: Some(A.into()),
            display_name: "i".into(),
            ..Default::default()
        },
    );
    assert!(r.ok(), "{:?}", r.raw().error);
    f
}

impl Fx {
    fn call<I: Message>(&self, c: &Caller, method: &str, meta: RequestMeta, input: I) -> Reply {
        self.engine.handle(c, method, &request(meta, input))
    }

    fn admin<I: Message>(&self, method: &str, agent: &str, input: I) -> Reply {
        let meta = RequestMeta {
            agent: agent.into(),
            ..Default::default()
        };
        self.call(&Caller::admin("adm"), method, meta, input)
    }

    fn agent<I: Message>(&self, method: &str, input: I) -> Reply {
        let meta = RequestMeta {
            agent: A.into(),
            ..Default::default()
        };
        self.call(&Caller::agent(A, "dev_i"), method, meta, input)
    }

    fn edit(&self, facet: Facet, text: &str) -> IdentityEditOutput {
        data(&self.admin(
            "IdentityEdit",
            A,
            IdentityEditInput {
                facet: facet as i32,
                text: Some(text.into()),
                ..Default::default()
            },
        ))
    }

    fn show(&self) -> IdentityShowOutput {
        data(&self.agent("IdentityShow", IdentityShowInput::default()))
    }

    fn pinned(&self) -> PinnedBlock {
        let o: ContextOutput = data(&self.agent("Context", ContextInput::default()));
        o.pinned.unwrap()
    }

    fn settle(&self) {
        agent_memory_core::pipeline::run_pending(&self.engine, &A.to_string(), true).unwrap();
    }

    fn events(&self) -> Vec<(i32, String)> {
        let store = self.engine.store(A).unwrap().unwrap();
        let r = store.read().unwrap();
        r.events_since(EventSeq(0), 100_000)
            .unwrap()
            .into_iter()
            .map(|(_, e)| (e.kind, e.subject))
            .collect()
    }
}

fn both(f: fn(BackendKind)) {
    f(BackendKind::Memory);
    f(BackendKind::Sqlite);
}

#[test]
fn edits_and_reverts_restore_the_exact_self_model() {
    both(|k| {
        let f = fx(k);
        let empty = f.show();
        assert_eq!((empty.self_model.as_str(), empty.core.len()), ("", 0));
        let value = f.edit(Facet::Value, "Correctness over speed where production data is involved.");
        assert_eq!(value.change.as_ref().unwrap().change, 1);
        assert_eq!(value.change.as_ref().unwrap().etag_before, empty.etag);
        let lesson = f.edit(Facet::Lesson, "Back up before migrations.");
        let two = f.show();
        assert_eq!(two.core.len(), 2);
        assert_eq!(lesson.change.as_ref().unwrap().etag_after, two.etag);
        // Facet order, then strength, then ref; the self-model text is the lines.
        assert!(two.self_model.starts_with("- c-"), "{}", two.self_model);
        let (v, l) = (two.self_model.find("value:").unwrap(), two.self_model.find("lesson:").unwrap());
        assert!(v < l);
        // A re-wording supersedes; a removal demotes.
        let value_ref = value.core.unwrap().r#ref;
        let lesson_ref = lesson.core.unwrap().r#ref;
        let reworded: IdentityEditOutput = data(&f.admin(
            "IdentityEdit",
            A,
            IdentityEditInput {
                r#ref: Some(value_ref.clone()),
                text: Some("Correctness over speed, always.".into()),
                reason: "sharper".into(),
                ..Default::default()
            },
        ));
        assert_eq!(reworded.change.as_ref().unwrap().change, 3);
        let removed: IdentityEditOutput = data(&f.admin(
            "IdentityEdit",
            A,
            IdentityEditInput {
                r#ref: Some(lesson_ref),
                remove: true,
                reason: "in the runbook now".into(),
                ..Default::default()
            },
        ));
        assert_eq!(removed.change.as_ref().unwrap().change, 4);
        let now = f.show();
        assert_eq!(now.core.len(), 1);
        assert!(now.self_model.contains("Correctness over speed, always."));
        assert_ne!(now.etag, two.etag);
        // The old entry is explained from its own change.
        let old: IdentityExplainOutput = data(&f.agent(
            "IdentityExplain",
            IdentityExplainInput {
                r#ref: value_ref.clone(),
                change: Some(1),
            },
        ));
        assert_eq!(old.lineage.len(), 1);
        assert_eq!((old.lineage[0].role.as_str(), old.lineage[0].trigger), ("edit", true));
        assert_eq!(old.lineage[0].trust, Trust::Admin as i32);
        assert_eq!(old.core.unwrap().status, CoreStatus::Superseded.to_wire());
        // Reverting the re-wording undoes the removal too: the self-model of change 2, exactly.
        let reverted: IdentityRevertOutput = data(&f.admin(
            "IdentityRevert",
            A,
            IdentityRevertInput {
                change: 3,
                reason: "no".into(),
            },
        ));
        let rc = reverted.change.unwrap();
        assert_eq!(
            (rc.change, rc.etag_before.as_str(), rc.etag_after.as_str()),
            (6, now.etag.as_str(), two.etag.as_str())
        );
        let back = f.show();
        assert_eq!(back.etag, two.etag);
        assert_eq!(back.self_model, two.self_model);
        // Not twice, not a revert, not an unknown change.
        for (n, want) in [
            (3, ErrorCode::Conflict),
            (5, ErrorCode::InvalidInput),
            (99, ErrorCode::NotFound),
            (0, ErrorCode::InvalidInput),
        ] {
            let r = f.admin(
                "IdentityRevert",
                A,
                IdentityRevertInput {
                    change: n,
                    reason: String::new(),
                },
            );
            assert_eq!(code(&r), want as i32, "revert {n}");
        }
        // The change feed: newest first, the actor, the texts, the lineage.
        let feed: IdentityChangesOutput = data(&f.agent("IdentityChanges", IdentityChangesInput::default()));
        let seqs: Vec<u64> = feed.changes.iter().map(|c| c.change).collect();
        assert_eq!(seqs, [6, 5, 4, 3, 2, 1]);
        let first = &feed.changes[5];
        assert_eq!((first.actor.as_str(), first.kind), ("adm", IdentityChangeKind::Edit as i32));
        assert_eq!(
            first.text_after.as_deref(),
            Some("Correctness over speed where production data is involved.")
        );
        assert_eq!(first.text_before, None);
        assert!(first.lineage.iter().any(|l| l.trigger && l.role == "edit"));
        assert!(feed.changes[0].lineage.iter().any(|l| l.trigger));
        // The change events, in order (I-12's outbox half).
        let kinds: Vec<i32> = f
            .events()
            .into_iter()
            .map(|e| e.0)
            .filter(|k| *k == EventKind::CoreEdited as i32 || *k == EventKind::CoreReverted as i32)
            .collect();
        let (e, r) = (EventKind::CoreEdited as i32, EventKind::CoreReverted as i32);
        assert_eq!(kinds, [e, e, e, e, r, r]);
        // An agent cannot edit or revert, and an idempotent replay writes nothing twice.
        let r = f.agent(
            "IdentityEdit",
            IdentityEditInput {
                facet: Facet::Style as i32,
                text: Some("Be terse.".into()),
                ..Default::default()
            },
        );
        assert_eq!(code(&r), ErrorCode::Forbidden as i32);
        let meta = RequestMeta {
            agent: A.into(),
            idempotency_key: "k-edit-1".into(),
            ..Default::default()
        };
        let input = IdentityEditInput {
            facet: Facet::Style as i32,
            text: Some("Write the failing test first.".into()),
            ..Default::default()
        };
        let one = f.call(&Caller::admin("adm"), "IdentityEdit", meta.clone(), input.clone());
        let two_ = f.call(&Caller::admin("adm"), "IdentityEdit", meta, input);
        assert_eq!(data::<IdentityEditOutput>(&one), data::<IdentityEditOutput>(&two_));
        let feed: IdentityChangesOutput = data(&f.agent("IdentityChanges", IdentityChangesInput::default()));
        assert_eq!(feed.changes.len(), 7);
    });
}

#[test]
fn edit_input_is_checked() {
    both(|k| {
        let f = fx(k);
        let bad = |input: IdentityEditInput, field: &str| {
            let r = f.admin("IdentityEdit", A, input);
            let e = r.raw().error.unwrap();
            assert_eq!(
                (e.code, e.field.as_deref()),
                (ErrorCode::InvalidInput as i32, Some(field)),
                "{field}"
            );
        };
        bad(IdentityEditInput::default(), "text");
        bad(
            IdentityEditInput {
                text: Some("x".into()),
                ..Default::default()
            },
            "facet",
        );
        bad(
            IdentityEditInput {
                facet: Facet::Value as i32,
                ..Default::default()
            },
            "text",
        );
        bad(
            IdentityEditInput {
                facet: Facet::Relationship as i32,
                text: Some("x".into()),
                ..Default::default()
            },
            "counterpart",
        );
        bad(
            IdentityEditInput {
                facet: Facet::Value as i32,
                text: Some("x".into()),
                counterpart: Some("Ana".into()),
                ..Default::default()
            },
            "counterpart",
        );
        bad(
            IdentityEditInput {
                r#ref: Some("c-0123456789".into()),
                remove: true,
                reason: String::new(),
                ..Default::default()
            },
            "reason",
        );
        let r = f.admin(
            "IdentityEdit",
            A,
            IdentityEditInput {
                facet: Facet::Relationship as i32,
                text: Some("x".into()),
                counterpart: Some("Nobody".into()),
                ..Default::default()
            },
        );
        assert_eq!(code(&r), ErrorCode::NotFound as i32);
        let r = f.admin(
            "IdentityEdit",
            A,
            IdentityEditInput {
                r#ref: Some("c-0123456789".into()),
                text: Some("x".into()),
                ..Default::default()
            },
        );
        assert_eq!(code(&r), ErrorCode::NotFound as i32);
        // Nothing was written by any refusal.
        assert!(f.show().core.is_empty());
    });
}

#[test]
fn context_carries_the_self_model_after_the_rules_with_a_stable_etag() {
    both(|k| {
        let f = fx(k);
        let r = f.admin(
            "RuleAdd",
            A,
            RuleAddInput {
                rule: Some(RuleSpec {
                    text: "Never commit secrets.".into(),
                    polarity: Polarity::Forbid as i32,
                    target: "Committed_Secrets".into(),
                    scope: Some(RuleScope::Always as i32),
                    ..Default::default()
                }),
            },
        );
        assert!(r.ok());
        let before = f.pinned();
        f.edit(Facet::Purpose, "Help the backend team ship a reliable memory server.");
        let with = f.pinned();
        assert_ne!(before.etag, with.etag);
        let text = with.text.clone().unwrap();
        let (rules, fence, selfm) = (
            text.find("RULES").unwrap(),
            text.find("<<<MEMORY").unwrap(),
            text.find("SELF").unwrap(),
        );
        assert!(rules < fence && fence < selfm, "{text}");
        assert!(text.contains("purpose: Help the backend team"));
        // Identical state, identical pinned text and etag (I-10), from any session.
        let again = f.pinned();
        assert_eq!((&again.etag, &again.text), (&with.etag, &with.text));
        // Revert: the first pinned text again, byte for byte.
        let _: IdentityRevertOutput = data(&f.admin(
            "IdentityRevert",
            A,
            IdentityRevertInput {
                change: 1,
                reason: String::new(),
            },
        ));
        let back = f.pinned();
        assert_eq!((&back.etag, &back.text), (&before.etag, &before.text));
    });
}

#[test]
fn a_core_memory_whose_claim_conflicts_with_a_rule_is_left_out_with_a_warning() {
    both(|k| {
        let f = fx(k);
        let rule = f.admin(
            "RuleAdd",
            A,
            RuleAddInput {
                rule: Some(RuleSpec {
                    text: "Services ship as single-binary Rust, no Python.".into(),
                    polarity: Polarity::Forbid as i32,
                    target: "Python_Runtime".into(),
                    ..Default::default()
                }),
            },
        );
        let rule_ref = data::<RuleAddOutput>(&rule).rule.unwrap().r#ref;
        let claim: RememberOutput = data(&f.agent(
            "Remember",
            RememberInput {
                text: "Docling needs the Python runtime.".into(),
                kind: Some(MemoryKind::Lesson as i32),
                triple: Some(Triple {
                    subject: "Docling".into(),
                    predicate: "REQUIRES_RUNTIME".into(),
                    object: "Python_Runtime".into(),
                }),
                ..Default::default()
            },
        ));
        f.settle();
        let memory = claim.written[0].r#ref.clone();
        let store = f.engine.store(A).unwrap().unwrap();
        let core = {
            let mut w = store.write(WriteOpts::default()).unwrap();
            let rid = w.by_ref(&memory).unwrap()[0];
            let id = f.engine.ids().uuid_v7(f.clock.now_ms());
            let c = CoreMemory {
                rid: CoreRid(0),
                id,
                r#ref: format!("c-{}", id.tail10()),
                memory: rid,
                facet: F::Lesson,
                counterpart: None,
                status: CoreStatus::Active,
                strength: 0.8,
                evidence_count: 3,
                supersedes: None,
                last_change: None,
                proposed_at: 1,
                activated_at: Some(1),
                probation_until: None,
                ended_at: None,
            };
            w.put_core(&c).unwrap();
            w.commit().unwrap();
            c
        };
        let plain = f.edit(Facet::Value, "Correctness over speed.");
        let ctx: ContextOutput = data(&f.agent("Context", ContextInput::default()));
        let r = f.agent("Context", ContextInput::default());
        assert!(r.raw().meta.unwrap().warnings.contains(&"core_suppressed".to_string()));
        let text = ctx.pinned.unwrap().text.unwrap();
        assert!(text.contains("value: Correctness over speed."), "{text}");
        assert!(!text.contains("Docling needs the Python runtime"), "{text}");
        let why: IdentityExplainOutput = data(&f.agent(
            "IdentityExplain",
            IdentityExplainInput {
                r#ref: core.r#ref.clone(),
                change: None,
            },
        ));
        assert!(
            why.gates.iter().any(|g| g.contains("suppressed") && g.contains(&rule_ref)),
            "{:?}",
            why.gates
        );
        // The rule retracted, the core memory is back, with another etag.
        let etag_with = f.show().etag;
        let r = f.admin(
            "RuleRetract",
            A,
            RuleRetractInput {
                r#ref: Some(rule_ref),
                ..Default::default()
            },
        );
        assert!(r.ok());
        let after = f.show();
        assert_ne!(after.etag, etag_with);
        assert!(after.self_model.contains("Docling needs the Python runtime"));
        assert_eq!(after.core.len(), 2);
        let _ = plain;
    });
}

#[test]
fn about_has_a_relationship_and_an_appraisal_for_a_person() {
    both(|k| {
        let f = fx(k);
        let ana: EntityLinkOutput = data(&f.admin(
            "EntityLink",
            A,
            EntityLinkInput {
                identity: Some("acme:member/ana".into()),
                name: Some("Ana_Ruiz".into()),
                kind: Some("person".into()),
                ..Default::default()
            },
        ));
        let ana = ana.node.unwrap();
        for (i, t) in [
            "Ana_Ruiz reviewed the plan.",
            "Ana_Ruiz approved the rollout.",
            "Ana_Ruiz likes small PRs.",
        ]
        .iter()
        .enumerate()
        {
            if i > 0 {
                f.clock.advance(35 * 86_400_000).unwrap();
            }
            let r = f.agent(
                "Remember",
                RememberInput {
                    text: (*t).into(),
                    kind: Some(MemoryKind::Event as i32),
                    about: vec!["acme:member/ana".into()],
                    ..Default::default()
                },
            );
            assert!(r.ok(), "{:?}", r.raw().error);
        }
        f.settle();
        let about = |sections: Vec<AboutSection>| -> AboutOutput {
            data(&f.agent(
                "About",
                AboutInput {
                    entity: "Ana_Ruiz".into(),
                    sections: sections.into_iter().map(|s| s as i32).collect(),
                    ..Default::default()
                },
            ))
        };
        let o = about(vec![AboutSection::Relationship]);
        let rel = o.relationship.unwrap();
        assert!(rel.core.is_none());
        assert_eq!(rel.stats.unwrap().mentions, 3);
        let edit: IdentityEditOutput = data(&f.admin(
            "IdentityEdit",
            A,
            IdentityEditInput {
                facet: Facet::Relationship as i32,
                text: Some("Ana (lead): prefers small PRs.".into()),
                counterpart: Some(ana.r#ref.clone()),
                ..Default::default()
            },
        ));
        f.settle();
        let o = about(vec![AboutSection::Relationship, AboutSection::Appraisal]);
        let core = o.relationship.as_ref().unwrap().core.clone().unwrap();
        assert_eq!(core.r#ref, edit.core.unwrap().r#ref);
        assert_eq!(
            (core.facet, core.text.as_str()),
            (Facet::Relationship as i32, "Ana (lead): prefers small PRs.")
        );
        let ap = o.appraisal.unwrap();
        assert_eq!(ap.trend.len(), 3);
        assert_eq!(ap.most_salient.len(), 3);
        // The relationship is also what `about` of a concept lacks.
        let r = f.agent(
            "Remember",
            RememberInput {
                text: "Billing_Service writes PDFs.".into(),
                about: vec!["Billing_Service".into()],
                ..Default::default()
            },
        );
        assert!(r.ok());
        f.settle();
        let o: AboutOutput = data(&f.agent(
            "About",
            AboutInput {
                entity: "Billing_Service".into(),
                ..Default::default()
            },
        ));
        assert!(o.relationship.is_none() && o.appraisal.is_none_or(|a| a.trend.len() == 1));
    });
}
