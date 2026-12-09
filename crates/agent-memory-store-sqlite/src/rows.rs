//! Row mapping between the schema (storage §7.4) and the model: enumerations as integers, ids as
//! hyphenated text, `text_hash` as the bits of an `i64`, tags and link hints as JSON.

use agent_memory_core::model::enums::*;
use agent_memory_core::ports::Uuid;
use agent_memory_core::storage::*;
use rusqlite::{Connection, Row};

use crate::json;

/// The `subject_rid`, `predicate` and `object_rid` values of a claim edge (all null for none).
pub fn claim_values(claim: Option<&Claim>) -> [rusqlite::types::Value; 3] {
    use rusqlite::types::Value as V;
    match claim {
        Some(c) => [
            V::Integer(c.subject.0 as i64),
            V::Text(c.predicate.clone()),
            V::Integer(c.object.0 as i64),
        ],
        None => [V::Null, V::Null, V::Null],
    }
}

/// A storage error from SQLite; its message names the operation, never row content.
pub fn err(op: &str, e: rusqlite::Error) -> StoreError {
    use rusqlite::ErrorCode as C;
    let extended = match &e {
        rusqlite::Error::SqliteFailure(f, _) => f.extended_code,
        _ => 0,
    };
    let kind = match e.sqlite_error_code() {
        // SQLITE_CONSTRAINT_FOREIGNKEY: the row refers to one that does not exist.
        Some(C::ConstraintViolation) if extended == 787 => StoreErrorKind::NotFound,
        Some(C::DatabaseBusy) | Some(C::DatabaseLocked) => StoreErrorKind::Busy,
        Some(C::ConstraintViolation) => StoreErrorKind::Conflict,
        Some(C::DatabaseCorrupt) | Some(C::NotADatabase) => StoreErrorKind::Integrity,
        _ => StoreErrorKind::Io,
    };
    let code = e.sqlite_error_code().map(|c| format!("{c:?}")).unwrap_or_else(|| "rusqlite".into());
    StoreError::new(kind, format!("{op}: {code}"))
}

pub fn integrity(what: &str) -> StoreError {
    StoreError::new(StoreErrorKind::Integrity, format!("unexpected stored value: {what}"))
}

/// `?,?,?` for `n` parameters.
pub fn marks(n: usize) -> String {
    let mut s = "?,".repeat(n);
    s.pop();
    s
}

/// The parameters of an `IN` list.
pub fn ints<T: Copy + Into<i64>>(v: &[T]) -> Vec<rusqlite::types::Value> {
    v.iter().map(|x| rusqlite::types::Value::Integer((*x).into())).collect()
}

pub fn hash_to_db(h: u64) -> i64 {
    h as i64
}

pub fn hash_from_db(h: i64) -> u64 {
    h as u64
}

pub fn stored_kind(i: i64) -> Option<StoredKind> {
    Some(match i {
        1 => StoredKind::World,
        2 => StoredKind::Experience,
        3 => StoredKind::Opinion,
        4 => StoredKind::Observation,
        5 => StoredKind::Procedure,
        _ => return None,
    })
}

pub fn origin(i: i64) -> Option<Origin> {
    Some(match i {
        1 => Origin::Remember,
        2 => Origin::Capture,
        3 => Origin::Extracted,
        4 => Origin::Reflection,
        5 => Origin::Projection,
        6 => Origin::Import,
        7 => Origin::Manifest,
        8 => Origin::Admin,
        _ => return None,
    })
}

pub fn retired_reason(word: &str) -> Option<RetiredReason> {
    [
        RetiredReason::Retracted,
        RetiredReason::Aborted,
        RetiredReason::Evicted,
        RetiredReason::Deprecated,
        RetiredReason::Rewritten,
        RetiredReason::Merged,
    ]
    .into_iter()
    .find(|r| r.word() == word)
}

/// The schema's emotion column is 0 neutral, 1 joy ... 6 surprise; the model carries the wire
/// numbers (1 neutral, 2 joy ... 7 surprise, 0 = no label). Neutral and no label are one value.
pub fn emotion_to_db(wire: i32) -> i64 {
    i64::from(wire.saturating_sub(1).max(0))
}

/// The inverse of [`emotion_to_db`]: 0 stays "no label".
pub fn db_emotion(db: i64) -> i32 {
    if db <= 0 {
        0
    } else {
        db as i32 + 1
    }
}

/// `signals.channel` (storage §7.4).
pub fn channel(word: &str) -> Option<i64> {
    let all = [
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
    ];
    all.iter().position(|c| *c == word).map(|i| i as i64 + 1)
}

/// The memory columns, with the claim's node names, the pending triple, the session id and
/// whether a detail exists (in this order; see [`memory`]).
pub const MEMORY_SELECT: &str = "SELECT m.rid, m.id, m.ref, m.authority, m.kind, m.origin, m.trust, m.status,
  m.retired_reason, m.stage, m.tier, m.sensitivity, m.polarity, m.rule_scope, m.rule_key, m.text, m.text_hash,
  m.search_extra, m.subject_rid, m.predicate, m.object_rid, nsub.name, nobj.name, h.triple, m.confidence,
  m.stack, m.epoch, s.id, m.trajectory_id, m.supersedes_rid, m.valid_from, m.valid_to, m.recorded_at,
  m.retired_at, m.salience, m.valence, m.surprise, m.emotion, m.emotion2, m.tags, m.created_by,
  EXISTS (SELECT 1 FROM memory_details d WHERE d.memory_rid = m.rid), m.stale, m.row_version,
  m.source_rid, src.uri, m.source_anchor, m.source_hash
FROM memories m
LEFT JOIN memory_link_hints h ON h.memory_rid = m.rid
LEFT JOIN nodes nsub ON nsub.rid = m.subject_rid
LEFT JOIN nodes nobj ON nobj.rid = m.object_rid
LEFT JOIN sessions s ON s.rid = m.session_rid
LEFT JOIN sources src ON src.rid = m.source_rid";

fn opt<T>(v: Option<T>, what: &str) -> rusqlite::Result<T> {
    v.ok_or_else(|| rusqlite::Error::InvalidColumnType(0, what.to_string(), rusqlite::types::Type::Null))
}

/// Maps a row of [`MEMORY_SELECT`].
pub fn memory(r: &Row<'_>) -> rusqlite::Result<Memory> {
    let polarity: i64 = r.get(12)?;
    let subject_rid: Option<i64> = r.get(18)?;
    let predicate: Option<String> = r.get(19)?;
    let object_rid: Option<i64> = r.get(20)?;
    let triple = match (predicate, r.get::<_, Option<String>>(21)?, r.get::<_, Option<String>>(22)?) {
        (Some(p), Some(s), Some(o)) => Some(RawTriple {
            subject: s,
            predicate: p,
            object: o,
        }),
        _ => r
            .get::<_, Option<String>>(23)?
            .and_then(|t| json::parse_array(&t))
            .and_then(|v| match v.as_slice() {
                [s, p, o] => Some(RawTriple {
                    subject: s.clone(),
                    predicate: p.clone(),
                    object: o.clone(),
                }),
                _ => None,
            }),
    };
    let tags: String = r.get(39)?;
    let id: String = r.get(1)?;
    Ok(Memory {
        rid: MemRid(r.get::<_, i64>(0)? as u64),
        id: opt(Uuid::parse(&id), "id")?,
        r#ref: r.get(2)?,
        authority: opt(Authority::from_int(r.get(3)?), "authority")?,
        stored_kind: opt(stored_kind(r.get(4)?), "kind")?,
        origin: opt(origin(r.get(5)?), "origin")?,
        trust: opt(Trust::from_int(r.get(6)?), "trust")?,
        status: opt(Status::from_int(r.get(7)?), "status")?,
        retired_reason: r.get::<_, Option<String>>(8)?.and_then(|w| retired_reason(&w)),
        stage: opt(Stage::from_int(r.get(9)?), "stage")?,
        tier: opt(Tier::from_int(r.get(10)?), "tier")?,
        sensitivity: opt(Sensitivity::from_int(r.get(11)?), "sensitivity")?,
        polarity: Polarity::from_int(polarity),
        rule_scope: r.get::<_, Option<i64>>(13)?.and_then(RuleScope::from_int),
        rule_key: r.get(14)?,
        text: r.get(15)?,
        text_hash: hash_from_db(r.get(16)?),
        search_extra: r.get(17)?,
        triple,
        subject_rid: subject_rid.map(|x| NodeRid(x as u64)),
        object_rid: object_rid.map(|x| NodeRid(x as u64)),
        confidence: r.get::<_, f64>(24)? as f32,
        stack: r.get(25)?,
        epoch: r.get::<_, i64>(26)? as u32,
        session: r.get(27)?,
        trajectory: r.get(28)?,
        supersedes: r.get::<_, Option<i64>>(29)?.map(|x| MemRid(x as u64)),
        valid_from: r.get(30)?,
        valid_to: r.get(31)?,
        recorded_at: r.get(32)?,
        retired_at: r.get(33)?,
        appraisal: Appraisal {
            salience: r.get::<_, f64>(34)? as f32,
            valence: r.get::<_, f64>(35)? as f32,
            surprise: r.get::<_, f64>(36)? as f32,
            emotion: db_emotion(r.get::<_, i64>(37)?),
            emotion2: db_emotion(r.get::<_, i64>(38)?),
        },
        tags: json::parse_array(&tags).unwrap_or_default(),
        created_by: r.get(40)?,
        has_detail: r.get(41)?,
        source: match (
            r.get::<_, Option<i64>>(44)?,
            r.get::<_, Option<String>>(45)?,
            r.get::<_, Option<String>>(46)?,
        ) {
            (Some(s), Some(uri), Some(anchor)) => Some(agent_memory_core::model::source::MemSource {
                source: SourceRid(s as u64),
                uri,
                anchor,
                hash: r.get(47)?,
            }),
            _ => None,
        },
        stale: r.get(42)?,
        row_version: r.get::<_, i64>(43)? as u64,
    })
}

pub const NODE_SELECT: &str =
    "SELECT rid, id, ref, name, name_key, disambig, kind, is_self, summary, trust, created_at, updated_at FROM nodes";

/// Nodes by rid with their aliases and identities, in the order of `rids` (missing ones skipped).
pub fn nodes(c: &Connection, rids: &[NodeRid]) -> Result<Vec<Node>, StoreError> {
    let mut out = Vec::with_capacity(rids.len());
    for chunk in rids.chunks(500) {
        let ids: Vec<i64> = chunk.iter().map(|r| r.0 as i64).collect();
        let sql = format!("{NODE_SELECT} WHERE rid IN ({})", marks(ids.len()));
        let mut st = c.prepare_cached(&sql).map_err(|e| err("nodes", e))?;
        let rows = st
            .query_map(rusqlite::params_from_iter(ids.iter()), |r| {
                let id: String = r.get(1)?;
                Ok(Node {
                    rid: NodeRid(r.get::<_, i64>(0)? as u64),
                    id: opt(Uuid::parse(&id), "node id")?,
                    r#ref: r.get(2)?,
                    name: r.get(3)?,
                    name_key: r.get(4)?,
                    disambig: r.get(5)?,
                    kind: r.get(6)?,
                    is_self: r.get(7)?,
                    aliases: vec![],
                    identities: vec![],
                    summary: r.get(8)?,
                    trust: opt(Trust::from_int(r.get(9)?), "node trust")?,
                    created_at: r.get(10)?,
                    updated_at: r.get(11)?,
                })
            })
            .map_err(|e| err("nodes", e))?;
        let mut found: Vec<Node> = rows.collect::<rusqlite::Result<_>>().map_err(|e| err("nodes", e))?;
        let marks = marks(ids.len());
        let mut al = c
            .prepare_cached(&format!(
                "SELECT node_rid, alias FROM node_aliases WHERE node_rid IN ({marks}) ORDER BY node_rid, alias"
            ))
            .map_err(|e| err("node aliases", e))?;
        let aliases: Vec<(i64, String)> = al
            .query_map(rusqlite::params_from_iter(ids.iter()), |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(|e| err("node aliases", e))?
            .collect::<rusqlite::Result<_>>()
            .map_err(|e| err("node aliases", e))?;
        let mut idn = c
            .prepare_cached(&format!(
                "SELECT node_rid, namespace || ':' || external_id FROM node_identities WHERE node_rid IN ({marks}) ORDER BY node_rid, 2"
            ))
            .map_err(|e| err("node identities", e))?;
        let identities: Vec<(i64, String)> = idn
            .query_map(rusqlite::params_from_iter(ids.iter()), |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(|e| err("node identities", e))?
            .collect::<rusqlite::Result<_>>()
            .map_err(|e| err("node identities", e))?;
        for n in &mut found {
            let rid = n.rid.0 as i64;
            n.aliases = aliases.iter().filter(|a| a.0 == rid).map(|a| a.1.clone()).collect();
            n.identities = identities.iter().filter(|a| a.0 == rid).map(|a| a.1.clone()).collect();
        }
        for r in chunk {
            if let Some(i) = found.iter().position(|n| n.rid == *r) {
                out.push(found.swap_remove(i));
            }
        }
    }
    Ok(out)
}
