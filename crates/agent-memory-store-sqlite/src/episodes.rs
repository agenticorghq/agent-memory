//! Episodes, their messages and the evidence tables (ingestion §4, §7; migration 0002).

use agent_memory_core::model::enums::Trust;
use agent_memory_core::ports::Uuid;
use agent_memory_core::storage::*;
use rusqlite::{params, Connection, OptionalExtension};

use crate::rows::{err, integrity};

fn trust(i: i64) -> Result<Trust, StoreError> {
    Trust::from_int(i).ok_or_else(|| integrity("trust"))
}

pub fn session_episodes(c: &Connection, session: &str, limit: u32) -> Result<Vec<EpisodeRid>, StoreError> {
    let mut st = c
        .prepare_cached(
            "SELECT e.rid FROM episodes e JOIN sessions s ON s.rid = e.session_rid
             WHERE s.id = ?1 AND e.purged_at IS NULL
             ORDER BY e.occurred_at DESC, e.rid DESC LIMIT ?2",
        )
        .map_err(|e| err("session_episodes", e))?;
    st.query_map(params![session, limit as i64], |r| Ok(EpisodeRid(r.get::<_, i64>(0)? as u64)))
        .and_then(|it| it.collect())
        .map_err(|e| err("session_episodes", e))
}

pub fn episode(c: &Connection, rid: EpisodeRid) -> Result<Option<(Episode, Vec<EpisodeMessage>)>, StoreError> {
    let row = c
        .query_row(
            "SELECT e.id, e.ref, (SELECT id FROM sessions WHERE rid = e.session_rid), e.trajectory_id, e.created_by,
                    e.min_trust, e.bytes, e.occurred_at, e.recorded_at, e.state, e.extracted_at
             FROM episodes e WHERE e.rid = ?",
            [rid.0 as i64],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, i64>(6)?,
                    r.get::<_, i64>(7)?,
                    r.get::<_, i64>(8)?,
                    r.get::<_, i64>(9)?,
                    r.get::<_, Option<i64>>(10)?,
                ))
            },
        )
        .optional()
        .map_err(|e| err("episode", e))?;
    let Some((id, r#ref, session, trajectory, created_by, min_trust, bytes, occurred_at, recorded_at, state, extracted_at)) = row else {
        return Ok(None);
    };
    let ep = Episode {
        rid,
        id: Uuid::parse(&id).ok_or_else(|| integrity("episode id"))?,
        r#ref,
        session,
        trajectory,
        created_by,
        min_trust: trust(min_trust)?,
        bytes: bytes as u64,
        occurred_at,
        recorded_at,
        state: EpisodeState::from_int(state).ok_or_else(|| integrity("episode state"))?,
        extracted_at,
    };
    let mut st = c
        .prepare_cached("SELECT seq, role, source, name, text, injected FROM episode_messages WHERE episode_rid = ? ORDER BY seq")
        .map_err(|e| err("episode", e))?;
    type Row = (i64, String, i64, Option<String>, String, i64);
    let rows: Vec<Row> = st
        .query_map([rid.0 as i64], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?))
        })
        .and_then(|it| it.collect())
        .map_err(|e| err("episode", e))?;
    let mut links = c
        .prepare_cached("SELECT seq, memory_rid FROM episode_message_memories WHERE episode_rid = ? ORDER BY seq, memory_rid")
        .map_err(|e| err("episode", e))?;
    let links: Vec<(i64, i64)> = links
        .query_map([rid.0 as i64], |r| Ok((r.get(0)?, r.get(1)?)))
        .and_then(|it| it.collect())
        .map_err(|e| err("episode", e))?;
    let mut messages = Vec::with_capacity(rows.len());
    for (seq, role, source, name, text, injected) in rows {
        messages.push(EpisodeMessage {
            seq: seq as u32,
            role,
            source: trust(source)?,
            name,
            text,
            memories: links.iter().filter(|l| l.0 == seq).map(|l| MemRid(l.1 as u64)).collect(),
            injected: injected != 0,
        });
    }
    Ok(Some((ep, messages)))
}

pub fn episode_by_id(c: &Connection, id: &Uuid) -> Result<Option<EpisodeRid>, StoreError> {
    c.query_row("SELECT rid FROM episodes WHERE id = ?", [id.hyphenated()], |r| r.get::<_, i64>(0))
        .optional()
        .map(|o| o.map(|r| EpisodeRid(r as u64)))
        .map_err(|e| err("episode_by_id", e))
}

fn evidence_rows(c: &Connection, op: &str, sql: &str, p: impl rusqlite::Params) -> Result<Vec<Evidence>, StoreError> {
    let mut st = c.prepare_cached(sql).map_err(|e| err(op, e))?;
    let rows = st
        .query_map(p, |r| {
            Ok(Evidence {
                memory: MemRid(r.get::<_, i64>(0)? as u64),
                episode: EpisodeRid(r.get::<_, i64>(1)? as u64),
                seq: r.get::<_, i64>(2)? as u32,
            })
        })
        .and_then(|it| it.collect())
        .map_err(|e| err(op, e))?;
    Ok(rows)
}

pub fn evidence_of(c: &Connection, memories: &[MemRid]) -> Result<Vec<Evidence>, StoreError> {
    let mut out = Vec::new();
    for m in memories {
        out.extend(evidence_rows(
            c,
            "evidence_of",
            "SELECT memory_rid, episode_rid, seq FROM memory_evidence WHERE memory_rid = ? ORDER BY episode_rid, seq",
            [m.0 as i64],
        )?);
    }
    Ok(out)
}

pub fn linked_messages_of(c: &Connection, memories: &[MemRid]) -> Result<Vec<Evidence>, StoreError> {
    let mut out = Vec::new();
    for m in memories {
        out.extend(evidence_rows(
            c,
            "linked_messages_of",
            "SELECT memory_rid, episode_rid, seq FROM episode_message_memories WHERE memory_rid = ? ORDER BY episode_rid, seq",
            [m.0 as i64],
        )?);
    }
    Ok(out)
}

pub fn message_rows(c: &Connection, episode: EpisodeRid) -> Result<Vec<(u32, u64)>, StoreError> {
    c.prepare_cached("SELECT seq, rid FROM episode_messages WHERE episode_rid = ? ORDER BY seq")
        .and_then(|mut st| {
            st.query_map([episode.0 as i64], |r| Ok((r.get::<_, i64>(0)? as u32, r.get::<_, i64>(1)? as u64)))?
                .collect()
        })
        .map_err(|e| err("message_rows", e))
}

pub fn memories_from_messages(c: &Connection, authors: &[NodeRid], message_rows: &[u64]) -> Result<Vec<MemRid>, StoreError> {
    let sql = |column: &str| {
        format!(
            "WITH messages AS (SELECT episode_rid, seq FROM episode_messages WHERE {column} = ?)
             SELECT memory_rid FROM memory_evidence JOIN messages USING (episode_rid, seq)
             UNION
             SELECT memory_rid FROM episode_message_memories JOIN messages USING (episode_rid, seq)"
        )
    };
    of_messages(c, authors, message_rows, sql)
}

pub fn memories_heard_with(c: &Connection, authors: &[NodeRid], message_rows: &[u64]) -> Result<Vec<MemRid>, StoreError> {
    let sql = |column: &str| {
        format!(
            "SELECT DISTINCT memory_rid FROM memory_evidence
             WHERE episode_rid IN (SELECT episode_rid FROM episode_messages WHERE {column} = ?)"
        )
    };
    of_messages(c, authors, message_rows, sql)
}

/// The memories that a query finds for the messages of these authors and for these messages, by the column to compare.
fn of_messages(c: &Connection, authors: &[NodeRid], message_rows: &[u64], sql: impl Fn(&str) -> String) -> Result<Vec<MemRid>, StoreError> {
    let mut memories = std::collections::BTreeSet::new();
    for (column, ids) in [
        ("author_rid", authors.iter().map(|r| r.0).collect::<Vec<_>>()),
        ("rid", message_rows.to_vec()),
    ] {
        if ids.is_empty() {
            continue;
        }
        let mut st = c.prepare_cached(&sql(column)).map_err(|e| err("memories_from_messages", e))?;
        for id in ids {
            let rows = st
                .query_map([id as i64], |r| r.get::<_, i64>(0).map(|id| MemRid(id as u64)))
                .map_err(|e| err("memories_from_messages", e))?;
            for row in rows {
                memories.insert(row.map_err(|e| err("memories_from_messages", e))?);
            }
        }
    }
    Ok(memories.into_iter().collect())
}

pub fn evidence_in(c: &Connection, episode: EpisodeRid) -> Result<Vec<Evidence>, StoreError> {
    evidence_rows(
        c,
        "evidence_in",
        "SELECT memory_rid, episode_rid, seq FROM memory_evidence WHERE episode_rid = ? ORDER BY memory_rid, seq",
        [episode.0 as i64],
    )
}

pub fn put_episode(c: &Connection, e: &NewEpisode) -> Result<EpisodeRid, StoreError> {
    let x = &e.episode;
    let rid: i64 = c
        .prepare_cached(
            "INSERT INTO episodes(id, ref, session_rid, trajectory_id, created_by, min_trust, bytes, occurred_at, recorded_at, state, extracted_at)
             VALUES (?1, ?2, (SELECT rid FROM sessions WHERE id = ?3), ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) RETURNING rid",
        )
        .and_then(|mut st| {
            st.query_row(
                params![
                    x.id.hyphenated(),
                    x.r#ref,
                    x.session,
                    x.trajectory,
                    x.created_by,
                    x.min_trust.as_int(),
                    x.bytes as i64,
                    x.occurred_at,
                    x.recorded_at,
                    x.state as i64,
                    x.extracted_at
                ],
                |r| r.get(0),
            )
        })
        .map_err(|e| err("put_episode", e))?;
    for m in &e.messages {
        let hash = agent_memory_core::model::thread::message_hash(&m.role, &m.text);
        c.prepare_cached(
            "INSERT INTO episode_messages(episode_rid, seq, role, source, name, text, injected, hash) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .and_then(|mut st| {
            st.execute(params![
                rid,
                i64::from(m.seq),
                m.role,
                m.source.as_int(),
                m.name,
                m.text,
                i64::from(m.injected),
                hash
            ])
        })
        .map_err(|e| err("put_episode", e))?;
        for mem in &m.memories {
            c.prepare_cached("INSERT OR IGNORE INTO episode_message_memories(episode_rid, seq, memory_rid) VALUES (?, ?, ?)")
                .and_then(|mut st| st.execute(params![rid, i64::from(m.seq), mem.0 as i64]))
                .map_err(|e| err("put_episode", e))?;
        }
    }
    Ok(EpisodeRid(rid as u64))
}

pub fn set_episode_state(c: &Connection, rid: EpisodeRid, state: EpisodeState, at: Option<Millis>) -> Result<(), StoreError> {
    c.prepare_cached("UPDATE episodes SET state = ?, extracted_at = COALESCE(?, extracted_at) WHERE rid = ?")
        .and_then(|mut st| st.execute(params![state as i64, at, rid.0 as i64]))
        .map_err(|e| err("set_episode_state", e))?;
    Ok(())
}

pub fn put_evidence(c: &Connection, memory: MemRid, episode: EpisodeRid, seqs: &[u32]) -> Result<(), StoreError> {
    for s in seqs {
        c.prepare_cached("INSERT OR IGNORE INTO memory_evidence(memory_rid, episode_rid, seq) VALUES (?, ?, ?)")
            .and_then(|mut st| st.execute(params![memory.0 as i64, episode.0 as i64, i64::from(*s)]))
            .map_err(|e| err("put_evidence", e))?;
    }
    Ok(())
}

pub fn lease_active(c: &Connection, job: JobRid, token: &str, now: Millis) -> Result<bool, StoreError> {
    c.prepare_cached("SELECT EXISTS(SELECT 1 FROM pipeline_jobs WHERE rid = ? AND state = 1 AND lease_token = ? AND lease_expires_at > ?)")
        .and_then(|mut st| st.query_row(params![job.0 as i64, token, now], |r| r.get(0)))
        .map_err(|e| err("lease_active", e))
}

pub fn renew_lease(c: &Connection, job: JobRid, token: &str, now: Millis, lease: Millis) -> Result<Option<Millis>, StoreError> {
    let n = c
        .prepare_cached(
            "UPDATE pipeline_jobs SET lease_expires_at = ? WHERE rid = ? AND state = 1 AND lease_token = ? AND lease_expires_at > ?",
        )
        .and_then(|mut st| st.execute(params![now + lease, job.0 as i64, token, now]))
        .map_err(|e| err("renew_lease", e))?;
    Ok((n > 0).then_some(now + lease))
}

pub fn leased_job(c: &Connection, job: JobRid) -> Result<Option<Lease>, StoreError> {
    let row: Option<(i64, String, i64, Option<String>)> = c
        .query_row(
            "SELECT kind, target, attempts, lease_token FROM pipeline_jobs WHERE rid = ? AND state = 1",
            [job.0 as i64],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()
        .map_err(|e| err("leased_job", e))?;
    Ok(row.and_then(|(kind, target, attempts, token)| {
        Some(Lease {
            job,
            kind: JobKind::from_int(kind)?,
            target,
            token: token?,
            attempts: attempts as u32,
        })
    }))
}

/// The `store_meta` key of a job's payload (no migration: the table is a plain key-value store).
fn payload_key(job: JobRid) -> String {
    format!("job_payload:{}", job.0)
}

pub fn job_payload(c: &Connection, job: JobRid) -> Result<Option<String>, StoreError> {
    c.query_row("SELECT value FROM store_meta WHERE key = ?", [payload_key(job)], |r| r.get(0))
        .optional()
        .map_err(|e| err("job_payload", e))
}

pub fn set_job_payload(c: &Connection, job: JobRid, token: &str, payload: &str) -> Result<bool, StoreError> {
    let held: i64 = c
        .query_row(
            "SELECT count(*) FROM pipeline_jobs WHERE rid = ? AND state = 1 AND lease_token = ?",
            params![job.0 as i64, token],
            |r| r.get(0),
        )
        .map_err(|e| err("set_job_payload", e))?;
    if held == 0 {
        return Ok(false);
    }
    c.prepare_cached("INSERT INTO store_meta(key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value")
        .and_then(|mut st| st.execute(params![payload_key(job), payload]))
        .map_err(|e| err("set_job_payload", e))?;
    Ok(true)
}

pub fn clear_job_payload(c: &Connection, job: JobRid) -> Result<(), StoreError> {
    c.prepare_cached("DELETE FROM store_meta WHERE key = ?")
        .and_then(|mut st| st.execute([payload_key(job)]))
        .map_err(|e| err("clear_job_payload", e))?;
    Ok(())
}
