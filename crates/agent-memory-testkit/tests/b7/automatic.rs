use agent_memory_core::storage::{LinkType, LinkWrite, WriteOpts};

use super::*;

#[test]
fn automatic_recall_hides_personal_sources_at_the_forget_commit() {
    both(|kind| {
        let f = fx(kind, &[A]);
        f.populate(A);
        let meta = RequestMeta {
            agent: A.into(),
            session: Some(Session {
                id: "archive".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let raw_text = "The violet notebook is kept in the attic.";
        let derived_text = "The attic houses the violet notebook.";
        let summary_text = "The violet notebook is in the upstairs archive.";
        let control = "The violet notebook catalog is public.";
        let remember = |text: &str| {
            let result: RememberOutput = data(&f.call(
                &Caller::agent(A, "dev"),
                "Remember",
                meta.clone(),
                RememberInput {
                    kind: Some(MemoryKind::Fact as i32),
                    text: text.into(),
                    ..Default::default()
                },
            ));
            result.written[0].r#ref.clone()
        };
        let raw = remember(raw_text);
        let derived = remember(derived_text);
        let summary = remember(summary_text);
        let safe = remember(control);
        let episode: CaptureOutput = data(&f.call(
            &Caller::admin("adm"),
            "Capture",
            meta,
            CaptureInput {
                events: vec![CaptureEvent {
                    at: None,
                    event: Some(capture_event::Event::Episode(EpisodeEvent {
                        messages: vec![
                            CapturedMessage {
                                role: "user".into(),
                                text: raw_text.into(),
                                author: Some(Author {
                                    identity: Some("github:anaruiz".into()),
                                    name: "Ana Ruiz".into(),
                                    kind: "person".into(),
                                }),
                                ..Default::default()
                            },
                            CapturedMessage {
                                role: "user".into(),
                                text: control.into(),
                                ..Default::default()
                            },
                        ],
                    })),
                }],
                ..Default::default()
            },
        ));
        let episode = episode.accepted[0].episode.as_deref().unwrap();
        f.settle(A);
        let store = f.engine.store(A).unwrap().unwrap();
        let mut txn = store.write(WriteOpts::default()).unwrap();
        let episode_rid = txn.episodes_by_ref(episode).unwrap()[0];
        let derived_rid = txn.by_ref(&derived).unwrap()[0];
        let summary_rid = txn.by_ref(&summary).unwrap()[0];
        txn.put_evidence(derived_rid, episode_rid, &[0]).unwrap();
        txn.put_links(&[LinkWrite {
            from: summary_rid,
            kind: LinkType::DerivedFrom,
            to: derived_rid,
            weight: 1.0,
            created_at: T0,
        }])
        .unwrap();
        txn.commit().unwrap();

        let recall = |as_of, known_at_revision| -> RecallOutput {
            data(&f.agent(
                A,
                "Recall",
                RecallInput {
                    query: Some("violet notebook".into()),
                    as_of,
                    known_at_revision,
                    k: Some(20),
                    max_tokens: Some(1_600),
                    ..Default::default()
                },
            ))
        };
        let before = recall(None, None);
        assert!(before.memories.iter().any(|m| m.r#ref == raw));
        assert!(before.memories.iter().any(|m| m.r#ref == derived));
        assert!(before.memories.iter().any(|m| m.r#ref == summary));
        assert!(before.evidence.iter().any(|m| m.episode == episode && m.seq == 0));
        let revision = before.knowledge_revision.expect("recall snapshot revision");
        assert_eq!(people(&f.forget(A, "github:anaruiz"))[0].state, "queued");
        let check = |phase: &str, out: RecallOutput| {
            assert!(out
                .memories
                .iter()
                .all(|m| m.r#ref != raw && m.r#ref != derived && m.r#ref != summary));
            assert!(out.memories.iter().any(|m| m.r#ref == safe));
            assert!(out.evidence.iter().all(|m| m.episode != episode || m.seq != 0));
            assert!(out.evidence.iter().any(|m| m.episode == episode && m.seq == 1), "{phase}: {out:?}");
            assert!(!out.text.contains(raw_text) && !out.text.contains(derived_text) && !out.text.contains(summary_text));
        };
        check("pending current", recall(None, None));
        check(
            "pending historical",
            recall(Some(agent_memory_core::proto::time::ms_timestamp(T0)), Some(revision)),
        );
        f.settle(A);
        check("completed current", recall(None, None));
        check(
            "completed historical",
            recall(Some(agent_memory_core::proto::time::ms_timestamp(T0)), Some(revision)),
        );
    });
}

#[test]
fn context_revalidates_the_pinned_block_after_a_person_forget() {
    both(|kind| {
        let f = fx(kind, &[A]);
        f.populate(A);
        let private = "owns the billing review";
        let add_rule = |target: &str, text: &str| {
            let reply = f.admin(
                "RuleAdd",
                A,
                RuleAddInput {
                    rule: Some(RuleSpec {
                        target: target.into(),
                        text: text.into(),
                        polarity: Polarity::Require as i32,
                        scope: Some(RuleScope::Always as i32),
                        ..Default::default()
                    }),
                },
            );
            assert!(reply.ok(), "{:?}", reply.raw().error);
        };
        let private_rule = "A second reviewer should confirm the handoff.";
        let public_rule = "Run the billing regression suite before deploy.";
        add_rule("Ana Ruiz", private_rule);
        add_rule("Billing_Service", public_rule);
        let ctx = |tag| -> ContextOutput {
            data(&f.agent(
                A,
                "Context",
                ContextInput {
                    if_etag: tag,
                    touched: Some(Touched {
                        entities: vec!["github:anaruiz".into()],
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            ))
        };
        let before = ctx(None);
        let pinned = before.pinned.unwrap();
        assert!(pinned.text.unwrap().contains(private));
        assert!(pinned.rules.iter().any(|r| r.text == private_rule));
        assert!(before.reminders.unwrap().contains("Ping Ana Ruiz before the deploy."));
        assert_eq!(people(&f.forget(A, "github:anaruiz"))[0].state, "queued");
        let check = |out: ContextOutput| {
            let pinned = out.pinned.unwrap();
            assert!(!pinned.unchanged);
            assert!(!pinned.text.unwrap().contains(private));
            assert!(pinned.rules.iter().any(|r| r.text == public_rule));
            assert!(pinned.rules.iter().all(|r| r.text != private_rule));
            assert!(out.reminders.is_none());
        };
        check(ctx(Some(pinned.etag.clone())));
        f.settle(A);
        check(ctx(Some(pinned.etag)));
    });
}
