//! Durable operation receipts and idempotent replay.

use agent_memory_core::storage::*;
use rusqlite::{params, Connection, OptionalExtension};

use crate::{json, rows::err};

pub fn append(c: &Connection, e: &OpsEntry) -> Result<Revision, StoreError> {
    let (key, hash, response) = match (e.idempotency_key.as_deref(), e.input_hash.as_deref(), e.response.as_deref()) {
        (Some(key), Some(hash), Some(response)) => (Some(key), Some(hash), Some(response)),
        _ => (None, None, None),
    };
    let seq: i64 = c
        .prepare_cached(
            "INSERT INTO ops_log(at, op, caller, session_id, affected, idempotency_key, input_hash, result, response)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING seq",
        )
        .and_then(|mut st| {
            st.query_row(
                params![
                    e.at,
                    e.op,
                    e.caller,
                    e.session,
                    json::array(&e.affected),
                    key,
                    hash,
                    e.result,
                    response
                ],
                |r| r.get(0),
            )
        })
        .map_err(|e| err("append_ops", e))?;
    Ok(Revision(seq as u64))
}

pub fn idempotent_response(c: &Connection, caller: &str, key: &str) -> Result<Option<StoredResponse>, StoreError> {
    let row = c
        .prepare_cached("SELECT input_hash, response, seq, at FROM ops_log WHERE caller = ? AND idempotency_key = ?")
        .and_then(|mut s| {
            s.query_row(params![caller, key], |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, Option<Vec<u8>>>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            })
        })
        .optional()
        .map_err(|e| err("idempotent_response", e))?;
    Ok(match row {
        Some((Some(hash), Some(resp), seq, at)) => Some(StoredResponse {
            input_hash: hash,
            response: resp,
            revision: Revision(seq as u64),
            at,
        }),
        _ => None,
    })
}
