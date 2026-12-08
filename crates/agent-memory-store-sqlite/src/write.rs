//! The write transaction: the store's one writer connection inside `BEGIN IMMEDIATE`, a
//! `SAVEPOINT` per operation, and the commit split for design A (storage §7.3): a foreground
//! batch's `COMMIT` (with `synchronous = FULL`) is returned as a closure for the commit pool,
//! a background batch commits here with `NORMAL`.

use std::sync::Arc;

use agent_memory_core::storage::*;
use rusqlite::{params, Connection, OptionalExtension};

use crate::json;
use crate::read::{read_impl, Reads};
use crate::rows::{self, err};
use crate::store::WriterSlot;
use crate::walsync::WalStage;

pub struct SqliteWriteTxn {
    conn: Option<Connection>,
    slot: Arc<WriterSlot>,
    background: bool,
    next_sp: u64,
    /// Design B: a foreground batch commits `NORMAL` here and the stage syncs the WAL.
    stage: Option<Arc<WalStage>>,
}

impl SqliteWriteTxn {
    /// Opens the transaction on the writer connection taken from its slot.
    pub(crate) fn begin(
        conn: Connection,
        slot: Arc<WriterSlot>,
        background: bool,
        full: bool,
        stage: Option<Arc<WalStage>>,
    ) -> Result<Self, StoreError> {
        let sync = if full && !background { "FULL" } else { "NORMAL" };
        let r = conn.execute_batch(&format!("PRAGMA synchronous = {sync}; BEGIN IMMEDIATE"));
        if let Err(e) = r {
            slot.put(conn);
            return Err(err("begin", e));
        }
        Ok(Self {
            conn: Some(conn),
            slot,
            background,
            next_sp: 0,
            stage,
        })
    }

    fn c(&self) -> &Connection {
        match &self.conn {
            Some(c) => c,
            None => unreachable!("a write transaction is used only before its commit"),
        }
    }

    fn reads(&self) -> Reads<'_> {
        Reads(self.c())
    }

    fn exec(&self, op: &str, sql: &str, p: impl rusqlite::Params) -> Result<usize, StoreError> {
        let mut st = self.c().prepare_cached(sql).map_err(|e| err(op, e))?;
        st.execute(p).map_err(|e| err(op, e))
    }
}

impl Drop for SqliteWriteTxn {
    fn drop(&mut self) {
        if let Some(c) = self.conn.take() {
            let _ = c.execute_batch("ROLLBACK");
            self.slot.put(c);
        }
    }
}

read_impl!(SqliteWriteTxn);

fn tags_json(tags: &[String]) -> String {
    json::array(tags)
}

impl WriteTxn for SqliteWriteTxn {
    fn savepoint(&mut self) -> Result<Savepoint, StoreError> {
        self.next_sp += 1;
        let n = self.next_sp;
        self.c()
            .execute_batch(&format!("SAVEPOINT sp{n}"))
            .map_err(|e| err("savepoint", e))?;
        Ok(Savepoint(n))
    }

    fn rollback_to(&mut self, sp: Savepoint) -> Result<(), StoreError> {
        self.c()
            .execute_batch(&format!("ROLLBACK TO sp{}", sp.0))
            .map_err(|e| err("rollback_to", e))
    }

    fn put_session(&mut self, s: &SessionWrite) -> Result<SessionRid, StoreError> {
        let rid: i64 = self
            .c()
            .prepare_cached(
                "INSERT INTO sessions(id, parent_rid, label, model, started_at, last_seen_at)
                 VALUES (?1, (SELECT rid FROM sessions WHERE id = ?2), ?3, ?4, ?5, ?5)
                 ON CONFLICT(id) DO UPDATE SET last_seen_at = excluded.last_seen_at,
                   parent_rid = excluded.parent_rid, label = excluded.label, model = excluded.model
                 RETURNING rid",
            )
            .and_then(|mut st| st.query_row(params![s.id, s.parent, s.label, s.model, s.now], |r| r.get(0)))
            .map_err(|e| err("put_session", e))?;
        Ok(SessionRid(rid as u64))
    }

    fn insert_memories(&mut self, m: &[NewMemory]) -> Result<Vec<MemRid>, StoreError> {
        let mut out = Vec::with_capacity(m.len());
        for NewMemory { memory: x, link_hints } in m {
            let claim = match (x.subject_rid, x.object_rid, &x.triple) {
                (Some(s), Some(o), Some(t)) => Some((s.0 as i64, t.predicate.clone(), o.0 as i64)),
                _ => None,
            };
            let rid: i64 = self
                .c()
                .prepare_cached(
                    "INSERT INTO memories(id, ref, authority, kind, row_version, origin, trust, status, retired_reason, stage,
                       tier, sensitivity, polarity, rule_scope, rule_key, text, text_hash, search_extra, subject_rid, predicate,
                       object_rid, confidence, stack, epoch, session_rid, trajectory_id, supersedes_rid, valid_from, valid_to,
                       time_bounded, recorded_at, retired_at, salience, valence, surprise, emotion, emotion2, stale, created_by, tags)
                     VALUES (?1, ?2, ?3, ?4, 1, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21,
                       ?22, ?23, (SELECT rid FROM sessions WHERE id = ?24), ?25, ?26, ?27, ?28, ?29, ?30, ?31, ?32, ?33, ?34, ?35,
                       ?36, ?37, ?38, ?39)
                     RETURNING rid",
                )
                .and_then(|mut st| {
                    st.query_row(
                        rusqlite::params![
                            x.id.hyphenated(),
                            x.r#ref,
                            x.authority.as_int(),
                            x.stored_kind as i64,
                            x.origin as i64,
                            x.trust.as_int(),
                            x.status.as_int(),
                            x.retired_reason.map(|r| r.word()),
                            x.stage.as_int(),
                            x.tier.as_int(),
                            x.sensitivity.as_int(),
                            x.polarity.map_or(0, |p| p.as_int()),
                            x.rule_scope.map(|s| s.as_int()),
                            x.rule_key,
                            x.text,
                            rows::hash_to_db(x.text_hash),
                            x.search_extra,
                            claim.as_ref().map(|c| c.0),
                            claim.as_ref().map(|c| c.1.clone()),
                            claim.as_ref().map(|c| c.2),
                            f64::from(x.confidence),
                            x.stack,
                            i64::from(x.epoch),
                            x.session,
                            x.trajectory,
                            x.supersedes.map(|r| r.0 as i64),
                            x.valid_from,
                            x.valid_to,
                            x.valid_to.is_some(),
                            x.recorded_at,
                            x.retired_at,
                            f64::from(x.appraisal.salience),
                            f64::from(x.appraisal.valence),
                            f64::from(x.appraisal.surprise),
                            i64::from(x.appraisal.emotion),
                            i64::from(x.appraisal.emotion2),
                            x.stale,
                            x.created_by,
                            tags_json(&x.tags),
                        ],
                        |r| r.get(0),
                    )
                })
                .map_err(|e| err("insert_memories", e))?;
            let pending_triple = x.triple.as_ref().filter(|_| claim.is_none());
            if !link_hints.is_empty() || pending_triple.is_some() {
                self.exec(
                    "insert link hints",
                    "INSERT INTO memory_link_hints(memory_rid, about, entity_kinds, triple) VALUES (?, ?, ?, ?)",
                    params![
                        rid,
                        json::array(&link_hints.about),
                        json::object(&link_hints.entity_kinds),
                        pending_triple.map(|t| json::array(&[t.subject.clone(), t.predicate.clone(), t.object.clone()]))
                    ],
                )?;
            }
            out.push(MemRid(rid as u64));
        }
        Ok(out)
    }

    fn clear_link_hints(&mut self, rids: &[MemRid]) -> Result<(), StoreError> {
        for r in rids {
            // The row goes once the claim holds the triple; until then only the names go.
            self.exec(
                "clear_link_hints",
                "DELETE FROM memory_link_hints WHERE memory_rid = ?1 AND (triple IS NULL
                   OR EXISTS (SELECT 1 FROM memories WHERE rid = ?1 AND predicate IS NOT NULL))",
                [r.0 as i64],
            )?;
            self.exec(
                "clear_link_hints",
                "UPDATE memory_link_hints SET about = '[]', entity_kinds = '{}' WHERE memory_rid = ?",
                [r.0 as i64],
            )?;
        }
        Ok(())
    }

    fn update_memories(&mut self, c: &[MemoryChange]) -> Result<u64, StoreError> {
        use rusqlite::types::Value as V;
        let mut n = 0;
        for ch in c {
            let mut sets: Vec<&str> = vec!["row_version = row_version + 1"];
            let mut args: Vec<V> = Vec::new();
            if let Some(s) = ch.stage {
                sets.push("stage = ?");
                args.push(V::Integer(s.as_int()));
            }
            if let Some(t) = ch.tier {
                sets.push("tier = ?");
                args.push(V::Integer(t.as_int()));
            }
            if let Some((s, reason, at)) = ch.status {
                sets.extend(["status = ?", "retired_reason = ?", "retired_at = ?"]);
                args.push(V::Integer(s.as_int()));
                args.push(reason.map_or(V::Null, |r| V::Text(r.word().into())));
                args.push(at.map_or(V::Null, V::Integer));
            }
            if let Some(v) = ch.valid_to {
                sets.push("valid_to = ?");
                args.push(v.map_or(V::Null, V::Integer));
            }
            if let Some(a) = ch.appraisal {
                sets.extend(["salience = ?", "valence = ?", "surprise = ?", "emotion = ?", "emotion2 = ?"]);
                args.extend([
                    V::Real(f64::from(a.salience)),
                    V::Real(f64::from(a.valence)),
                    V::Real(f64::from(a.surprise)),
                    V::Integer(i64::from(a.emotion)),
                    V::Integer(i64::from(a.emotion2)),
                ]);
            }
            if let Some(s) = ch.stale {
                sets.push("stale = ?");
                args.push(V::Integer(i64::from(s)));
            }
            if let Some(claim) = &ch.claim {
                sets.extend(["subject_rid = ?", "predicate = ?", "object_rid = ?"]);
                match claim {
                    Some(c) => args.extend([
                        V::Integer(c.subject.0 as i64),
                        V::Text(c.predicate.clone()),
                        V::Integer(c.object.0 as i64),
                    ]),
                    None => args.extend([V::Null, V::Null, V::Null]),
                }
            }
            if let Some(s) = ch.supersedes {
                sets.push("supersedes_rid = ?");
                args.push(s.map_or(V::Null, |r| V::Integer(r.0 as i64)));
            }
            args.push(V::Integer(ch.rid.0 as i64));
            let sql = format!("UPDATE memories SET {} WHERE rid = ?", sets.join(", "));
            let changed = self.exec("update_memories", &sql, rusqlite::params_from_iter(args))?;
            if changed == 0 {
                return Err(StoreError::new(StoreErrorKind::NotFound, "unknown memory"));
            }
            n += 1;
        }
        Ok(n)
    }

    fn delete_memories(&mut self, rids: &[MemRid], t: &Tombstone) -> Result<u64, StoreError> {
        let mut n = 0;
        for r in rids {
            let id: Option<String> = self
                .c()
                .query_row("SELECT id FROM memories WHERE rid = ?", [r.0 as i64], |x| x.get(0))
                .optional()
                .map_err(|e| err("delete_memories", e))?;
            let Some(id) = id else { continue };
            self.exec("delete_memories", "DELETE FROM memories WHERE rid = ?", [r.0 as i64])?;
            self.exec(
                "tombstone",
                "INSERT OR REPLACE INTO tombstones(id, kind, deleted_at, reason) VALUES (?, ?, ?, ?)",
                params![id, t.kind, t.deleted_at, t.reason],
            )?;
            n += 1;
        }
        Ok(n)
    }

    fn put_details(&mut self, d: &[DetailWrite]) -> Result<(), StoreError> {
        for w in d {
            self.exec(
                "put_details",
                "INSERT INTO memory_details(memory_rid, detail) VALUES (?, ?)
                 ON CONFLICT(memory_rid) DO UPDATE SET detail = excluded.detail",
                params![w.memory.0 as i64, w.detail],
            )?;
        }
        Ok(())
    }

    fn put_nodes(&mut self, n: &[NewNode]) -> Result<Vec<NodeRid>, StoreError> {
        let mut out = Vec::with_capacity(n.len());
        for node in n {
            let existing: Option<i64> = self
                .c()
                .prepare_cached(
                    "SELECT rid FROM nodes WHERE name_key = ?1 AND disambig = ?2 AND merged_into IS NULL
                     UNION SELECT n.rid FROM node_aliases a JOIN nodes n ON n.rid = a.node_rid
                       WHERE a.alias_key = ?1 AND n.disambig = ?2 ORDER BY 1 LIMIT 1",
                )
                .and_then(|mut st| st.query_row(params![node.name_key, node.disambig], |r| r.get(0)).optional())
                .map_err(|e| err("put_nodes", e))?;
            if let Some(rid) = existing {
                out.push(NodeRid(rid as u64));
                continue;
            }
            let rid: i64 = self
                .c()
                .prepare_cached(
                    "INSERT INTO nodes(id, ref, name, name_key, disambig, kind, is_self, summary, trust, created_at, updated_at)
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING rid",
                )
                .and_then(|mut st| {
                    st.query_row(
                        params![
                            node.id.hyphenated(),
                            node.r#ref,
                            node.name,
                            node.name_key,
                            node.disambig,
                            node.kind,
                            node.is_self,
                            node.summary,
                            node.trust.as_int(),
                            node.created_at,
                            node.updated_at
                        ],
                        |r| r.get(0),
                    )
                })
                .map_err(|e| err("put_nodes", e))?;
            for a in &node.aliases {
                self.exec(
                    "put_nodes alias",
                    "INSERT OR IGNORE INTO node_aliases(alias_key, node_rid, alias) VALUES (?, ?, ?)",
                    params![agent_memory_core::text::name_key(a), rid, a],
                )?;
            }
            for i in &node.identities {
                let Some((ns, ext)) = i.split_once(':') else { continue };
                self.exec(
                    "put_nodes identity",
                    "INSERT INTO node_identities(namespace, external_id, node_rid, asserted_by, trust, created_at)
                     VALUES (?, ?, ?, 'engine', ?, ?)",
                    params![ns, ext, rid, node.trust.as_int(), node.created_at],
                )?;
            }
            let names = std::iter::once(node.name.as_str())
                .chain(node.aliases.iter().map(String::as_str))
                .collect::<Vec<_>>()
                .join(" ");
            self.exec(
                "node_names",
                "INSERT INTO node_names(rowid, names) VALUES (?, ?)",
                params![rid, names],
            )?;
            out.push(NodeRid(rid as u64));
        }
        Ok(out)
    }

    fn set_node_kind(&mut self, node: NodeRid, kind: &str, at: Millis) -> Result<(), StoreError> {
        let n = self.exec(
            "set_node_kind",
            "UPDATE nodes SET kind = ?, updated_at = ? WHERE rid = ?",
            params![kind, at, node.0 as i64],
        )?;
        if n == 0 {
            return Err(StoreError::new(StoreErrorKind::NotFound, "unknown node"));
        }
        Ok(())
    }

    fn put_mentions(&mut self, m: &[MentionWrite]) -> Result<(), StoreError> {
        for w in m {
            self.exec(
                "put_mentions",
                "INSERT OR IGNORE INTO mentions(node_rid, memory_rid, role, at, salience, class, current, sensitive)
                 SELECT ?1, rid, ?2, ?3, salience, class, (status IN (2,3,4) AND (valid_to IS NULL OR time_bounded = 1)), sensitivity
                 FROM memories WHERE rid = ?4",
                params![w.node.0 as i64, i64::from(w.role), w.at, w.memory.0 as i64],
            )?;
        }
        Ok(())
    }

    fn put_links(&mut self, l: &[LinkWrite]) -> Result<(), StoreError> {
        for x in l {
            self.exec(
                "put_links",
                "INSERT INTO links(from_rid, type, to_rid, weight, created_at) VALUES (?, ?, ?, ?, ?)
                 ON CONFLICT(from_rid, type, to_rid) DO UPDATE SET weight = excluded.weight, created_at = excluded.created_at",
                params![x.from.0 as i64, x.kind.as_int(), x.to.0 as i64, f64::from(x.weight), x.created_at],
            )?;
        }
        Ok(())
    }

    fn put_spans(&mut self, s: &[SpanWrite]) -> Result<(), StoreError> {
        for w in s {
            let (t, r) = (w.target as i64, w.target_rid as i64);
            self.exec(
                "put_spans",
                "DELETE FROM mention_spans WHERE target = ? AND target_rid = ?",
                params![t, r],
            )?;
            for (node, start, len) in &w.spans {
                self.exec(
                    "put_spans",
                    "INSERT OR IGNORE INTO mention_spans(node_rid, target, target_rid, start, len) VALUES (?, ?, ?, ?, ?)",
                    params![node.0 as i64, t, r, i64::from(*start), i64::from(*len)],
                )?;
            }
        }
        Ok(())
    }

    fn put_space(&mut self, s: &EmbeddingSpace) -> Result<SpaceId, StoreError> {
        let existing: Option<i64> = self
            .c()
            .query_row("SELECT id FROM embedding_spaces WHERE name = ?", [&s.name], |r| r.get(0))
            .optional()
            .map_err(|e| err("put_space", e))?;
        if let Some(id) = existing {
            return Ok(id);
        }
        self.c()
            .prepare_cached(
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

    fn put_vectors(&mut self, space: SpaceId, rows: &[VectorWrite]) -> Result<Vec<VecRid>, StoreError> {
        let known: Option<i64> = self
            .c()
            .query_row("SELECT id FROM embedding_spaces WHERE id = ?", [space], |r| r.get(0))
            .optional()
            .map_err(|e| err("put_vectors", e))?;
        if known.is_none() {
            return Err(StoreError::new(StoreErrorKind::NotFound, "unknown embedding space"));
        }
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let m = r.memory.0 as i64;
            self.exec(
                "put_vectors",
                "DELETE FROM memory_vectors WHERE space_id = ? AND memory_rid = ?",
                params![space, m],
            )?;
            let rid: i64 = self
                .c()
                .prepare_cached("INSERT INTO memory_vectors(space_id, memory_rid, vec) VALUES (?, ?, ?) RETURNING rid")
                .and_then(|mut st| st.query_row(params![space, m, f32_bytes(&r.vec)], |x| x.get(0)))
                .map_err(|e| err("put_vectors", e))?;
            self.exec(
                "put_vectors codes",
                "INSERT INTO memory_codes(space_id, rid, code, flags)
                 SELECT ?, ?, ?, tier | (status << 2) | ((valid_to IS NOT NULL) << 5) FROM memories WHERE rid = ?",
                params![space, rid, r.code, m],
            )?;
            out.push(VecRid(rid as u64));
        }
        Ok(out)
    }

    fn put_signals(&mut self, s: &[SignalWrite]) -> Result<(), StoreError> {
        for x in s {
            let channel = rows::channel(&x.channel).ok_or_else(|| rows::integrity("signal channel"))?;
            self.exec(
                "put_signals",
                "INSERT INTO signals(memory_rid, channel, value, valence, tags, source_kind, source_trust, at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
                params![
                    x.memory.0 as i64,
                    channel,
                    f64::from(x.value),
                    x.valence.map(f64::from),
                    x.tags.join(" "),
                    x.source_kind,
                    x.source_trust.as_int(),
                    x.at
                ],
            )?;
        }
        Ok(())
    }

    fn enqueue(&mut self, jobs: &[NewJob]) -> Result<(), StoreError> {
        for j in jobs {
            self.exec(
                "enqueue",
                "INSERT INTO pipeline_jobs(kind, target, priority, state, attempts, next_attempt_at, created_at)
                 VALUES (?1, ?2, ?3, 0, 0, ?4, ?4) ON CONFLICT (kind, target) WHERE state = 0 DO NOTHING",
                params![j.kind as i64, j.target, j.priority, j.next_attempt_at],
            )?;
        }
        Ok(())
    }

    fn claim(&mut self, w: &WorkerId, kinds: &[JobKind], now: Millis, lease: Millis, max: u32) -> Result<Vec<Lease>, StoreError> {
        if kinds.is_empty() || max == 0 {
            return Ok(vec![]);
        }
        let kinds_sql = kinds.iter().map(|k| (*k as i64).to_string()).collect::<Vec<_>>().join(",");
        let sql = format!(
            "SELECT rid, kind, target, attempts FROM pipeline_jobs
             WHERE state IN (0,1) AND kind IN ({kinds_sql}) AND next_attempt_at <= ?1
               AND (state = 0 OR lease_expires_at <= ?1)
             ORDER BY priority DESC, rid ASC LIMIT ?2"
        );
        let found: Vec<(i64, i64, String, i64)> = self
            .c()
            .prepare_cached(&sql)
            .and_then(|mut st| {
                st.query_map(params![now, i64::from(max)], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                    .collect()
            })
            .map_err(|e| err("claim", e))?;
        let mut out = Vec::with_capacity(found.len());
        for (rid, kind, target, attempts) in found {
            let token: String = self
                .c()
                .prepare_cached(
                    "UPDATE pipeline_jobs SET state = 1, lease_token = lower(hex(randomblob(16))), lease_owner = ?, lease_expires_at = ?
                     WHERE rid = ? RETURNING lease_token",
                )
                .and_then(|mut st| st.query_row(params![w, now + lease, rid], |r| r.get(0)))
                .map_err(|e| err("claim", e))?;
            crate::episodes::clear_job_payload(self.c(), JobRid(rid as u64))?;
            let Some(kind) = kinds.iter().copied().find(|k| *k as i64 == kind) else {
                continue;
            };
            out.push(Lease {
                job: JobRid(rid as u64),
                kind,
                target,
                token,
                attempts: attempts as u32,
            });
        }
        Ok(out)
    }

    fn finish(&mut self, job: JobRid, token: &LeaseToken, outcome: &JobOutcome) -> Result<bool, StoreError> {
        let row: Option<(i64, Option<String>, i64, String)> = self
            .c()
            .query_row(
                "SELECT state, lease_token, kind, target FROM pipeline_jobs WHERE rid = ?",
                [job.0 as i64],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()
            .map_err(|e| err("finish", e))?;
        let Some((state, held, kind, target)) = row else { return Ok(false) };
        if state != 1 || held.as_deref() != Some(token.as_str()) {
            return Ok(false);
        }
        let rid = job.0 as i64;
        crate::episodes::clear_job_payload(self.c(), job)?;
        match outcome {
            JobOutcome::Done => {
                self.exec("finish", "DELETE FROM pipeline_jobs WHERE rid = ?", [rid])?;
            }
            JobOutcome::Failed { error, retry_at } => {
                let error: String = error.chars().take(1024).collect();
                match retry_at {
                    Some(t) => {
                        // SPEC: `jobs_once` allows one ready job per (kind, target); a failed job whose
                        // target got a ready twin while it was leased is dropped (the twin runs).
                        let twin: Option<i64> = self
                            .c()
                            .query_row(
                                "SELECT rid FROM pipeline_jobs WHERE kind = ? AND target = ? AND state = 0",
                                params![kind, target],
                                |r| r.get(0),
                            )
                            .optional()
                            .map_err(|e| err("finish", e))?;
                        if twin.is_some() {
                            self.exec("finish", "DELETE FROM pipeline_jobs WHERE rid = ?", [rid])?;
                        } else {
                            self.exec(
                                "finish",
                                "UPDATE pipeline_jobs SET state = 0, attempts = attempts + 1, next_attempt_at = ?, last_error = ?,
                                   lease_token = NULL, lease_owner = NULL, lease_expires_at = NULL WHERE rid = ?",
                                params![t, error, rid],
                            )?;
                        }
                    }
                    None => {
                        self.exec(
                            "finish",
                            "UPDATE pipeline_jobs SET state = 3, attempts = attempts + 1, last_error = ?,
                               lease_token = NULL, lease_owner = NULL, lease_expires_at = NULL WHERE rid = ?",
                            params![error, rid],
                        )?;
                    }
                }
            }
        }
        Ok(true)
    }

    fn renew_lease(&mut self, job: JobRid, token: &LeaseToken, now: Millis, lease: Millis) -> Result<Option<Millis>, StoreError> {
        crate::episodes::renew_lease(self.c(), job, token, now, lease)
    }

    fn set_job_payload(&mut self, job: JobRid, token: &LeaseToken, payload: &str) -> Result<bool, StoreError> {
        crate::episodes::set_job_payload(self.c(), job, token, payload)
    }

    fn put_episode(&mut self, e: &NewEpisode) -> Result<EpisodeRid, StoreError> {
        crate::episodes::put_episode(self.c(), e)
    }

    fn set_episode_state(&mut self, rid: EpisodeRid, state: EpisodeState, extracted_at: Option<Millis>) -> Result<(), StoreError> {
        crate::episodes::set_episode_state(self.c(), rid, state, extracted_at)
    }

    fn put_evidence(&mut self, memory: MemRid, episode: EpisodeRid, seqs: &[u32]) -> Result<(), StoreError> {
        crate::episodes::put_evidence(self.c(), memory, episode, seqs)
    }

    fn append_events(&mut self, e: &[NewEvent]) -> Result<EventSeq, StoreError> {
        let mut seq = 0i64;
        for ev in e {
            seq = self
                .c()
                .prepare_cached("INSERT INTO memory_events(at, kind, subject, session_id, data) VALUES (?, ?, ?, ?, ?) RETURNING seq")
                .and_then(|mut st| {
                    st.query_row(
                        params![ev.at, i64::from(ev.kind), ev.subject, ev.session, json::object(&ev.data)],
                        |r| r.get(0),
                    )
                })
                .map_err(|e| err("append_events", e))?;
        }
        if seq == 0 {
            seq = self
                .c()
                .query_row("SELECT coalesce(max(seq), 0) FROM memory_events", [], |r| r.get(0))
                .map_err(|e| err("append_events", e))?;
        }
        Ok(EventSeq(seq as u64))
    }

    fn append_ops(&mut self, e: &OpsEntry) -> Result<Revision, StoreError> {
        let idem = match (&e.idempotency_key, &e.input_hash, &e.response) {
            (Some(k), Some(h), Some(r)) => Some((k.clone(), h.clone(), r.clone())),
            _ => None,
        };
        let seq: i64 = self
            .c()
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
                        idem.as_ref().map(|i| i.0.clone()),
                        idem.as_ref().map(|i| i.1.clone()),
                        e.result,
                        idem.as_ref().map(|i| i.2.clone())
                    ],
                    |r| r.get(0),
                )
            })
            .map_err(|e| err("append_ops", e))?;
        Ok(Revision(seq as u64))
    }

    fn commit(mut self: Box<Self>) -> Result<Revision, StoreError> {
        let rev = self.reads().revision()?;
        let Some(c) = self.conn.take() else {
            return Err(rows::integrity("transaction"));
        };
        let r = c.execute_batch("COMMIT").map_err(|e| err("commit", e));
        if r.is_err() {
            let _ = c.execute_batch("ROLLBACK");
        }
        self.slot.put(c);
        r.map(|_| rev)
    }

    fn put_note_delta(&mut self, d: &NoteDelta) -> Result<(), StoreError> {
        crate::notes::put_note_delta(self.c(), d)
    }

    fn commit_notes(
        &mut self,
        scope: NoteScope,
        session: SessionRid,
        now: Millis,
        by: &str,
        max_tokens: u32,
    ) -> Result<NoteCommitReport, StoreError> {
        crate::notes::commit_notes(self.c(), scope, session, now, by, max_tokens)
    }

    fn put_watchpoint(&mut self, w: &NewWatchpoint) -> Result<WatchRid, StoreError> {
        crate::notes::put_watchpoint(self.c(), w)
    }

    fn finish_watchpoint(&mut self, w: WatchRid, now: Millis) -> Result<bool, StoreError> {
        crate::notes::finish_watchpoint(self.c(), w, now)
    }

    fn rebuild_derived(&mut self) -> Result<RebuildReport, StoreError> {
        crate::maintain::rebuild_derived(self.c())
    }

    fn purge_expired(&mut self, p: &PurgePolicy) -> Result<PurgeReport, StoreError> {
        crate::maintain::purge_expired(self.c(), p)
    }

    fn clear_idempotency(&mut self, caller: &CredentialId, key: &str) -> Result<(), StoreError> {
        crate::maintain::clear_idempotency(self.c(), caller, key)
    }

    fn requeue_dead(&mut self, now: Millis) -> Result<u64, StoreError> {
        crate::maintain::requeue_dead(self.c(), now)
    }

    fn purge_all_content(&mut self, now: Millis, reason: &str) -> Result<u64, StoreError> {
        crate::maintain::purge_all_content(self.c(), now, reason)
    }

    fn release_leases(&mut self, worker: &WorkerId) -> Result<u64, StoreError> {
        crate::lease::release_leases(self.c(), worker)
    }

    fn prepare_commit(mut self: Box<Self>) -> Result<CommitStep, StoreError> {
        if self.background {
            return self.commit().map(CommitStep::Committed);
        }
        let rev = self.reads().revision()?;
        if let Some(stage) = self.stage.clone() {
            // Design B: commit here with NORMAL, free the writer, and hand the core a ticket.
            let Some(c) = self.conn.take() else {
                return Err(rows::integrity("transaction"));
            };
            let r = c.execute_batch("COMMIT").map_err(|e| err("commit", e));
            if r.is_err() {
                let _ = c.execute_batch("ROLLBACK");
            }
            self.slot.put(c);
            r?;
            let seq = stage.commit_seq();
            return Ok(CommitStep::Synced {
                revision: rev,
                wal: WalTicket { stage, seq },
            });
        }
        let Some(c) = self.conn.take() else {
            return Err(rows::integrity("transaction"));
        };
        let slot = self.slot.clone();
        Ok(CommitStep::Durable(Box::new(move || {
            let r = c.execute_batch("COMMIT").map_err(|e| err("commit", e));
            if r.is_err() {
                let _ = c.execute_batch("ROLLBACK");
            }
            slot.put(c);
            r.map(|_| rev)
        })))
    }
}
