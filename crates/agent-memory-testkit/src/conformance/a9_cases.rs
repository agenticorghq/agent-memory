//! Conformance cases of P1a A9: notes with per-session deltas, and watchpoints.

use agent_memory_core::model::enums::Trust;
use agent_memory_core::storage::*;

use super::*;

fn sess(id: &str) -> SessionWrite {
    SessionWrite {
        id: id.into(),
        parent: None,
        label: None,
        model: None,
        now: 1,
        thread: Default::default(),
    }
}

fn delta(scope: NoteScope, section: &str, session: SessionRid, op: NoteOp, text: &str, if_etag: Option<String>) -> NoteDelta {
    NoteDelta {
        scope,
        section: section.into(),
        session,
        op,
        text: text.into(),
        if_etag,
        created_at: 1,
    }
}

pub(super) fn notes_deltas_commit_per_session(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt")?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let (a, b) = (s(w.put_session(&sess("a")))?, s(w.put_session(&sess("b")))?);
    ensure!(
        s(w.session_rid("a"))? == Some(a) && s(w.session_rid("zz"))?.is_none(),
        "session lookup"
    );
    let ag = NoteScope::Agent;
    s(w.put_note_delta(&delta(ag, "plan", a, NoteOp::Append, "a1", None)))?;
    s(w.put_note_delta(&delta(ag, "plan", b, NoteOp::Append, "b1", None)))?;
    s(w.put_note_delta(&delta(ag, "plan", a, NoteOp::Append, "a2", None)))?;
    // Each session sees only its own staged view; nothing is committed yet.
    let na = s(w.notes(ag, a))?;
    ensure!(
        na.len() == 1 && na[0].committed.is_empty() && na[0].staged.as_deref() == Some("a1\na2"),
        "a's view: {na:?}"
    );
    let nb = s(w.notes(ag, b))?;
    ensure!(nb[0].staged.as_deref() == Some("b1"), "b's view: {nb:?}");
    ensure!(s(w.note_deltas(ag, a))?.len() == 2, "a's deltas in order");
    // a commits: only a's deltas apply; b's stay staged.
    let r = s(w.commit_notes(ag, a, 10, "dev", 1000))?;
    ensure!(r.changed == vec!["plan".to_string()] && r.conflicts.is_empty(), "report {r:?}");
    ensure!(
        s(w.note_deltas(ag, a))?.is_empty() && s(w.note_deltas(ag, b))?.len() == 1,
        "only a's deltas were consumed"
    );
    let na = s(w.notes(ag, a))?;
    ensure!(
        na[0].committed == "a1\na2" && na[0].staged.is_none() && na[0].updated_by == "dev",
        "committed {na:?}"
    );
    let etag_after_a = na[0].etag.clone();
    // b: an append merges; a set with the etag it saw (empty text) conflicts.
    s(w.put_note_delta(&delta(
        ag,
        "plan",
        b,
        NoteOp::Set,
        "b-set",
        Some(agent_memory_core::model::notes::etag("")),
    )))?;
    s(w.put_note_delta(&delta(ag, "other", b, NoteOp::Set, "fresh", None)))?;
    let r = s(w.commit_notes(ag, b, 11, "dev2", 1000))?;
    ensure!(r.conflicts == vec!["plan".to_string()], "the stale set conflicts: {r:?}");
    let nb = s(w.notes(ag, b))?;
    let plan = nb.iter().find(|n| n.section == "plan").ok_or("plan")?;
    ensure!(plan.committed == "a1\na2\nb1", "the append merged: {:?}", plan.committed);
    ensure!(plan.etag != etag_after_a, "etag follows the text");
    ensure!(
        nb.iter().any(|n| n.section == "other" && n.committed == "fresh"),
        "the other section committed"
    );
    // Session scope is private to its owner.
    s(w.put_note_delta(&delta(NoteScope::Session, "scratch", a, NoteOp::Set, "mine", None)))?;
    s(w.commit_notes(NoteScope::Session, a, 12, "dev", 1000))?;
    ensure!(s(w.notes(NoteScope::Session, a))?.len() == 1, "a has it");
    ensure!(s(w.notes(NoteScope::Session, b))?.is_empty(), "b does not");
    // A section over the token limit is left alone and reported.
    s(w.put_note_delta(&delta(ag, "big", a, NoteOp::Set, &"word ".repeat(400), None)))?;
    let r = s(w.commit_notes(ag, a, 13, "dev", 50))?;
    ensure!(
        r.conflicts == vec!["big".to_string()] && r.changed.is_empty(),
        "over the limit: {r:?}"
    );
    s(w.commit())?;
    // Durable: visible to a later reader.
    let rd = s(f.store.read())?;
    ensure!(s(rd.notes(ag, SessionRid(0)))?.len() == 2, "committed notes survive");
    Ok(())
}

pub(super) fn notes_roll_back_with_the_savepoint(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt")?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let a = s(w.put_session(&sess("a")))?;
    let sp = s(w.savepoint())?;
    s(w.put_note_delta(&delta(NoteScope::Agent, "plan", a, NoteOp::Set, "x", None)))?;
    s(w.commit_notes(NoteScope::Agent, a, 1, "d", 1000))?;
    s(w.put_note_delta(&delta(NoteScope::Agent, "more", a, NoteOp::Set, "y", None)))?;
    s(w.rollback_to(sp))?;
    ensure!(
        s(w.notes(NoteScope::Agent, a))?.is_empty() && s(w.note_deltas(NoteScope::Agent, a))?.is_empty(),
        "rolled back"
    );
    Ok(())
}

pub(super) fn watchpoints_add_list_finish(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt")?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let mk = |n: i64, tool: bool| {
        let id = f.ids.uuid_v7(n);
        NewWatchpoint {
            id,
            r#ref: format!("w-{}", id.tail10()),
            on_entity: None,
            on_file_glob: (!tool).then(|| "src/**/*.rs".to_string()),
            on_tool: tool.then(|| "deploy".to_string()),
            text: format!("remember to check {n}"),
            one_shot: true,
            trust: Trust::Agent,
            created_at: n,
            created_by: "dev".into(),
            schedule: None,
        }
    };
    let (w1, w2) = (s(w.put_watchpoint(&mk(1, false)))?, s(w.put_watchpoint(&mk(2, true)))?);
    ensure!(w1 != w2, "distinct rids");
    ensure!(s(w.watchpoints(true))?.len() == 2, "two active");
    ensure!(s(w.finish_watchpoint(w1, 9))?, "finished");
    ensure!(!s(w.finish_watchpoint(w1, 10))?, "already done");
    ensure!(!s(w.finish_watchpoint(WatchRid(999), 10))?, "unknown");
    let active = s(w.watchpoints(true))?;
    ensure!(
        active.len() == 1 && active[0].rid == w2 && active[0].on_tool.as_deref() == Some("deploy"),
        "active {active:?}"
    );
    let all = s(w.watchpoints(false))?;
    ensure!(
        all.len() == 2 && all[0].done_at == Some(9) && all[0].created_at == 1,
        "all, oldest first {all:?}"
    );
    s(w.commit())?;
    ensure!(s(s(f.store.read())?.watchpoints(false))?.len() == 2, "durable");
    Ok(())
}
