//! Session upserts with their thread fields (T1, round 27). The first write of a forked session
//! starts its working memory from its parent's: the parent's committed session notes are copied
//! into the new session, which owns them from then on (the parent's never change).

use crate::model::notes::{NoteDelta, NoteOp, NoteScope};
use crate::storage::{SessionRid, SessionWrite, StoreError, WriteTxn};

/// The section budget a copied note keeps (a parent's note already fit its own).
const COPY_MAX_TOKENS: u32 = 1_000_000;

/// Upserts the session; a new forked session gets a copy of its parent's session notes.
pub fn upsert(txn: &mut dyn WriteTxn, s: &SessionWrite) -> Result<SessionRid, StoreError> {
    let fresh = txn.session_rid(&s.id)?.is_none();
    let rid = txn.put_session(s)?;
    let parent = match (&s.thread.fork_of, fresh) {
        (Some(f), true) => txn.session_rid(&f.session)?,
        _ => None,
    };
    if let Some(parent) = parent {
        let notes = txn.notes(NoteScope::Session, parent)?;
        let mut copied = false;
        for n in notes.into_iter().filter(|n| !n.committed.is_empty()) {
            txn.put_note_delta(&NoteDelta {
                scope: NoteScope::Session,
                section: n.section,
                session: rid,
                op: NoteOp::Set,
                text: n.committed,
                if_etag: None,
                created_at: s.now,
            })?;
            copied = true;
        }
        if copied {
            txn.commit_notes(NoteScope::Session, rid, s.now, "fork", COPY_MAX_TOKENS)?;
        }
    }
    Ok(rid)
}
