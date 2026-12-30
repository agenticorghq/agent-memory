//! P1a-A11: the export enumerations and `put_tombstone` (storage §14) as queries over one
//! connection; the page writer and the import are the core's.

use agent_memory_core::model::enums::Trust;
use agent_memory_core::ports::Uuid;
use agent_memory_core::storage::*;
use rusqlite::{params, params_from_iter, Connection, OptionalExtension};

use crate::read::Reads;
use crate::rows::{err, ints, marks};

/// The next vectors of a space, by row id. The primary key of their codes finds them: every vector has a code, and
/// `memory_vectors` has no index by space and row id, so a page of it alone reads and sorts the whole space.
pub const VECTOR_PAGE: &str = "SELECT v.rid, v.memory_rid, v.vec FROM memory_codes c CROSS JOIN memory_vectors v ON v.rid = c.rid
     WHERE c.space_id = ? AND c.rid > ? ORDER BY c.rid LIMIT ?";

/// `signals.channel` numbers back to words (the inverse of `rows::channel`).
fn channel_word(i: i64) -> Option<&'static str> {
    [
        "feedback",
        "outcome",
        "stakes",
        "surprise",
        "tag",
        "goal",
        "repetition",
        "social",
        "novelty",
        "self_report",
    ]
    .get((i - 1) as usize)
    .copied()
}

fn tomb(r: &rusqlite::Row<'_>) -> rusqlite::Result<TombstoneRec> {
    Ok(TombstoneRec {
        id: r.get(0)?,
        kind: r.get(1)?,
        deleted_at: r.get(2)?,
        reason: r.get(3)?,
    })
}

impl Reads<'_> {
    pub fn export_rids(&self, table: ExportTable, after: u64, limit: u32) -> Result<Vec<u64>, StoreError> {
        let t = match table {
            ExportTable::Session => "sessions",
            ExportTable::Node => "nodes",
            ExportTable::Memory => "memories",
            ExportTable::Episode => "episodes",
            ExportTable::Source => "sources",
        };
        let mut st = self
            .0
            .prepare_cached(&format!("SELECT rid FROM {t} WHERE rid > ? ORDER BY rid LIMIT ?"))
            .map_err(|e| err("export_rids", e))?;
        let rows = st
            .query_map(params![after as i64, i64::from(limit)], |r| r.get::<_, i64>(0))
            .and_then(|it| it.collect::<Result<Vec<_>, _>>())
            .map_err(|e| err("export_rids", e))?;
        Ok(rows.into_iter().map(|r| r as u64).collect())
    }

    pub fn session_rows(&self, rids: &[SessionRid]) -> Result<Vec<(SessionRid, SessionRec)>, StoreError> {
        let sql = format!(
            "SELECT s.rid, s.id, p.id, s.label, s.model, s.started_at FROM sessions s
             LEFT JOIN sessions p ON p.rid = s.parent_rid WHERE s.rid IN ({}) ORDER BY s.rid",
            marks(rids.len())
        );
        let mut st = self.0.prepare(&sql).map_err(|e| err("session_rows", e))?;
        let rows = st
            .query_map(params_from_iter(ints(&rids.iter().map(|r| r.0 as i64).collect::<Vec<_>>())), |r| {
                Ok((
                    SessionRid(r.get::<_, i64>(0)? as u64),
                    SessionRec {
                        id: r.get(1)?,
                        parent: r.get(2)?,
                        label: r.get(3)?,
                        model: r.get(4)?,
                        thread: Default::default(),
                        started_at: r.get(5)?,
                    },
                ))
            })
            .and_then(|it| it.collect::<Result<Vec<_>, _>>())
            .map_err(|e| err("session_rows", e))?;
        let mut rows = rows;
        for (rid, rec) in &mut rows {
            rec.thread = crate::threads::thread_of(self.0, *rid)?;
        }
        Ok(rows)
    }

    pub fn node_by_id(&self, id: &Uuid) -> Result<Option<NodeRid>, StoreError> {
        self.0
            .prepare_cached("SELECT rid FROM nodes WHERE id = ?")
            .and_then(|mut st| st.query_row([id.hyphenated()], |r| r.get::<_, i64>(0)).optional())
            .map(|o| o.map(|r| NodeRid(r as u64)))
            .map_err(|e| err("node_by_id", e))
    }

    pub fn signals_in(&self, memories: &[MemRid]) -> Result<Vec<SignalWrite>, StoreError> {
        let sql = format!(
            "SELECT memory_rid, channel, value, valence, tags, source_kind, source_trust, at FROM signals
             WHERE memory_rid IN ({}) ORDER BY rid",
            marks(memories.len())
        );
        let mut st = self.0.prepare(&sql).map_err(|e| err("signals_in", e))?;
        let raw = st
            .query_map(
                params_from_iter(ints(&memories.iter().map(|r| r.0 as i64).collect::<Vec<_>>())),
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, f64>(2)?,
                        r.get::<_, Option<f64>>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, i64>(6)?,
                        r.get::<_, i64>(7)?,
                    ))
                },
            )
            .and_then(|it| it.collect::<Result<Vec<_>, _>>())
            .map_err(|e| err("signals_in", e))?;
        raw.into_iter()
            .map(|(m, ch, value, valence, tags, kind, trust, at)| {
                Ok(SignalWrite {
                    memory: MemRid(m as u64),
                    channel: channel_word(ch)
                        .ok_or_else(|| crate::rows::integrity("signal channel"))?
                        .to_string(),
                    value: value as f32,
                    valence: valence.map(|v| v as f32),
                    tags: tags.split_whitespace().map(str::to_string).collect(),
                    source_kind: kind,
                    source_trust: Trust::from_int(trust).ok_or_else(|| crate::rows::integrity("signal trust"))?,
                    at,
                })
            })
            .collect()
    }

    pub fn spans_in(&self, target: SpanTarget, rids: &[u64]) -> Result<Vec<MentionSpan>, StoreError> {
        let sql = format!(
            "SELECT node_rid, target_rid, start, len FROM mention_spans WHERE target = ? AND target_rid IN ({})
             ORDER BY target_rid, node_rid, start",
            marks(rids.len())
        );
        let mut st = self.0.prepare(&sql).map_err(|e| err("spans_in", e))?;
        let mut args = vec![rusqlite::types::Value::Integer(target as i64)];
        args.extend(rids.iter().map(|r| rusqlite::types::Value::Integer(*r as i64)));
        let rows = st
            .query_map(params_from_iter(args), |r| {
                Ok(MentionSpan {
                    node: NodeRid(r.get::<_, i64>(0)? as u64),
                    target,
                    target_rid: r.get::<_, i64>(1)? as u64,
                    start: r.get::<_, i64>(2)? as u32,
                    len: r.get::<_, i64>(3)? as u32,
                })
            })
            .and_then(|it| it.collect::<Result<Vec<_>, _>>())
            .map_err(|e| err("spans_in", e))?;
        Ok(rows)
    }

    pub fn vector_rows(&self, space: SpaceId, after: VecRid, limit: u32) -> Result<Vec<VectorRow>, StoreError> {
        let mut st = self
            .0
            .prepare_cached(VECTOR_PAGE)
            .map_err(|e| err("vector_rows", e))?;
        let rows = st
            .query_map(params![space, after.0 as i64, i64::from(limit)], |r| {
                Ok(VectorRow {
                    rid: VecRid(r.get::<_, i64>(0)? as u64),
                    memory: MemRid(r.get::<_, i64>(1)? as u64),
                    vec: f32_from_bytes(&r.get::<_, Vec<u8>>(2)?),
                })
            })
            .and_then(|it| it.collect::<Result<Vec<_>, _>>())
            .map_err(|e| err("vector_rows", e))?;
        Ok(rows)
    }

    pub fn tombstones(&self, offset: u64, limit: u32) -> Result<Vec<TombstoneRec>, StoreError> {
        let mut st = self
            .0
            .prepare_cached("SELECT id, kind, deleted_at, reason FROM tombstones ORDER BY id LIMIT ? OFFSET ?")
            .map_err(|e| err("tombstones", e))?;
        let rows = st
            .query_map(params![i64::from(limit), offset as i64], tomb)
            .and_then(|it| it.collect::<Result<Vec<_>, _>>())
            .map_err(|e| err("tombstones", e))?;
        Ok(rows)
    }

    pub fn tombstone(&self, id: &str) -> Result<Option<TombstoneRec>, StoreError> {
        self.0
            .prepare_cached("SELECT id, kind, deleted_at, reason FROM tombstones WHERE id = ?")
            .and_then(|mut st| st.query_row([id], tomb).optional())
            .map_err(|e| err("tombstone", e))
    }
}

pub fn put_tombstone(c: &Connection, t: &TombstoneRec) -> Result<(), StoreError> {
    c.prepare_cached("INSERT OR REPLACE INTO tombstones(id, kind, deleted_at, reason) VALUES (?, ?, ?, ?)")
        .and_then(|mut st| st.execute(params![t.id, t.kind, t.deleted_at, t.reason]))
        .map(|_| ())
        .map_err(|e| err("put_tombstone", e))
}
