//! T1 (round 27): one persistent agent, many threads, one memory. Through the engine on both
//! backends: thread fields on sessions and their provenance (`get --trace`, `get --sessions`,
//! `list --session`), the shared bank across threads (T1-A4), fork-aware capture (T1-A2),
//! injected text never extracted (T1-A3), reading an episode around a message (T1-A5), notes
//! copied on fork and the THREAD line of `context`.
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::proto::v1::*;
use agent_memory_core::storage::Store;
use agent_memory_core::{Caller, Engine, EngineConfig, Reply};
use agent_memory_testkit::BackendKind;
use prost::Message;

const A: &str = "agt_t1";
const T0: i64 = 1_796_256_000_000;
const LINK: &str = "agentic-org://conv/c1/thread/m42";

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

struct Fx {
    engine: Engine,
    _clock: Arc<VirtualClock>,
    _inst: agent_memory_testkit::backends::Instance,
}

fn fx(kind: BackendKind, cfg: EngineConfig) -> Fx {
    let inst = kind.make().unwrap();
    let clock = Arc::new(VirtualClock::new(T0));
    let engine = Engine::open(cfg, inst.backend.clone(), clock.clone(), Arc::new(SeqIds::new(4)));
    let f = Fx {
        engine,
        _clock: clock,
        _inst: inst,
    };
    let meta = RequestMeta::default();
    let r = f.engine.handle(
        &Caller::admin("adm"),
        "AgentCreate",
        &request(
            meta,
            AgentCreateInput {
                agent_id: Some(A.into()),
                display_name: "t1".into(),
                ..Default::default()
            },
        ),
    );
    assert!(r.ok(), "{:?}", r.raw().error);
    f
}

fn both(f: fn(BackendKind)) {
    f(BackendKind::Memory);
    f(BackendKind::Sqlite);
}

fn main_session() -> Session {
    Session {
        id: "main".into(),
        kind: Some("main".into()),
        title: Some("Orchestrator".into()),
        ..Default::default()
    }
}

fn thread(id: &str, title: &str) -> Session {
    Session {
        id: id.into(),
        kind: Some("thread".into()),
        title: Some(title.into()),
        link: Some(LINK.into()),
        fork_of: Some(ForkPoint {
            session: "main".into(),
            episode: None,
            seq: None,
        }),
        ..Default::default()
    }
}

fn user(text: &str) -> CapturedMessage {
    CapturedMessage {
        role: "user".into(),
        text: text.into(),
        ..Default::default()
    }
}

fn assistant(text: &str) -> CapturedMessage {
    CapturedMessage {
        role: "assistant".into(),
        text: text.into(),
        ..Default::default()
    }
}

fn episode(messages: Vec<CapturedMessage>) -> CaptureEvent {
    CaptureEvent {
        at: None,
        event: Some(capture_event::Event::Episode(EpisodeEvent { messages })),
    }
}

/// A conversation of `n` turns, distinct text per turn.
fn conversation(tag: &str, n: usize) -> Vec<CapturedMessage> {
    (0..n)
        .map(|i| {
            if i % 2 == 0 {
                user(&format!("{tag} question {i} about the billing service"))
            } else {
                assistant(&format!("{tag} answer {i}: the retry budget is part of it"))
            }
        })
        .collect()
}

impl Fx {
    fn call<I: Message>(&self, method: &str, session: Option<Session>, input: I) -> Reply {
        let meta = RequestMeta {
            agent: A.into(),
            session,
            ..Default::default()
        };
        self.engine.handle(&Caller::agent(A, "dev_t1"), method, &request(meta, input))
    }

    fn remember(&self, session: Session, text: &str) -> String {
        let r: RememberOutput = data(&self.call(
            "Remember",
            Some(session),
            RememberInput {
                text: text.into(),
                ..Default::default()
            },
        ));
        r.written[0].r#ref.clone()
    }

    fn capture(&self, session: Session, messages: Vec<CapturedMessage>) -> CaptureAccepted {
        let r: CaptureOutput = data(&self.call(
            "Capture",
            Some(session),
            CaptureInput {
                events: vec![episode(messages)],
                hook: None,
            },
        ));
        r.accepted[0].clone()
    }

    fn get(&self, input: GetInput) -> (GetOutput, ()) {
        (data(&self.call("Get", None, input)), ())
    }

    fn text<I: Message>(&self, method: &str, session: Option<Session>, input: I) -> String {
        let meta = RequestMeta {
            agent: A.into(),
            session,
            render: Some(Render::Text as i32),
            ..Default::default()
        };
        let r = self.engine.handle(&Caller::agent(A, "dev_t1"), method, &request(meta, input));
        assert!(r.ok(), "{:?}", r.raw().error);
        r.rendered.clone().unwrap_or_default()
    }

    fn store(&self) -> Arc<dyn Store> {
        self.engine.store(A).unwrap().unwrap()
    }
}

#[test]
fn a_memory_saved_in_a_thread_names_its_thread_and_link() {
    both(|k| {
        let f = fx(k, EngineConfig::default());
        f.remember(main_session(), "The orchestrator owns the billing roadmap for this quarter");
        let r = f.remember(
            thread("t-billing", "Billing retry"),
            "Billing retries back off for 30 seconds after a 503",
        );
        let (out, _) = f.get(GetInput {
            refs: vec![r.clone()],
            trace: true,
            ..Default::default()
        });
        assert_eq!(out.memories[0].session.as_deref(), Some("t-billing"), "{k:?}");
        let s = &out.sessions[0];
        assert_eq!(s.id, "t-billing");
        assert_eq!(s.kind.as_deref(), Some("thread"));
        assert_eq!(s.title.as_deref(), Some("Billing retry"));
        assert_eq!(s.link.as_deref(), Some(LINK));
        assert_eq!(s.fork_of.as_ref().map(|f| f.session.as_str()), Some("main"));
        assert_eq!(s.memories, 1);
        // The rendered answer names the thread and its link, outside the memory text.
        let text = f.text(
            "Get",
            None,
            GetInput {
                refs: vec![r.clone()],
                trace: true,
                ..Default::default()
            },
        );
        assert!(text.contains("thread 'Billing retry'"), "{text}");
        assert!(text.contains(LINK), "{text}");
        // `get --sessions` describes a session without a memory ref.
        let (out, _) = f.get(GetInput {
            sessions: vec!["main".into(), "nope".into()],
            ..Default::default()
        });
        assert_eq!(out.sessions.len(), 1);
        assert_eq!(out.sessions[0].title.as_deref(), Some("Orchestrator"));
        assert_eq!(out.sessions[0].fork_of, None);
    });
}

#[test]
fn one_bank_for_all_threads_and_list_by_thread() {
    both(|k| {
        let f = fx(k, EngineConfig::default());
        f.remember(main_session(), "Ana leads the payments team since October");
        let r = f.remember(thread("t-1", "Deploy freeze"), "Deploys to billing are frozen on Fridays");
        // T1-A4: the main conversation recalls what the thread remembered, on the next recall.
        let rec: RecallOutput = data(&f.call(
            "Recall",
            Some(main_session()),
            RecallInput {
                query: Some("are billing deploys frozen on Fridays".into()),
                ..Default::default()
            },
        ));
        assert!(rec.memories.iter().any(|m| m.r#ref == r), "{k:?}: {:?}", rec.memories);
        // What did I learn in that thread.
        let l: ListOutput = data(&f.call(
            "List",
            None,
            ListInput {
                session: Some("t-1".into()),
                ..Default::default()
            },
        ));
        assert_eq!(l.memories.iter().map(|m| m.r#ref.clone()).collect::<Vec<_>>(), vec![r]);
        let c: ListOutput = data(&f.call(
            "List",
            None,
            ListInput {
                mode: Some(ListMode::Count as i32),
                group_by: Some("session".into()),
                ..Default::default()
            },
        ));
        let mut g: Vec<(String, u64)> = c.groups.iter().map(|g| (g.key.clone(), g.count)).collect();
        g.sort();
        assert_eq!(g, vec![("main".to_string(), 1), ("t-1".to_string(), 1)]);
    });
}

#[test]
fn a_session_keeps_its_thread_fields_and_its_fork_point() {
    both(|k| {
        let f = fx(k, EngineConfig::default());
        f.remember(main_session(), "The main conversation exists before the fork");
        f.remember(thread("t-2", "First title"), "A first memory written in the second thread");
        // A later call that names only the id keeps title, link and fork point; a new title wins;
        // the fork point never moves.
        let bare = Session {
            id: "t-2".into(),
            title: Some("Renamed".into()),
            fork_of: Some(ForkPoint {
                session: "elsewhere".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        f.remember(bare, "A second memory written in the second thread");
        let (out, _) = f.get(GetInput {
            sessions: vec!["t-2".into()],
            ..Default::default()
        });
        let s = &out.sessions[0];
        assert_eq!(s.title.as_deref(), Some("Renamed"), "{k:?}");
        assert_eq!(s.link.as_deref(), Some(LINK));
        assert_eq!(s.kind.as_deref(), Some("thread"));
        assert_eq!(s.fork_of.as_ref().map(|f| f.session.as_str()), Some("main"));
        assert_eq!(s.memories, 2);
        // Bad thread fields are refused before anything is written.
        let r = f.call(
            "Remember",
            Some(Session {
                id: "t-3".into(),
                kind: Some("forum".into()),
                ..Default::default()
            }),
            RememberInput {
                text: "never written because the kind is unknown".into(),
                ..Default::default()
            },
        );
        assert!(!r.ok());
        assert_eq!(r.raw().error.unwrap().field.as_deref(), Some("meta.session.kind"));
    });
}

#[test]
fn a_fork_does_not_capture_the_context_it_copied() {
    both(|k| {
        let f = fx(k, EngineConfig::default());
        // T1-A2: the parent's conversation, then a fork that copies it and adds its own turns.
        let parent = conversation("main", 40);
        let a = f.capture(main_session(), parent.clone());
        assert_eq!(a.inherited, 0);
        let mut forked = parent.clone();
        forked.extend(conversation("thread", 6));
        let b = f.capture(thread("t-fork", "Fork"), forked.clone());
        assert_eq!(b.inherited, 40, "{k:?}");
        let ep = b.episode.clone().expect("the thread's own turns are an episode");
        let (out, _) = f.get(GetInput {
            refs: vec![ep],
            ..Default::default()
        });
        let e = &out.episodes[0];
        assert_eq!(e.total_messages, 6);
        assert_eq!(e.messages[0].seq, 0);
        assert!(e.messages[0].text.starts_with("thread question 0"), "{:?}", e.messages[0]);
        // The same transcript sent again from its start adds nothing.
        forked.push(user("thread follow-up about the 503 handling"));
        let c = f.capture(thread("t-fork", "Fork"), forked);
        assert_eq!(c.inherited, 46);
        let (out, _) = f.get(GetInput {
            refs: vec![c.episode.unwrap()],
            ..Default::default()
        });
        assert_eq!(out.episodes[0].total_messages, 1);
        // Everything inherited: no episode at all.
        let d = f.capture(thread("t-fork", "Fork"), parent.clone());
        assert_eq!((d.inherited, d.episode), (40, None));
        // A session that is not a fork keeps repeated text (only forks copy a conversation).
        let e2 = f.capture(main_session(), parent);
        assert_eq!(e2.inherited, 0);
        assert!(e2.episode.is_some());
        // A message that repeats an earlier one after the fork's own first message is kept.
        let g = f.capture(
            thread("t-fork", "Fork"),
            vec![
                user("a brand new question about invoices"),
                assistant("main answer 1: the retry budget is part of it"),
            ],
        );
        assert_eq!(g.inherited, 0);
    });
}

#[test]
fn an_episode_is_read_around_a_message() {
    both(|k| {
        let f = fx(k, EngineConfig::default());
        let a = f.capture(main_session(), conversation("long", 30));
        let ep = a.episode.unwrap();
        // T1-A5: the messages around seq 12, three on each side by default.
        let (out, _) = f.get(GetInput {
            refs: vec![ep.clone()],
            around: Some(12),
            ..Default::default()
        });
        let e = &out.episodes[0];
        assert_eq!(e.total_messages, 30, "{k:?}");
        assert_eq!(e.messages.iter().map(|m| m.seq).collect::<Vec<_>>(), (9..=15).collect::<Vec<_>>());
        assert_eq!(e.session.as_deref(), Some("main"));
        let (out, _) = f.get(GetInput {
            refs: vec![ep.clone()],
            around: Some(0),
            window: Some(1),
            ..Default::default()
        });
        assert_eq!(out.episodes[0].messages.len(), 2);
        // Without around: the whole episode.
        let (out, _) = f.get(GetInput {
            refs: vec![ep.clone()],
            ..Default::default()
        });
        assert_eq!(out.episodes[0].messages.len(), 30);
        // around reads episodes only, and the window is bounded.
        let bad = f.call(
            "Get",
            None,
            GetInput {
                refs: vec!["m-0123456789".into()],
                around: Some(1),
                ..Default::default()
            },
        );
        assert_eq!(bad.raw().error.unwrap().field.as_deref(), Some("around"));
        let bad = f.call(
            "Get",
            None,
            GetInput {
                refs: vec![ep],
                around: Some(1),
                window: Some(500),
                ..Default::default()
            },
        );
        assert_eq!(bad.raw().error.unwrap().field.as_deref(), Some("window"));
    });
}

#[test]
fn injected_text_is_stored_but_never_extracted() {
    both(|k| {
        let f = fx(
            k,
            EngineConfig {
                extract_jobs: true,
                ..Default::default()
            },
        );
        let carry = CapturedMessage {
            role: "user".into(),
            text: "# Your previous conversation\nThe team decided to drop Postgres for SQLite.".into(),
            injected: Some(true),
            ..Default::default()
        };
        let a = f.capture(main_session(), vec![carry, user("let us start on the invoice export today")]);
        let ep = a.episode.unwrap();
        let (out, _) = f.get(GetInput {
            refs: vec![ep.clone()],
            ..Default::default()
        });
        assert!(out.episodes[0].messages[0].injected, "{k:?}");
        assert!(!out.episodes[0].messages[1].injected);
        // T1-A3: the extraction input leaves the injected message out.
        let store = f.store();
        let txn = store.read().unwrap();
        let rid = txn.episodes_by_ref(&ep).unwrap()[0];
        let built = agent_memory_core::ingest::input::build(&*txn, rid, &EngineConfig::default(), T0)
            .unwrap()
            .unwrap();
        let json = built.input.to_string();
        assert!(!json.contains("drop Postgres"), "{json}");
        assert!(json.contains("invoice export"), "{json}");
        drop(txn);
        // Only injected text: no extraction job is queued for it.
        let only = CapturedMessage {
            role: "user".into(),
            text: "# Your previous conversation\nsummary only".into(),
            injected: Some(true),
            ..Default::default()
        };
        let b = f.capture(main_session(), vec![only]);
        let txn = store.read().unwrap();
        let rid = txn.episodes_by_ref(&b.episode.unwrap()).unwrap()[0];
        let (e, _) = txn.episode(rid).unwrap().unwrap();
        assert_eq!(e.state, agent_memory_core::storage::EpisodeState::Queued);
    });
}

#[test]
fn a_fork_starts_with_its_parents_notes_and_knows_it_is_a_thread() {
    both(|k| {
        let f = fx(k, EngineConfig::default());
        let r = f.call(
            "NoteSet",
            Some(main_session()),
            NoteSetInput {
                scope: Some(NoteScope::Session as i32),
                section: "objective".into(),
                text: "ship the invoice export".into(),
                if_etag: None,
            },
        );
        assert!(r.ok(), "{:?}", r.raw().error);
        assert!(f
            .call(
                "NoteCommit",
                Some(main_session()),
                NoteCommitInput {
                    scope: Some(NoteScope::Session as i32)
                }
            )
            .ok());
        // The fork's first write copies the parent's session notes.
        f.remember(thread("t-notes", "Invoice export"), "The export runs nightly at two in the morning");
        let n: NoteGetOutput = data(&f.call(
            "NoteGet",
            Some(thread("t-notes", "Invoice export")),
            NoteGetInput {
                scope: Some(NoteScope::Session as i32),
                section: None,
            },
        ));
        assert_eq!(n.notes.len(), 1, "{k:?}");
        assert_eq!(n.notes[0].committed, "ship the invoice export");
        // context: the THREAD line names the thread and its parent, outside the pinned text.
        let c: ContextOutput = data(&f.call("Context", Some(thread("t-notes", "Invoice export")), ContextInput::default()));
        let t = c.thread.expect("a thread line");
        assert!(t.contains("thread 'Invoice export'"), "{t}");
        assert!(t.contains("forked from main 'Orchestrator'"), "{t}");
        let main: ContextOutput = data(&f.call("Context", Some(main_session()), ContextInput::default()));
        assert_eq!(main.thread, None);
        assert_eq!(main.pinned.unwrap().etag, c.pinned.unwrap().etag);
    });
}

#[test]
fn trace_goes_from_a_memory_to_the_messages_and_thread_it_came_from() {
    both(|k| {
        let f = fx(k, EngineConfig::default());
        f.remember(main_session(), "The main conversation exists before the fork");
        let t = thread("t-trace", "Retry design");
        let ep = f.capture(t.clone(), conversation("design", 20)).episode.unwrap();
        let r = f.remember(t, "Retries use jittered exponential backoff capped at 30 seconds");
        // Extraction would cite message 9 of the episode as this memory's evidence.
        let store = f.store();
        {
            let txn = store.read().unwrap();
            let mem = txn.by_ref(&r).unwrap()[0];
            let e = txn.episodes_by_ref(&ep).unwrap()[0];
            drop(txn);
            let mut w = store.write(agent_memory_core::storage::WriteOpts::default()).unwrap();
            w.put_evidence(mem, e, &[9]).unwrap();
            w.commit().unwrap();
        }
        let (out, _) = f.get(GetInput {
            refs: vec![r.clone()],
            trace: true,
            ..Default::default()
        });
        let m = &out.memories[0];
        assert_eq!(m.evidence.len(), 1, "{k:?}");
        assert_eq!((m.evidence[0].episode.as_str(), m.evidence[0].seq), (ep.as_str(), 9));
        // The evidence message with two messages on each side, and the thread to reopen.
        let e = &out.episodes[0];
        assert_eq!(e.r#ref, ep);
        assert_eq!(e.messages.iter().map(|m| m.seq).collect::<Vec<_>>(), vec![7, 8, 9, 10, 11]);
        assert_eq!(e.total_messages, 20);
        assert_eq!(out.sessions.len(), 1);
        assert_eq!(out.sessions[0].link.as_deref(), Some(LINK));
        let text = f.text(
            "Get",
            None,
            GetInput {
                refs: vec![r],
                trace: true,
                ..Default::default()
            },
        );
        assert!(text.contains(&format!("* {ep} #9")), "{text}");
        assert!(text.contains("thread 'Retry design'"), "{text}");
    });
}

#[test]
fn recall_names_the_thread_a_memory_came_from() {
    both(|k| {
        let f = fx(k, EngineConfig::default());
        f.remember(main_session(), "Ana leads the payments team since October");
        f.remember(thread("t-1", "Deploy freeze"), "Deploys to billing are frozen on Fridays");
        f.remember(
            Session {
                id: "plain".into(),
                ..Default::default()
            },
            "Billing deploys need two reviewers",
        );
        let q = || RecallInput {
            query: Some("billing deploys".into()),
            ..Default::default()
        };
        // T1-A6: from the main conversation, the thread's memory names its thread; a session with
        // no thread fields adds nothing.
        let t = f.text("Recall", Some(main_session()), q());
        let line = t
            .lines()
            .find(|l| l.contains("frozen on Fridays"))
            .unwrap_or_else(|| panic!("{k:?}: {t}"));
        assert!(line.contains("(from thread 'Deploy freeze')"), "{k:?}: {line}");
        let line = t
            .lines()
            .find(|l| l.contains("two reviewers"))
            .unwrap_or_else(|| panic!("{k:?}: {t}"));
        assert!(!line.contains("(from"), "{k:?}: {line}");
        // Inside the thread itself, its own memory needs no tag.
        let t = f.text("Recall", Some(thread("t-1", "Deploy freeze")), q());
        assert!(!t.contains("(from thread 'Deploy freeze')"), "{k:?}: {t}");
        // Off by config: the text is exactly as before.
        let mut cfg = EngineConfig::default();
        cfg.recall.source_tag = false;
        let g = fx(k, cfg);
        g.remember(thread("t-1", "Deploy freeze"), "Deploys to billing are frozen on Fridays");
        let t = g.text("Recall", Some(main_session()), q());
        assert!(!t.contains("(from"), "{k:?}: {t}");
    });
}
