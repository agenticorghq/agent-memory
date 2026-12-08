//! The identity layer in SQLite (P1b B6): `core_memories`, `identity_log`, `identity_lineage` and
//! `entity_stats` (schema v1, storage §7.4).

use agent_memory_core::model::enums::Trust;
use agent_memory_core::model::identity::*;
use agent_memory_core::model::memory::{MemRid, NodeRid};
use agent_memory_core::ports::Uuid;
use agent_memory_core::storage::*;
use rusqlite::{params, Connection, OptionalExtension, Row};

use crate::rows::{err, integrity};

const CORE: &str = "SELECT rid, id, ref, memory_rid, facet, counterpart_rid, status, strength, evidence_count,
    supersedes_rid, last_change, proposed_at, activated_at, probation_until, ended_at FROM core_memories";

fn core_row(r: &Row<'_>) -> rusqlite::Result<Result<CoreMemory, StoreError>> {
    let id: String = r.get(1)?;
    let (facet, status): (i64, i64) = (r.get(4)?, r.get(6)?);
    let (Some(id), Some(facet), Some(status)) = (Uuid::parse(&id), Facet::from_int(facet), CoreStatus::from_int(status)) else {
        return Ok(Err(integrity("core memory")));
    };
    Ok(Ok(CoreMemory {
        rid: CoreRid(r.get::<_, i64>(0)? as u64),
        id,
        r#ref: r.get(2)?,
        memory: MemRid(r.get::<_, i64>(3)? as u64),
        facet,
        counterpart: r.get::<_, Option<i64>>(5)?.map(|n| NodeRid(n as u64)),
        status,
        strength: r.get::<_, f64>(7)? as f32,
        evidence_count: r.get::<_, i64>(8)? as u32,
        supersedes: r.get::<_, Option<i64>>(9)?.map(|n| CoreRid(n as u64)),
        last_change: r.get::<_, Option<i64>>(10)?.map(|n| n as u64),
        proposed_at: r.get(11)?,
        activated_at: r.get(12)?,
        probation_until: r.get(13)?,
        ended_at: r.get(14)?,
    }))
}

fn cores(c: &Connection, tail: &str, p: impl rusqlite::Params) -> Result<Vec<CoreMemory>, StoreError> {
    let mut st = c.prepare_cached(&format!("{CORE} {tail}")).map_err(|e| err("core_memories", e))?;
    let rows = st
        .query_map(p, core_row)
        .and_then(|it| it.collect::<Result<Vec<_>, _>>())
        .map_err(|e| err("core_memories", e))?;
    rows.into_iter().collect()
}

pub fn core_memories(c: &Connection, statuses: &[CoreStatus]) -> Result<Vec<CoreMemory>, StoreError> {
    let wanted = if statuses.is_empty() {
        "".to_string()
    } else {
        format!(
            "WHERE status IN ({})",
            statuses.iter().map(|s| s.as_int().to_string()).collect::<Vec<_>>().join(",")
        )
    };
    cores(c, &format!("{wanted} ORDER BY facet, strength DESC, ref"), [])
}

pub fn cores_by_rid(c: &Connection, rids: &[CoreRid]) -> Result<Vec<CoreMemory>, StoreError> {
    let mut out = Vec::new();
    for r in rids {
        out.extend(cores(c, "WHERE rid = ?", [r.0 as i64])?);
    }
    Ok(out)
}

pub fn core_by_ref(c: &Connection, short: &str) -> Result<Vec<CoreMemory>, StoreError> {
    cores(c, "WHERE ref = ? ORDER BY rid", [short])
}

pub fn relationship(c: &Connection, node: NodeRid) -> Result<Option<CoreMemory>, StoreError> {
    Ok(cores(
        c,
        "WHERE facet = 3 AND counterpart_rid = ? AND status IN (1, 2) ORDER BY strength DESC, rid LIMIT 1",
        [node.0 as i64],
    )?
    .into_iter()
    .next())
}

pub fn put_core(c: &Connection, n: &NewCore) -> Result<CoreRid, StoreError> {
    c.execute(
        "INSERT INTO core_memories(id, ref, memory_rid, facet, counterpart_rid, status, strength, evidence_count,
           supersedes_rid, last_change, proposed_at, activated_at, probation_until, ended_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        params![
            n.id.hyphenated(),
            n.r#ref,
            n.memory.0 as i64,
            n.facet.as_int(),
            n.counterpart.map(|x| x.0 as i64),
            n.status.as_int(),
            f64::from(n.strength),
            i64::from(n.evidence_count),
            n.supersedes.map(|x| x.0 as i64),
            n.last_change.map(|x| x as i64),
            n.proposed_at,
            n.activated_at,
            n.probation_until,
            n.ended_at
        ],
    )
    .map_err(|e| err("put_core", e))?;
    Ok(CoreRid(c.last_insert_rowid() as u64))
}

pub fn update_cores(c: &Connection, changes: &[CoreChange]) -> Result<(), StoreError> {
    for ch in changes {
        let mut sets = Vec::new();
        let mut vals: Vec<rusqlite::types::Value> = Vec::new();
        if let Some(s) = ch.status {
            sets.push("status = ?");
            vals.push(s.as_int().into());
        }
        if let Some(l) = ch.last_change {
            sets.push("last_change = ?");
            vals.push((l as i64).into());
        }
        if let Some(e) = ch.ended_at {
            sets.push("ended_at = ?");
            vals.push(e.into());
        }
        if let Some(a) = ch.activated_at {
            sets.push("activated_at = ?");
            vals.push(a.into());
        }
        if sets.is_empty() {
            let found: Option<i64> = c
                .query_row("SELECT rid FROM core_memories WHERE rid = ?", [ch.rid.0 as i64], |r| r.get(0))
                .optional()
                .map_err(|e| err("update_cores", e))?;
            if found.is_none() {
                return Err(StoreError::new(StoreErrorKind::NotFound, "unknown core memory"));
            }
            continue;
        }
        vals.push((ch.rid.0 as i64).into());
        let n = c
            .execute(
                &format!("UPDATE core_memories SET {} WHERE rid = ?", sets.join(", ")),
                rusqlite::params_from_iter(vals),
            )
            .map_err(|e| err("update_cores", e))?;
        if n == 0 {
            return Err(StoreError::new(StoreErrorKind::NotFound, "unknown core memory"));
        }
    }
    Ok(())
}

fn log_row(r: &Row<'_>) -> rusqlite::Result<Result<IdentityLogRow, StoreError>> {
    let (change, facet): (i64, i64) = (r.get(2)?, r.get(4)?);
    let (Some(change), Some(facet)) = (IdentityChangeKind::from_int(change), Facet::from_int(facet)) else {
        return Ok(Err(integrity("identity log")));
    };
    Ok(Ok(IdentityLogRow {
        seq: r.get::<_, i64>(0)? as u64,
        at: r.get(1)?,
        change,
        core: r.get::<_, Option<i64>>(3)?.map(|x| CoreRid(x as u64)),
        facet,
        actor: r.get(5)?,
        reason: r.get(6)?,
        text_before: r.get::<_, Option<i64>>(7)?.map(|x| MemRid(x as u64)),
        text_after: r.get::<_, Option<i64>>(8)?.map(|x| MemRid(x as u64)),
        etag_before: r.get(9)?,
        etag_after: r.get(10)?,
    }))
}

/// `identity_log.change` holds the word; the port's kind is its number.
const LOG: &str = "SELECT seq, at, CASE change WHEN 'form' THEN 1 WHEN 'activate' THEN 2 WHEN 'evolve' THEN 3 WHEN 'demote' THEN 4
    WHEN 'revert' THEN 5 ELSE 6 END, core_rid, facet, actor, reason, text_before_rid, text_after_rid, etag_before, etag_after
    FROM identity_log";

pub fn identity_log(c: &Connection, q: &IdentityQuery) -> Result<Vec<IdentityLogRow>, StoreError> {
    let mut wh = vec!["1 = 1".to_string()];
    let mut vals: Vec<rusqlite::types::Value> = Vec::new();
    if let Some(s) = q.since {
        wh.push("at >= ?".into());
        vals.push(s.into());
    }
    if let Some(b) = q.before {
        wh.push("seq < ?".into());
        vals.push((b as i64).into());
    }
    if let Some(f) = q.from {
        wh.push("seq >= ?".into());
        vals.push((f as i64).into());
    }
    if let Some(u) = q.until {
        wh.push("at <= ?".into());
        vals.push(u.into());
    }
    if !q.facets.is_empty() {
        wh.push(format!(
            "facet IN ({})",
            q.facets.iter().map(|f| f.as_int().to_string()).collect::<Vec<_>>().join(",")
        ));
    }
    if !q.kinds.is_empty() {
        wh.push(format!(
            "change IN ({})",
            q.kinds.iter().map(|k| format!("'{}'", k.word())).collect::<Vec<_>>().join(",")
        ));
    }
    let limit = if q.limit == 0 { u32::MAX } else { q.limit };
    let sql = format!("{LOG} WHERE {} ORDER BY seq DESC LIMIT {limit}", wh.join(" AND "));
    let mut st = c.prepare_cached(&sql).map_err(|e| err("identity_log", e))?;
    let rows = st
        .query_map(rusqlite::params_from_iter(vals), log_row)
        .and_then(|it| it.collect::<Result<Vec<_>, _>>())
        .map_err(|e| err("identity_log", e))?;
    rows.into_iter().collect()
}

pub fn identity_change(c: &Connection, seq: u64) -> Result<Option<IdentityLogRow>, StoreError> {
    let mut st = c
        .prepare_cached(&format!("{LOG} WHERE seq = ?"))
        .map_err(|e| err("identity_log", e))?;
    let row = st.query_row([seq as i64], log_row).optional().map_err(|e| err("identity_log", e))?;
    row.transpose()
}

pub fn log_identity(c: &Connection, row: &NewIdentityLog, lineage: &[LineageRow]) -> Result<u64, StoreError> {
    c.execute(
        "INSERT INTO identity_log(at, change, core_rid, facet, actor, reason, text_before_rid, text_after_rid, etag_before, etag_after)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        params![
            row.at,
            row.change.word(),
            row.core.map(|x| x.0 as i64),
            row.facet.as_int(),
            row.actor,
            row.reason,
            row.text_before.map(|x| x.0 as i64),
            row.text_after.map(|x| x.0 as i64),
            row.etag_before,
            row.etag_after
        ],
    )
    .map_err(|e| err("log_identity", e))?;
    let seq = c.last_insert_rowid();
    put_lineage(c, seq as u64, lineage)?;
    Ok(seq as u64)
}

pub fn put_lineage(c: &Connection, seq: u64, lineage: &[LineageRow]) -> Result<(), StoreError> {
    for l in lineage {
        c.execute(
            "INSERT OR REPLACE INTO identity_lineage(change_seq, memory_id, role, weight, raw, trust, trigger)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
            params![
                seq as i64,
                l.memory_id.hyphenated(),
                l.role as i64,
                f64::from(l.weight),
                f64::from(l.raw),
                l.trust.as_int(),
                l.trigger
            ],
        )
        .map_err(|e| err("put_lineage", e))?;
    }
    Ok(())
}

pub fn identity_lineage(c: &Connection, seq: u64) -> Result<Vec<LineageRow>, StoreError> {
    let mut st = c
        .prepare_cached(
            "SELECT memory_id, role, weight, raw, trust, trigger FROM identity_lineage WHERE change_seq = ?
             ORDER BY role DESC, weight DESC, memory_id",
        )
        .map_err(|e| err("identity_lineage", e))?;
    let raw = st
        .query_map([seq as i64], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, f64>(2)?,
                r.get::<_, f64>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, bool>(5)?,
            ))
        })
        .and_then(|it| it.collect::<Result<Vec<_>, _>>())
        .map_err(|e| err("identity_lineage", e))?;
    raw.into_iter()
        .map(|(id, role, weight, rawv, trust, trigger)| {
            Ok(LineageRow {
                memory_id: Uuid::parse(&id).ok_or_else(|| integrity("lineage id"))?,
                role: LineageRole::from_int(role).ok_or_else(|| integrity("lineage role"))?,
                weight: weight as f32,
                raw: rawv as f32,
                trust: Trust::from_int(trust).ok_or_else(|| integrity("lineage trust"))?,
                trigger,
            })
        })
        .collect()
}

fn emotions_json(e: &[u32; 7]) -> String {
    format!("[{}]", e.iter().map(u32::to_string).collect::<Vec<_>>().join(","))
}

fn parse_emotions(s: &str) -> [u32; 7] {
    let mut out = [0u32; 7];
    for (i, n) in s.trim_matches(['[', ']']).split(',').take(7).enumerate() {
        out[i] = n.trim().parse().unwrap_or(0);
    }
    out
}

pub fn entity_stats(c: &Connection, node: NodeRid) -> Result<Option<EntityStats>, StoreError> {
    c.query_row(
        "SELECT mentions, interactions, first_at, last_at, valence_sum, valence_n, salience_max, emotions, feedback_pos, feedback_neg
         FROM entity_stats WHERE node_rid = ?",
        [node.0 as i64],
        |r| {
            Ok(EntityStats {
                mentions: r.get::<_, i64>(0)? as u32,
                interactions: r.get::<_, i64>(1)? as u32,
                first_at: r.get(2)?,
                last_at: r.get(3)?,
                valence_sum: r.get::<_, f64>(4)? as f32,
                valence_n: r.get::<_, i64>(5)? as u32,
                salience_max: r.get::<_, f64>(6)? as f32,
                emotions: parse_emotions(&r.get::<_, String>(7)?),
                feedback_pos: r.get::<_, i64>(8)? as u32,
                feedback_neg: r.get::<_, i64>(9)? as u32,
            })
        },
    )
    .optional()
    .map_err(|e| err("entity_stats", e))
}

pub fn put_entity_stats(c: &Connection, deltas: &[EntityStatsDelta]) -> Result<(), StoreError> {
    for d in deltas {
        let mut s = entity_stats(c, d.node)?.unwrap_or_default();
        s.add(&d.delta);
        c.execute(
            "INSERT INTO entity_stats(node_rid, mentions, interactions, first_at, last_at, valence_sum, valence_n, salience_max,
               emotions, feedback_pos, feedback_neg)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(node_rid) DO UPDATE SET mentions = excluded.mentions, interactions = excluded.interactions,
               first_at = excluded.first_at, last_at = excluded.last_at, valence_sum = excluded.valence_sum,
               valence_n = excluded.valence_n, salience_max = excluded.salience_max, emotions = excluded.emotions,
               feedback_pos = excluded.feedback_pos, feedback_neg = excluded.feedback_neg",
            params![
                d.node.0 as i64,
                i64::from(s.mentions),
                i64::from(s.interactions),
                s.first_at,
                s.last_at,
                f64::from(s.valence_sum),
                i64::from(s.valence_n),
                f64::from(s.salience_max),
                emotions_json(&s.emotions),
                i64::from(s.feedback_pos),
                i64::from(s.feedback_neg)
            ],
        )
        .map_err(|e| err("put_entity_stats", e))?;
    }
    Ok(())
}
