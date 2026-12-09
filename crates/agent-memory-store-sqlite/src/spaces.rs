//! Embedding spaces (storage §6): the row a space is registered with.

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
