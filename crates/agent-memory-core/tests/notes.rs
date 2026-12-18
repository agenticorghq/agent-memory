//! P1a A9 through the engine: notes with per-session deltas (concurrent sessions, conflicts),
//! `context`'s pinned NOTES and etag (I-10), and REMINDERS from watchpoints in `context`,
//! `recall` and `about`.
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::proto::v1::*;
use agent_memory_core::{Caller, Engine, EngineConfig, Reply};
use agent_memory_store_memory::MemoryBackend;
use prost::Message;

const A: &str = "agt_n";

fn request<I: Message>(meta: RequestMeta, input: I) -> Vec<u8> {
    let mut b = Vec::new();
    prost::encoding::message::encode(1, &meta, &mut b);
    prost::encoding::message::encode(2, &input, &mut b);
    b
}

struct Fx {
    engine: Engine,
}

fn data<O: Message + Default>(r: &Reply) -> O {
    assert!(r.ok(), "{:?}", r.raw().error);
    O::decode(r.raw().data.unwrap_or_default().as_slice()).unwrap()
}

fn fx() -> Fx {
    let engine = Engine::open(
        EngineConfig {
            notes_max_tokens: 40,
            ..Default::default()
        },
        Arc::new(MemoryBackend::new()),
        Arc::new(VirtualClock::new(1_772_355_600_000)),
        Arc::new(SeqIds::new(5)),
    );
    let f = Fx { engine };
    let r = f.engine.handle(
        &Caller::admin("adm"),
        "AgentCreate",
        &request(
            RequestMeta::default(),
            AgentCreateInput {
                agent_id: Some(A.into()),
                display_name: "n".into(),
                ..Default::default()
            },
        ),
    );
    assert!(r.ok());
    f
}

impl Fx {
    fn call<I: Message>(&self, session: &str, method: &str, input: I) -> Reply {
        let meta = RequestMeta {
            agent: A.into(),
            render: Some(Render::Text as i32),
            session: Some(Session {
                id: session.into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        self.engine.handle(&Caller::agent(A, "dev_n"), method, &request(meta, input))
    }

    fn append(&self, session: &str, section: &str, text: &str) -> Reply {
        self.call(
            session,
            "NoteAppend",
            NoteAppendInput {
                scope: Some(NoteScope::Agent as i32),
                section: section.into(),
                text: text.into(),
            },
        )
    }

    fn commit(&self, session: &str) -> NoteCommitOutput {
        data(&self.call(session, "NoteCommit", NoteCommitInput { scope: None }))
    }

    fn get(&self, session: &str) -> Vec<Note> {
        let o: NoteGetOutput = data(&self.call(session, "NoteGet", NoteGetInput::default()));
        o.notes
    }

    fn context(&self, session: &str, input: ContextInput) -> (ContextOutput, String) {
        let r = self.call(session, "Context", input);
        let text = r.raw().data.map(|_| ()).map(|_| String::new()).unwrap_or_default();
        (data(&r), text)
    }
}

#[test]
fn concurrent_sessions_stage_apart_and_commit_their_own() {
    let f = fx();
    assert!(f.append("s1", "plan", "step one").ok());
    assert!(f.append("s2", "plan", "step two").ok());
    // Each sees its own staged text; neither sees the other's.
    let n1 = f.get("s1");
    assert_eq!(n1.len(), 1);
    assert_eq!((n1[0].committed.as_str(), n1[0].staged.as_deref()), ("", Some("step one")));
    assert_eq!(f.get("s2")[0].staged.as_deref(), Some("step two"));
    // s1 commits: s2's delta stays staged and is not applied.
    let c = f.commit("s1");
    assert_eq!((c.sections, c.conflicts.len()), (1, 0));
    let n2 = f.get("s2");
    assert_eq!(n2[0].committed, "step one");
    assert_eq!(
        n2[0].staged.as_deref(),
        Some("step one\nstep two"),
        "s2's view is on the new committed text"
    );
    // s2 commits: its append merges.
    f.commit("s2");
    assert_eq!(f.get("s1")[0].committed, "step one\nstep two");
}

#[test]
fn a_stale_set_conflicts_for_its_section_only() {
    let f = fx();
    f.append("s1", "plan", "first");
    f.commit("s1");
    let seen = f.get("s2")[0].etag.clone();
    // Another session changes the section after s2 looked.
    f.append("s1", "plan", "second");
    f.commit("s1");
    let set = |section: &str| {
        f.call(
            "s2",
            "NoteSet",
            NoteSetInput {
                scope: Some(NoteScope::Agent as i32),
                section: section.into(),
                text: "rewritten".into(),
                if_etag: Some(seen.clone()),
            },
        )
    };
    assert!(set("plan").ok());
    // `fresh` has no committed text; the etag of "" is not `seen`, so give it none.
    assert!(f
        .call(
            "s2",
            "NoteSet",
            NoteSetInput {
                scope: Some(NoteScope::Agent as i32),
                section: "fresh".into(),
                text: "new section".into(),
                if_etag: None,
            }
        )
        .ok());
    let c = f.commit("s2");
    assert_eq!(c.conflicts, vec!["agent:plan".to_string()]);
    assert_eq!(c.sections, 1, "the other section committed");
    let notes = f.get("s3");
    assert_eq!(notes.iter().find(|n| n.section == "plan").unwrap().committed, "first\nsecond");
    assert_eq!(notes.iter().find(|n| n.section == "fresh").unwrap().committed, "new section");
}

#[test]
fn a_section_over_the_limit_is_too_large() {
    let f = fx();
    let r = f.append("s1", "big", &"word ".repeat(200));
    assert_eq!(r.code, Some(ErrorCode::TooLarge), "{:?}", r.raw().error);
    assert!(f.get("s1").is_empty(), "nothing was staged");
}

#[test]
fn session_notes_are_private() {
    let f = fx();
    let r = f.call(
        "s1",
        "NoteSet",
        NoteSetInput {
            scope: Some(NoteScope::Session as i32),
            section: "scratch".into(),
            text: "mine".into(),
            if_etag: None,
        },
    );
    assert!(r.ok(), "{:?}", r.raw().error);
    f.commit("s1");
    assert_eq!(f.get("s1")[0].committed, "mine");
    assert!(f.get("s2").is_empty());
}

fn pinned(f: &Fx, session: &str) -> PinnedBlock {
    let o: ContextOutput = data(&f.call(session, "Context", ContextInput::default()));
    o.pinned.unwrap()
}

/// I-10: the pinned text and its etag are byte-identical in every session and unchanged by a
/// session's own uncommitted delta; committing a note changes both.
#[test]
fn context_pins_committed_agent_notes_with_a_stable_etag() {
    let f = fx();
    let empty = pinned(&f, "s1");
    assert!(!empty.text.clone().unwrap_or_default().contains("NOTES"));
    f.append("s1", "plan", "ship the importer");
    let staged_only = pinned(&f, "s1");
    assert_eq!(staged_only.etag, empty.etag, "a session's own delta is outside the pinned text");
    let deltas: ContextOutput = data(&f.call("s1", "Context", ContextInput::default()));
    assert!(deltas.deltas.unwrap().contains("plan"), "but it is shown as a delta");
    f.commit("s1");
    let (a, b) = (pinned(&f, "s1"), pinned(&f, "s2"));
    assert_ne!(a.etag, empty.etag);
    assert_eq!((&a.etag, &a.text), (&b.etag, &b.text), "every session sees the same block");
    let text = a.text.unwrap();
    assert!(text.contains("NOTES\nplan: ship the importer"), "{text}");
    assert!(text.contains("<<<MEMORY"), "NOTES sit inside the fence: {text}");
    // The etag hit answers unchanged, without text.
    let again: ContextOutput = data(&f.call(
        "s2",
        "Context",
        ContextInput {
            if_etag: Some(a.etag.clone()),
            ..Default::default()
        },
    ));
    assert!(again.pinned.unwrap().unchanged);
    // include_notes = false leaves them out.
    let none: ContextOutput = data(&f.call(
        "s2",
        "Context",
        ContextInput {
            include_notes: Some(false),
            ..Default::default()
        },
    ));
    assert!(!none.pinned.unwrap().text.unwrap_or_default().contains("ship the importer"));
}

fn watch(f: &Fx, input: WatchAddInput) -> Watchpoint {
    let o: WatchAddOutput = data(&f.call("s1", "WatchAdd", input));
    o.watchpoint.unwrap()
}

#[test]
fn watchpoints_fire_in_context_recall_and_about_and_done_ends_them() {
    let f = fx();
    // An entity to watch: a claim creates its nodes at the link stage.
    let r = f.call(
        "s1",
        "Remember",
        RememberInput {
            text: "Priya_Nair owns the invoice importer".into(),
            triple: Some(Triple {
                subject: "Priya_Nair".into(),
                predicate: "OWNS".into(),
                object: "Invoice_Importer".into(),
            }),
            ..Default::default()
        },
    );
    assert!(r.ok(), "{:?}", r.raw().error);
    agent_memory_core::pipeline::run_pending(&f.engine, &A.to_string(), true).unwrap();
    let on_tool = watch(
        &f,
        WatchAddInput {
            text: "run the migration dry run first".into(),
            on_tool: Some("deploy".into()),
            ..Default::default()
        },
    );
    watch(
        &f,
        WatchAddInput {
            text: "the schema file needs a changelog line".into(),
            on_file_glob: Some("db/**/*.sql".into()),
            ..Default::default()
        },
    );
    let on_entity = watch(
        &f,
        WatchAddInput {
            text: "ask Priya before changing the importer".into(),
            on_entity: Some("Priya_Nair".into()),
            one_shot: Some(false),
            ..Default::default()
        },
    );
    assert!(on_tool.one_shot && !on_entity.one_shot);
    // Bad input.
    let none = f.call(
        "s1",
        "WatchAdd",
        WatchAddInput {
            text: "x".into(),
            ..Default::default()
        },
    );
    assert_eq!(none.code, Some(ErrorCode::InvalidInput));
    let unknown = f.call(
        "s1",
        "WatchAdd",
        WatchAddInput {
            text: "x".into(),
            on_entity: Some("Nobody_Here".into()),
            ..Default::default()
        },
    );
    assert_eq!(unknown.code, Some(ErrorCode::NotFound));

    // context: touched tool, file and entity.
    let touched = Touched {
        tools: vec!["deploy".into()],
        files: vec!["db/migrations/0003_add.sql".into()],
        entities: vec!["Priya_Nair".into()],
    };
    let (ctx, _) = f.context(
        "s1",
        ContextInput {
            touched: Some(touched.clone()),
            ..Default::default()
        },
    );
    let rem = ctx.reminders.unwrap();
    for needle in ["dry run first", "changelog line", "ask Priya"] {
        assert!(rem.contains(needle), "{needle}: {rem}");
    }
    // Nothing touched, nothing fires; and the pinned etag does not depend on it.
    let (quiet, _) = f.context("s1", ContextInput::default());
    assert!(quiet.reminders.is_none());
    assert_eq!(quiet.pinned.unwrap().etag, ctx.pinned.unwrap().etag);

    // recall: REMINDERS render inside the fence, ahead of the memories.
    let rr = f.call(
        "s1",
        "Recall",
        RecallInput {
            query: Some("invoice importer".into()),
            touched: Some(Touched {
                tools: vec!["deploy".into()],
                ..Default::default()
            }),
            about: vec!["Priya_Nair".into()],
            ..Default::default()
        },
    );
    let out: RecallOutput = data(&rr);
    assert!(out.text.contains("REMINDERS") && out.text.contains("dry run first"), "{}", out.text);
    assert!(
        out.text.contains("ask Priya") && !out.text.contains("changelog line"),
        "{}",
        out.text
    );
    // about: the entity's watchpoint.
    let ab = f.call(
        "s1",
        "About",
        AboutInput {
            entity: "Priya_Nair".into(),
            ..Default::default()
        },
    );
    let about: AboutOutput = data(&ab);
    assert!(
        about.text.contains("REMINDERS") && about.text.contains("ask Priya"),
        "{}",
        about.text
    );
    assert!(!about.text.contains("dry run first"));

    // list, then done completes the one-shot; the always-on one keeps firing.
    let l: WatchListOutput = data(&f.call("s1", "WatchList", WatchListInput::default()));
    assert_eq!(l.watchpoints.len(), 3);
    let d: WatchDoneOutput = data(&f.call(
        "s1",
        "WatchDone",
        WatchDoneInput {
            r#ref: on_tool.r#ref.clone(),
            ..Default::default()
        },
    ));
    assert!(d.watchpoint.unwrap().done_at.is_some());
    let l: WatchListOutput = data(&f.call("s1", "WatchList", WatchListInput::default()));
    assert_eq!(l.watchpoints.len(), 2);
    let l: WatchListOutput = data(&f.call(
        "s1",
        "WatchList",
        WatchListInput {
            include_done: true,
            ..Default::default()
        },
    ));
    assert_eq!(l.watchpoints.len(), 3);
    let (ctx, _) = f.context(
        "s1",
        ContextInput {
            touched: Some(touched),
            ..Default::default()
        },
    );
    let rem = ctx.reminders.unwrap();
    assert!(!rem.contains("dry run first") && rem.contains("ask Priya"), "{rem}");
    assert_eq!(
        f.call(
            "s1",
            "WatchDone",
            WatchDoneInput {
                r#ref: "w-0000000000".into(),
                ..Default::default()
            }
        )
        .code,
        Some(ErrorCode::NotFound)
    );
}

#[test]
fn at_most_five_reminders_fire() {
    let f = fx();
    for i in 0..8 {
        watch(
            &f,
            WatchAddInput {
                text: format!("reminder number {i}"),
                on_tool: Some("deploy".into()),
                ..Default::default()
            },
        );
    }
    let (ctx, _) = f.context(
        "s1",
        ContextInput {
            touched: Some(Touched {
                tools: vec!["deploy".into()],
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    let rem = ctx.reminders.unwrap();
    assert_eq!(rem.matches("reminder number").count(), 5, "{rem}");
    assert!(rem.contains("number 0") && !rem.contains("number 7"), "oldest first: {rem}");
}
