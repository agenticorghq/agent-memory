//! The vector side of a connection's reads (spaces, codes, vectors), kept apart from `read.rs`.

use std::sync::LazyLock;

use agent_memory_core::storage::*;
use rusqlite::{params, params_from_iter, OptionalExtension};

use crate::read::Reads;
use crate::rows::{err, marks};

const VECTOR_BY_RID: &str = "SELECT memory_rid, vec FROM memory_vectors WHERE rid = ? AND space_id = ?";
const SCORE_BATCH: usize = 128;
static SCORE_BATCH_SQL: LazyLock<String> = LazyLock::new(|| {
    // Keep seeks bounded by the candidates even when the planner prefers the space index.
    format!(
        "SELECT memory_rid, vec FROM memory_vectors NOT INDEXED WHERE space_id = ? AND rid IN ({}) ORDER BY rid",
        marks(SCORE_BATCH)
    )
});

impl Reads<'_> {
    pub fn spaces(&self) -> Result<Vec<EmbeddingSpace>, StoreError> {
        let mut st = self
            .0
            .prepare_cached(
                "SELECT id, name, model, weights_hash, dims, pooling, query_prefix, doc_prefix, max_tokens, code_center,
                        center_hash, state, created_at FROM embedding_spaces ORDER BY id",
            )
            .map_err(|e| err("spaces", e))?;
        let it = st
            .query_map([], |r| {
                Ok(EmbeddingSpace {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    model: r.get(2)?,
                    weights_hash: r.get(3)?,
                    dims: r.get::<_, i64>(4)? as u32,
                    pooling: r.get(5)?,
                    query_prefix: r.get(6)?,
                    doc_prefix: r.get(7)?,
                    max_tokens: r.get::<_, i64>(8)? as u32,
                    code_center: f32_from_bytes(&r.get::<_, Vec<u8>>(9)?),
                    center_hash: r.get(10)?,
                    state: SpaceState::from_word(&r.get::<_, String>(11)?).unwrap_or(SpaceState::Retiring),
                    created_at: r.get(12)?,
                })
            })
            .map_err(|e| err("spaces", e))?;
        it.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| err("spaces", e))
    }

    pub fn codes(&self, space: SpaceId) -> Result<Vec<CodeRow>, StoreError> {
        let mut st = self
            .0
            .prepare_cached("SELECT rid, code, flags FROM memory_codes WHERE space_id = ? ORDER BY rid")
            .map_err(|e| err("codes", e))?;
        let it = st
            .query_map([space], |r| {
                Ok(CodeRow {
                    rid: VecRid(r.get::<_, i64>(0)? as u64),
                    code: r.get(1)?,
                    flags: r.get::<_, i64>(2)? as u8,
                })
            })
            .map_err(|e| err("codes", e))?;
        it.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| err("codes", e))
    }

    /// [`Reads::codes`] without a row allocated: each row's code is lent to `f`, in `rid` order;
    /// from the space's snapshot file and the changes since when it is usable (round 45,
    /// [`crate::code_snapshot`]), else from the table.
    pub fn scan_codes(&self, space: SpaceId, f: &mut dyn FnMut(VecRid, &[u8], u8)) -> Result<(), StoreError> {
        if crate::code_snapshot::load(self.0, space, f)? {
            return Ok(());
        }
        self.scan_range(space, i64::MIN, i64::MAX, f)
    }

    /// The rows of `rid` in `[from, to)`, in order, on this connection.
    fn scan_range(&self, space: SpaceId, from: i64, to: i64, f: &mut dyn FnMut(VecRid, &[u8], u8)) -> Result<(), StoreError> {
        let mut st = self
            .0
            .prepare_cached("SELECT rid, code, flags FROM memory_codes WHERE space_id = ?1 AND rid >= ?2 AND rid < ?3 ORDER BY rid")
            .map_err(|e| err("codes", e))?;
        let mut rows = st.query(params![space, from, to]).map_err(|e| err("codes", e))?;
        while let Some(r) = rows.next().map_err(|e| err("codes", e))? {
            let rid = VecRid(r.get::<_, i64>(0).map_err(|e| err("codes", e))? as u64);
            let code = r
                .get_ref(1)
                .and_then(|v| v.as_blob().map_err(Into::into))
                .map_err(|e| err("codes", e))?;
            let flags = r.get::<_, i64>(2).map_err(|e| err("codes", e))? as u8;
            f(rid, code, flags);
        }
        Ok(())
    }

    pub fn codes_of(&self, space: SpaceId, memories: &[MemRid]) -> Result<Vec<(MemRid, CodeRow)>, StoreError> {
        let mut st = self
            .0
            .prepare_cached(
                "SELECT c.rid, c.code, c.flags FROM memory_vectors v JOIN memory_codes c ON c.space_id = v.space_id AND c.rid = v.rid
                 WHERE v.space_id = ? AND v.memory_rid = ?",
            )
            .map_err(|e| err("codes_of", e))?;
        let mut out = Vec::new();
        for m in memories {
            let row = st
                .query_row(params![space, m.0 as i64], |r| {
                    Ok(CodeRow {
                        rid: VecRid(r.get::<_, i64>(0)? as u64),
                        code: r.get(1)?,
                        flags: r.get::<_, i64>(2)? as u8,
                    })
                })
                .optional()
                .map_err(|e| err("codes_of", e))?;
            if let Some(row) = row {
                out.push((*m, row));
            }
        }
        Ok(out)
    }

    pub fn vectors(&self, space: SpaceId, rids: &[VecRid]) -> Result<Vec<VectorRow>, StoreError> {
        let mut st = self.0.prepare_cached(VECTOR_BY_RID).map_err(|e| err("vectors", e))?;
        let mut out = Vec::with_capacity(rids.len());
        for rid in rids {
            let row = st
                .query_row(params![rid.0 as i64, space], |r| {
                    Ok(VectorRow {
                        rid: *rid,
                        memory: MemRid(r.get::<_, i64>(0)? as u64),
                        vec: f32_from_bytes(&r.get::<_, Vec<u8>>(1)?),
                    })
                })
                .optional()
                .map_err(|e| err("vectors", e))?;
            out.extend(row);
        }
        Ok(out)
    }

    pub fn score_vectors(&self, space: SpaceId, rids: &[VecRid], query: &[f32]) -> Result<Vec<(MemRid, f32)>, StoreError> {
        let error = |e| err("score_vectors", e);
        let score = |row: &rusqlite::Row<'_>| {
            let memory = MemRid(row.get::<_, i64>(0)? as u64);
            let bytes = row.get_ref(1)?.as_blob()?;
            let dot = bytes
                .as_chunks::<4>()
                .0
                .iter()
                .zip(query)
                .map(|(c, q)| f32::from_le_bytes([c[0], c[1], c[2], c[3]]) * q)
                .sum::<f32>();
            Ok((memory, dot))
        };
        let mut out = Vec::with_capacity(rids.len());
        if rids.is_empty() {
            return Ok(out);
        }
        // IN returns each row once in SQL's signed rid order. Point lookups preserve order and
        // duplicates for other callers, and avoid a batch for a single candidate.
        if rids.len() == 1 || !rids.windows(2).all(|pair| (pair[0].0 as i64) < (pair[1].0 as i64)) {
            let mut st = self.0.prepare_cached(VECTOR_BY_RID).map_err(error)?;
            for rid in rids {
                out.extend(st.query_row(params![rid.0 as i64, space], score).optional().map_err(error)?);
            }
        } else {
            let mut st = self.0.prepare_cached(&SCORE_BATCH_SQL).map_err(error)?;
            for chunk in rids.chunks(SCORE_BATCH) {
                // Pad the last query with NULL so all batches share one cached statement.
                let keys = chunk.iter().map(|rid| Some(rid.0 as i64));
                let binds = std::iter::once(Some(space))
                    .chain(keys)
                    .chain(std::iter::repeat_n(None, SCORE_BATCH - chunk.len()));
                for row in st.query_map(params_from_iter(binds), score).map_err(error)? {
                    out.push(row.map_err(error)?);
                }
            }
        }
        Ok(out)
    }
}
