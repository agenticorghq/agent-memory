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

pub(crate) fn watchpoints(st: &State, active_only: bool, touch_only: bool) -> Vec<Watchpoint> {
    let mut v: Vec<Watchpoint> = st
        .watchpoints
        .values()
        .filter(|w| !active_only || (w.done_at.is_none() && !w.schedule.is_some_and(|s| s.cancelled)))
        .filter(|w| !touch_only || w.schedule.is_none())
        .cloned()
        .collect();
    v.sort_by_key(|w| (w.created_at, w.rid));
    v
}

pub(crate) fn pending_watches_window(
    st: &State,
    after_due: Option<Millis>,
    through_due: Option<Millis>,
    offset: u32,
    limit: u32,
) -> Vec<Watchpoint> {
    let mut pending = Vec::new();
    for w in st.watchpoints.values().filter(|w| w.done_at.is_none()) {
        let Some(s) = w.schedule else { continue };
        if !s.cancelled
            && s.acknowledged_at.is_none()
            && after_due.is_none_or(|after| s.due_at > after)
            && through_due.is_none_or(|through| s.due_at <= through)
        {
            pending.push((s.due_at, w));
        }
    }
    pending.sort_unstable_by_key(|&(due_at, w)| (due_at, w.r#ref.as_str(), w.rid));
    pending
        .into_iter()
        .skip(offset as usize)
        .take(limit as usize)
        .map(|(_, w)| w.clone())
        .collect()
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
        if w.schedule.is_some() {
            let Some(owner) = w.on_entity.filter(|_| w.on_file_glob.is_none() && w.on_tool.is_none()) else {
                return Err(StoreError::new(
                    StoreErrorKind::Invalid,
                    "a schedule needs an owner and no touch trigger",
                ));
            };
            if !self.st().nodes.contains_key(&owner) {
                return Err(StoreError::new(StoreErrorKind::NotFound, "unknown schedule owner"));
            }
        }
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
            schedule: w.schedule,
        };
        self.push_undo(Undo::Watch(rid, None));
        self.st_mut().watchpoints.insert(rid, row);
        Ok(rid)
    }

    pub(crate) fn update_watch_schedule_impl(&mut self, w: WatchRid, schedule: &WatchSchedule) -> Result<(), StoreError> {
        let Some(old) = self.st().watchpoints.get(&w).filter(|w| w.schedule.is_some()).cloned() else {
            return Err(StoreError::new(StoreErrorKind::NotFound, "unknown watch schedule"));
        };
        self.push_undo(Undo::Watch(w, Some(Box::new(old.clone()))));
        self.st_mut().watchpoints.insert(
            w,
            Watchpoint {
                schedule: Some(*schedule),
                ..old
            },
        );
        Ok(())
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

    pub(crate) fn delete_watchpoint_impl(&mut self, w: WatchRid, t: &Tombstone) -> Result<bool, StoreError> {
        let Some(old) = self.st_mut().watchpoints.remove(&w) else {
            return Ok(false);
        };
        let len = self.st().tombstones.len();
        let id = old.id.hyphenated();
        self.push_undo(Undo::Watch(w, Some(Box::new(old))));
        self.push_undo(Undo::Tombstones(len));
        self.st_mut().tombstones.push((id, t.clone()));
        Ok(true)
    }
}

macro_rules! write_notes {
    () => {
        fn put_note_delta(&mut self, d: &NoteDelta) -> Result<(), StoreError> {
            self.put_note_delta_impl(d)
        }

        fn commit_notes(
            &mut self,
            scope: NoteScope,
            session: SessionRid,
            now: Millis,
            by: &str,
            max_tokens: u32,
        ) -> Result<NoteCommitReport, StoreError> {
            self.commit_notes_impl(scope, session, now, by, max_tokens)
        }

        fn put_watchpoint(&mut self, w: &NewWatchpoint) -> Result<WatchRid, StoreError> {
            self.put_watchpoint_impl(w)
        }

        fn update_watch_schedule(&mut self, w: WatchRid, schedule: &WatchSchedule) -> Result<(), StoreError> {
            self.update_watch_schedule_impl(w, schedule)
        }

        fn finish_watchpoint(&mut self, w: WatchRid, now: Millis) -> Result<bool, StoreError> {
            self.finish_watchpoint_impl(w, now)
        }

        fn delete_watchpoint(&mut self, w: WatchRid, t: &Tombstone) -> Result<bool, StoreError> {
            self.delete_watchpoint_impl(w, t)
        }
    };
}
pub(crate) use write_notes;

#[cfg(test)]
mod tests {
    use agent_memory_core::model::enums::Trust;
    use agent_memory_core::ports::Uuid;

    use super::*;
    use crate::MemoryBackend;

    #[test]
    fn schedule_changes_and_deletions_follow_transaction_rollback() {
        let b = MemoryBackend::new();
        let id = b
            .create(&NewStore {
                store_id: "store".into(),
                agent: "agent".into(),
                display_name: "Agent".into(),
                settings: vec![],
                created_at: 0,
            })
            .unwrap();
        let store = b.open(&id).unwrap();
        let mut w = store.write(WriteOpts::default()).unwrap();
        let due = WatchSchedule {
            due_at: 5,
            revision: 1,
            acknowledged_at: None,
            cancelled: false,
        };
        let id = Uuid([1; 16]);
        // Store creation alone does not run AgentCreate's identity setup.
        let owner = w
            .put_nodes(&[Node {
                rid: NodeRid(0),
                id: Uuid([42; 16]),
                r#ref: "n-2a2a2a2a2a".into(),
                name: "Observer".into(),
                name_key: agent_memory_core::text::name_key("Observer"),
                disambig: String::new(),
                kind: "person".into(),
                is_self: false,
                aliases: vec![],
                identities: vec![],
                summary: None,
                trust: Trust::Admin,
                created_at: 0,
                updated_at: 0,
            }])
            .unwrap()[0];
        let rid = w
            .put_watchpoint(&NewWatchpoint {
                id,
                r#ref: "w-checkout".into(),
                on_entity: Some(owner),
                on_file_glob: None,
                on_tool: None,
                text: "Check the checkout results".into(),
                one_shot: true,
                trust: Trust::Admin,
                created_at: 0,
                created_by: "admin".into(),
                schedule: Some(due),
            })
            .unwrap();
        let sp = w.savepoint().unwrap();
        w.update_watch_schedule(
            rid,
            &WatchSchedule {
                acknowledged_at: Some(5),
                ..due
            },
        )
        .unwrap();
        assert!(w.pending_watches(1).unwrap().is_empty());
        let t = Tombstone {
            kind: "watchpoint",
            deleted_at: 6,
            reason: "restored deletion".into(),
        };
        assert!(w.delete_watchpoint(rid, &t).unwrap());
        assert!(w.watchpoints(false).unwrap().is_empty());
        assert!(w.tombstone(&id.hyphenated()).unwrap().is_some());
        w.rollback_to(sp).unwrap();
        assert_eq!(w.pending_watches(1).unwrap()[0].schedule, Some(due));
        assert!(w.tombstone(&id.hyphenated()).unwrap().is_none());
        w.commit().unwrap();
        assert_eq!(store.read().unwrap().pending_watches(1).unwrap()[0].schedule, Some(due));
    }
}
