//! Embedding spaces (storage §6): the row a space is registered with, and the vectors and codes in it.

use agent_memory_core::storage::*;
use rusqlite::{params, Connection, OptionalExtension};

use crate::rows::err;

pub fn put_space(c: &Connection, s: &EmbeddingSpace) -> Result<SpaceId, StoreError> {
    let existing: Option<i64> = c
        .query_row("SELECT id FROM embedding_spaces WHERE name = ?", [&s.name], |r| r.get(0))
        .optional()
        .map_err(|e| err("put_space", e))?;
    if let Some(id) = existing {
        return Ok(id);
    }
    c.prepare_cached(
        "INSERT INTO embedding_spaces(name, model, weights_hash, dims, metric, pooling, query_prefix, doc_prefix,
               max_tokens, code_center, center_hash, state, created_at)
             VALUES (?, ?, ?, ?, 'cosine', ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .and_then(|mut st| {
        st.query_row(
            params![
                s.name,
                s.model,
                s.weights_hash,
                i64::from(s.dims),
                s.pooling,
                s.query_prefix,
                s.doc_prefix,
                i64::from(s.max_tokens),
                f32_bytes(&s.code_center),
                s.center_hash,
                s.state.word(),
                s.created_at
            ],
            |r| r.get(0),
        )
    })
    .map_err(|e| err("put_space", e))
}

/// Replaces the memories' vectors in the space; the flags of a code are its memory's.
pub fn put_vectors(c: &Connection, space: SpaceId, rows: &[VectorWrite]) -> Result<Vec<VecRid>, StoreError> {
    let e = |x| err("put_vectors", x);
    let known: Option<i64> = c
        .query_row("SELECT id FROM embedding_spaces WHERE id = ?", [space], |r| r.get(0))
        .optional()
        .map_err(e)?;
    if known.is_none() {
        return Err(StoreError::new(StoreErrorKind::NotFound, "unknown embedding space"));
    }
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let m = r.memory.0 as i64;
        c.prepare_cached("DELETE FROM memory_vectors WHERE space_id = ? AND memory_rid = ?")
            .and_then(|mut st| st.execute(params![space, m]))
            .map_err(e)?;
        let rid: i64 = c
            .prepare_cached("INSERT INTO memory_vectors(space_id, memory_rid, vec) VALUES (?, ?, ?) RETURNING rid")
            .and_then(|mut st| st.query_row(params![space, m, f32_bytes(&r.vec)], |x| x.get(0)))
            .map_err(e)?;
        c.prepare_cached(
            "INSERT INTO memory_codes(space_id, rid, code, flags)
             SELECT ?, ?, ?, tier | (status << 2) | ((valid_to IS NOT NULL) << 5) FROM memories WHERE rid = ?",
        )
        .and_then(|mut st| st.execute(params![space, rid, r.code, m]))
        .map_err(|x| err("put_vectors codes", x))?;
        out.push(VecRid(rid as u64));
    }
    Ok(out)
}

/// Takes the space out of use and deletes up to `max` of its vectors (their codes go with them); without any left, the
/// space goes too, with the copy of its codes beside the store.
pub fn drop_space(c: &Connection, space: SpaceId, max: u32) -> Result<bool, StoreError> {
    let e = |x| err("drop_space", x);
    let sql = "UPDATE embedding_spaces SET state = 'retiring' WHERE id = ? AND state <> 'retiring'";
    if c.execute(sql, [space]).map_err(e)? > 0 {
        // First of all, so that the deletes log nothing.
        crate::code_snapshot::remove(c, space)?;
    }
    c.prepare_cached("DELETE FROM memory_vectors WHERE rid IN (SELECT rid FROM memory_vectors WHERE space_id = ? LIMIT ?)")
        .and_then(|mut st| st.execute(params![space, i64::from(max)]))
        .map_err(e)?;
    let left: bool = c
        .query_row("SELECT EXISTS (SELECT 1 FROM memory_vectors WHERE space_id = ?)", [space], |r| {
            r.get(0)
        })
        .map_err(e)?;
    if left {
        return Ok(false);
    }
    c.execute("DELETE FROM embedding_spaces WHERE id = ?", [space]).map_err(e)?;
    crate::code_snapshot::remove(c, space)?;
    Ok(true)
}
