//! Working memory in the memory backend (P1a A9): notes with per-session deltas, watchpoints.

use agent_memory_core::model::notes as rules;
use agent_memory_core::storage::*;

use crate::state::{State, Undo};
use crate::txn::Txn;

pub(crate) fn session_rid(st: &State, id: &str) -> Option<SessionRid> {
    st.sessions.get(id).map(|(rid, _)| *rid)
}

fn scope_rid(scope: NoteScope, session: SessionRid) -> u64 {
    match scope {
        NoteScope::Agent => 0,
        NoteScope::Session => session.0,
    }
}

fn rows(st: &State, scope: NoteScope, session: SessionRid) -> Vec<NoteRow> {
    let want = scope_rid(scope, session);
    st.notes.iter().filter(|((s, _), _)| *s == want).map(|(_, r)| r.clone()).collect()
}

pub(crate) fn deltas(st: &State, scope: NoteScope, session: SessionRid) -> Vec<NoteDelta> {
    st.note_deltas
        .iter()
        .filter(|d| d.scope == scope && d.session == session)
        .cloned()
        .collect()
}

pub(crate) fn notes(st: &State, scope: NoteScope, session: SessionRid) -> Vec<Note> {
    rules::view(scope, rows(st, scope, session), &deltas(st, scope, session))
}

pub(crate) fn watchpoints(st: &State, active_only: bool) -> Vec<Watchpoint> {
    let mut v: Vec<Watchpoint> = st
        .watchpoints
        .values()
        .filter(|w| !active_only || w.done_at.is_none())
        .cloned()
        .collect();
    v.sort_by_key(|w| (w.created_at, w.rid));
    v
}

impl Txn<'_> {
    fn log_deltas(&mut self) {
        let before = self.st().note_deltas.clone();
        self.push_undo(Undo::NoteDeltas(before));
    }

    pub(crate) fn put_note_delta_impl(&mut self, d: &NoteDelta) -> Result<(), StoreError> {
        self.log_deltas();
        self.st_mut().note_deltas.push(d.clone());
        Ok(())
    }

    pub(crate) fn commit_notes_impl(
        &mut self,
        scope: NoteScope,
        session: SessionRid,
        now: Millis,
        by: &str,
        max_tokens: u32,
    ) -> Result<NoteCommitReport, StoreError> {
        let mine = deltas(self.st(), scope, session);
        let current = rows(self.st(), scope, session);
        let key = scope_rid(scope, session);
        let mut report = NoteCommitReport::default();
        for (section, new, conflict) in rules::commit(&current, &mine, max_tokens) {
            if conflict {
                report.conflicts.push(section.clone());
            }
            if let Some(text) = new {
                let k = (key, section.clone());
                let old = self.st().notes.get(&k).cloned();
                self.push_undo(Undo::NoteRow(k.clone(), old));
                self.st_mut().notes.insert(
                    k,
                    NoteRow {
                        section: section.clone(),
                        committed: text,
                        updated_at: now,
                        updated_by: by.to_string(),
                    },
                );
                report.changed.push(section);
            }
        }
        self.log_deltas();
        self.st_mut().note_deltas.retain(|d| !(d.scope == scope && d.session == session));
        Ok(report)
    }

    pub(crate) fn put_watchpoint_impl(&mut self, w: &NewWatchpoint) -> Result<WatchRid, StoreError> {
        self.counters_undo();
        let rid = {
            let st = self.st_mut();
            st.counters.watch += 1;
            WatchRid(st.counters.watch)
        };
        let row = Watchpoint {
            rid,
            id: w.id,
            r#ref: w.r#ref.clone(),
            on_entity: w.on_entity,
            on_file_glob: w.on_file_glob.clone(),
            on_tool: w.on_tool.clone(),
            text: w.text.clone(),
            one_shot: w.one_shot,
            trust: w.trust,
            created_at: w.created_at,
            created_by: w.created_by.clone(),
            done_at: None,
        };
        self.push_undo(Undo::Watch(rid, None));
        self.st_mut().watchpoints.insert(rid, row);
        Ok(rid)
    }

    pub(crate) fn finish_watchpoint_impl(&mut self, w: WatchRid, now: Millis) -> Result<bool, StoreError> {
        let Some(old) = self.st().watchpoints.get(&w).cloned() else {
            return Ok(false);
        };
        if old.done_at.is_some() {
            return Ok(false);
        }
        self.push_undo(Undo::Watch(w, Some(Box::new(old.clone()))));
        self.st_mut().watchpoints.insert(w, Watchpoint { done_at: Some(now), ..old });
        Ok(true)
    }
}
