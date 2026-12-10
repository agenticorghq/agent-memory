//! C4: the `sources` table (storage §3.6): one row per document or file the agent read.

use agent_memory_core::ports::Uuid;
use agent_memory_core::storage::*;
use rusqlite::{params, Connection, OptionalExtension, Row};

use crate::rows::err;

const SELECT: &str = "SELECT rid, id, ref, node_rid, uri, kind, version, content_hash, authority, rule_policy,
  asserted_by, state, reads, first_read_at, last_read_at FROM sources";

fn row(r: &Row<'_>) -> rusqlite::Result<Source> {
    let id: String = r.get(1)?;
    let kind: String = r.get(5)?;
    let authority = match r.get::<_, i64>(8)? {
        2 => SourceAuthority::Admin,
        1 => SourceAuthority::System,
        _ => SourceAuthority::None,
    };
    Ok(Source {
        rid: SourceRid(r.get::<_, i64>(0)? as u64),
        id: Uuid::parse(&id).ok_or_else(|| rusqlite::Error::InvalidColumnType(1, "id".into(), rusqlite::types::Type::Text))?,
        r#ref: r.get(2)?,
        node: NodeRid(r.get::<_, i64>(3)? as u64),
        uri: r.get(4)?,
        kind: SourceKind::from_word(&kind).unwrap_or(SourceKind::Other),
        version: r.get(6)?,
        content_hash: r.get(7)?,
        authority,
        rule_policy: r.get::<_, i64>(9)? as u8,
        asserted_by: r.get(10)?,
        state: r.get::<_, i64>(11)? as u8,
        reads: r.get::<_, i64>(12)? as u32,
        first_read_at: r.get(13)?,
        last_read_at: r.get(14)?,
    })
}

pub fn by_uri(c: &Connection, uri: &str) -> Result<Option<Source>, StoreError> {
    c.prepare_cached(&format!("{SELECT} WHERE uri = ?1"))
        .and_then(|mut st| st.query_row([uri], row).optional())
        .map_err(|e| err("source_by_uri", e))
}

pub fn by_ref(c: &Connection, short: &str) -> Result<Vec<Source>, StoreError> {
    let mut st = c
        .prepare_cached(&format!("{SELECT} WHERE ref = ?1 ORDER BY rid"))
        .map_err(|e| err("source_by_ref", e))?;
    let rows = st
        .query_map([short], row)
        .and_then(|it| it.collect::<Result<Vec<_>, _>>())
        .map_err(|e| err("source_by_ref", e))?;
    Ok(rows)
}

pub fn chunks(c: &Connection, source: SourceRid) -> Result<Vec<SourceChunk>, StoreError> {
    let mut st = c
        .prepare_cached("SELECT anchor, hash, seen_version, state FROM source_chunks WHERE source_rid = ?1 ORDER BY anchor")
        .map_err(|e| err("source_chunks", e))?;
    let rows = st
        .query_map([source.0 as i64], |r| {
            Ok(SourceChunk {
                anchor: r.get(0)?,
                hash: r.get(1)?,
                seen_version: r.get(2)?,
                state: r.get::<_, i64>(3)? as u8,
            })
        })
        .and_then(|it| it.collect::<Result<Vec<_>, _>>())
        .map_err(|e| err("source_chunks", e))?;
    Ok(rows)
}

pub fn put_chunks(c: &Connection, source: SourceRid, chunks: &[SourceChunk]) -> Result<(), StoreError> {
    let mut st = c
        .prepare_cached(
            "INSERT INTO source_chunks(source_rid, anchor, hash, seen_version, state) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(source_rid, anchor) DO UPDATE SET hash = excluded.hash, seen_version = excluded.seen_version,
               state = excluded.state",
        )
        .map_err(|e| err("put_source_chunks", e))?;
    for ch in chunks {
        st.execute(params![source.0 as i64, ch.anchor, ch.hash, ch.seen_version, i64::from(ch.state)])
            .map_err(|e| err("put_source_chunks", e))?;
    }
    Ok(())
}

pub fn by_node(c: &Connection, node: NodeRid) -> Result<Vec<Source>, StoreError> {
    let mut st = c
        .prepare_cached(&format!("{SELECT} WHERE node_rid = ?1 ORDER BY rid"))
        .map_err(|e| err("sources_of_node", e))?;
    let rows = st
        .query_map([node.0 as i64], row)
        .and_then(|it| it.collect::<Result<Vec<_>, _>>())
        .map_err(|e| err("sources_of_node", e))?;
    Ok(rows)
}

pub fn by_rids(c: &Connection, rids: &[SourceRid]) -> Result<Vec<Source>, StoreError> {
    let mut out = Vec::new();
    let mut st = c
        .prepare_cached(&format!("{SELECT} WHERE rid = ?1"))
        .map_err(|e| err("sources", e))?;
    let mut sorted: Vec<SourceRid> = rids.to_vec();
    sorted.sort();
    sorted.dedup();
    for r in sorted {
        if let Some(s) = st.query_row([r.0 as i64], row).optional().map_err(|e| err("sources", e))? {
            out.push(s);
        }
    }
    Ok(out)
}

pub fn put(c: &Connection, s: &Source) -> Result<SourceRid, StoreError> {
    let rid: i64 = c
        .prepare_cached(
            "INSERT INTO sources(id, ref, node_rid, uri, kind, version, content_hash, authority, rule_policy, asserted_by,
               state, reads, first_read_at, last_read_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
             ON CONFLICT(uri) DO UPDATE SET version = excluded.version, content_hash = excluded.content_hash,
               authority = excluded.authority, rule_policy = excluded.rule_policy, asserted_by = excluded.asserted_by,
               state = excluded.state, reads = excluded.reads, last_read_at = excluded.last_read_at
             RETURNING rid",
        )
        .and_then(|mut st| {
            st.query_row(
                params![
                    s.id.hyphenated(),
                    s.r#ref,
                    s.node.0 as i64,
                    s.uri,
                    s.kind.word(),
                    s.version,
                    s.content_hash,
                    s.authority as i64,
                    i64::from(s.rule_policy),
                    s.asserted_by,
                    i64::from(s.state),
                    i64::from(s.reads),
                    s.first_read_at,
                    s.last_read_at
                ],
                |r| r.get(0),
            )
        })
        .map_err(|e| err("put_source", e))?;
    Ok(SourceRid(rid as u64))
}
