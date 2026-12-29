//! The write transaction: the store's one writer connection inside `BEGIN IMMEDIATE`, a
//! `SAVEPOINT` per operation, and the commit split for design A (storage §7.3): a foreground
//! batch's `COMMIT` (with `synchronous = FULL`) is returned as a closure for the commit pool,
//! a background batch commits here with `NORMAL`.

use std::sync::Arc;

use agent_memory_core::storage::*;
use rusqlite::{params, Connection, OptionalExtension};

use crate::json;
use crate::pending::{Pending, Tally};
use crate::read::{read_impl, Reads};
use crate::rows::{self, err};
use crate::store::WriterSlot;
use crate::walsync::WalStage;

pub struct SqliteWriteTxn {
    pub(crate) conn: Option<Connection>,
    pub(crate) slot: Arc<WriterSlot>,
    pub(crate) background: bool,
    next_sp: u64,
    pub(crate) knowledge_clock: bool,
    /// Design B: a foreground batch commits `NORMAL` here and the stage syncs the WAL.
    pub(crate) stage: Option<Arc<WalStage>>,
    /// The pipeline backlog counter's change, applied when the commit succeeds.
    pub(crate) tally: Tally,
}

impl SqliteWriteTxn {
    /// Opens the transaction on the writer connection taken from its slot.
    pub(crate) fn begin(
        conn: Connection,
        slot: Arc<WriterSlot>,
        background: bool,
        full: bool,
        stage: Option<Arc<WalStage>>,
        pending: Pending,
        schema_version: u32,
    ) -> Result<Self, StoreError> {
        // SQLite applies synchronous at prepare time; only execute the PRAGMA when toggling mode.
        let want_full = full && !background;
        let r = if slot.sync_full.load(std::sync::atomic::Ordering::Relaxed) != want_full {
            let sync = if want_full {
                "PRAGMA synchronous = FULL"
            } else {
                "PRAGMA synchronous = NORMAL"
            };
            conn.execute_batch(sync)
                .map(|_| slot.sync_full.store(want_full, std::sync::atomic::Ordering::Relaxed))
        } else {
            Ok(())
        }
        .and_then(|_| conn.prepare_cached("BEGIN IMMEDIATE")?.execute([]));
        if let Err(e) = r {
            slot.put(conn);
            return Err(err("begin", e));
        }
        let version = match crate::migrate::user_version(&conn) {
            Ok(version) if version <= schema_version => version,
            result => {
                let _ = conn.execute_batch("ROLLBACK");
                slot.put(conn);
                return Err(result
                    .err()
                    .unwrap_or_else(|| StoreError::new(StoreErrorKind::VersionUnsupported, "the store schema is newer than this writer")));
            }
        };
        Ok(Self {
            conn: Some(conn),
            slot,
            background,
            next_sp: 0,
            knowledge_clock: version >= crate::history::SCHEMA_VERSION,
            stage,
            tally: Tally::new(pending),
        })
    }

    fn c(&self) -> &Connection {
        match &self.conn {
            Some(c) => c,
            None => unreachable!("a write transaction is used only before its commit"),
        }
    }

    pub(crate) fn reads(&self) -> Reads<'_> {
        Reads(self.c(), None)
    }

    fn exec(&self, op: &str, sql: &str, p: impl rusqlite::Params) -> Result<usize, StoreError> {
        let mut st = self.c().prepare_cached(sql).map_err(|e| err(op, e))?;
        st.execute(p).map_err(|e| err(op, e))
    }
}

read_impl!(SqliteWriteTxn);

impl WriteTxn for SqliteWriteTxn {
    fn savepoint(&mut self) -> Result<Savepoint, StoreError> {
        self.next_sp += 1;
        let n = self.next_sp;
        // A single dispatched write opens two savepoints: one in the lane and one in dispatch.
        match n {
            1 => self.exec("savepoint", "SAVEPOINT sp1", []).map(|_| ()),
            2 => self.exec("savepoint", "SAVEPOINT sp2", []).map(|_| ()),
            _ => self.c().execute_batch(&format!("SAVEPOINT sp{n}")).map_err(|e| err("savepoint", e)),
        }?;
        self.tally.savepoint(n);
        Ok(Savepoint(n))
    }

    fn rollback_to(&mut self, sp: Savepoint) -> Result<(), StoreError> {
        self.c()
            .execute_batch(&format!("ROLLBACK TO sp{}", sp.0))
            .map_err(|e| err("rollback_to", e))?;
        self.tally.rollback_to(sp.0);
        Ok(())
    }

    fn put_session(&mut self, s: &SessionWrite) -> Result<SessionRid, StoreError> {
        crate::threads::put_session(self.c(), s)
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
                            rows::emotion_to_db(x.appraisal.emotion),
                            rows::emotion_to_db(x.appraisal.emotion2),
                            x.stale,
                            x.created_by,
                            json::array(&x.tags),
                        ],
                        |r| r.get(0),
                    )
                })
                .map_err(|e| err("insert_memories", e))?;
            if let Some(s) = &x.source {
                self.exec(
                    "insert source anchor",
                    "UPDATE memories SET source_rid = ?1, source_anchor = ?2, source_hash = ?3 WHERE rid = ?4",
                    params![s.source.0 as i64, s.anchor, s.hash, rid],
                )?;
            }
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
            self.tally.insert(x.stage.as_int());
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
                self.tally
                    .change(self.conn.as_ref().expect("open"), ch.rid.0 as i64, Some(s.as_int()))?;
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
                    V::Integer(rows::emotion_to_db(a.emotion)),
                    V::Integer(rows::emotion_to_db(a.emotion2)),
                ]);
            }
            if let Some(s) = ch.stale {
                sets.push("stale = ?");
                args.push(V::Integer(i64::from(s)));
            }
            if let Some(claim) = &ch.claim {
                sets.extend(["subject_rid = ?", "predicate = ?", "object_rid = ?"]);
                args.extend(rows::claim_values(claim.as_ref()));
            }
            if let Some(s) = ch.supersedes {
                sets.push("supersedes_rid = ?");
                args.push(s.map_or(V::Null, |r| V::Integer(r.0 as i64)));
            }
            if let Some(e) = ch.epoch {
                sets.push("epoch = ?");
                args.push(V::Integer(i64::from(e)));
            }
            if let Some(n) = ch.support_add {
                sets.push("support_count = support_count + ?");
                args.push(V::Integer(i64::from(n)));
            }
            if let Some(t) = &ch.tags {
                sets.push("tags = ?");
                args.push(V::Text(json::array(t)));
            }
            args.push(V::Integer(ch.rid.0 as i64));
            let sql = format!("UPDATE memories SET {} WHERE rid = ?", sets.join(", "));
            let changed = self.exec("update_memories", &sql, rusqlite::params_from_iter(args))?;
            if changed == 0 {
                return Err(StoreError::new(StoreErrorKind::NotFound, "unknown memory"));
            }
            if let Some(a) = ch.appraisal {
                // `mentions.salience` is a copy of the memory's (storage §7.4): refreshed on re-appraisal.
                self.exec(
                    "update_memories",
                    "UPDATE mentions SET salience = ?1 WHERE memory_rid = ?2",
                    params![f64::from(a.salience), ch.rid.0 as i64],
                )?;
            }
            n += 1;
        }
        Ok(n)
    }

    fn invalidate_assertion_history(&mut self, rids: &[MemRid]) -> Result<(), StoreError> {
        for rid in rids {
            crate::history::invalidate_memory(self.c(), rid.0 as i64)?;
        }
        Ok(())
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
            self.tally.change(self.conn.as_ref().expect("open"), r.0 as i64, None)?;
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
                     UNION SELECT merged_into FROM nodes WHERE name_key = ?1 AND disambig = ?2 AND merged_into IS NOT NULL
                     UNION SELECT COALESCE(n.merged_into, n.rid) FROM node_aliases a JOIN nodes n ON n.rid = a.node_rid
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
        crate::spaces::put_space(self.c(), s)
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
        crate::lease::claim(self.c(), w, kinds, now, lease, max)
    }

    fn index_pending(&mut self, max: u32) -> Result<u64, StoreError> {
        crate::lexical::index_pending(self.c(), max)
    }

    fn finish(&mut self, job: JobRid, token: &LeaseToken, outcome: &JobOutcome) -> Result<bool, StoreError> {
        crate::lease::finish(self.c(), job, token, outcome)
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
        crate::ops::append(self.c(), e)
    }

    fn commit(mut self: Box<Self>) -> Result<Revision, StoreError> {
        self.commit_now()
    }

    fn put_note_delta(&mut self, d: &NoteDelta) -> Result<(), StoreError> {
        crate::notes::put_note_delta(self.c(), d)
    }

    // P1b-B5
    fn put_aliases(&mut self, a: &[AliasWrite]) -> Result<(), StoreError> {
        crate::links::put_aliases(self.c(), a)
    }

    fn merge_node(&mut self, from: NodeRid, into: NodeRid, now: Millis) -> Result<Vec<NodeRid>, StoreError> {
        crate::merges::merge(self.c(), from.0 as i64, into.0 as i64, now)
    }

    fn unmerge_node(&mut self, from: NodeRid, moved: &[NodeRid], now: Millis) -> Result<(), StoreError> {
        crate::merges::unmerge(self.c(), from.0 as i64, moved, now)
    }

    fn put_identities(&mut self, i: &[IdentityLink]) -> Result<(), StoreError> {
        crate::links::put_identities(self.c(), i)
    }

    fn set_node_name(&mut self, node: NodeRid, name: &str, name_key: &str, at: Millis) -> Result<(), StoreError> {
        crate::links::set_node_name(self.c(), node, name, name_key, at)
    }
    // P1b-B5 end

    // P1b-B6
    fn put_core(&mut self, c: &NewCore) -> Result<CoreRid, StoreError> {
        crate::identity::put_core(self.c(), c)
    }

    fn update_cores(&mut self, c: &[CoreChange]) -> Result<(), StoreError> {
        crate::identity::update_cores(self.c(), c)
    }

    fn log_identity(&mut self, row: &NewIdentityLog, lineage: &[LineageRow]) -> Result<u64, StoreError> {
        crate::identity::log_identity(self.c(), row, lineage)
    }

    fn put_entity_stats(&mut self, s: &[EntityStatsDelta]) -> Result<(), StoreError> {
        crate::identity::put_entity_stats(self.c(), s)
    }
    // P1b-B6 end

    // P1b-B7
    fn rewrite_texts(&mut self, t: &[TextRewrite]) -> Result<u64, StoreError> {
        crate::forget::rewrite_texts(self.c(), t)
    }

    fn repoint_node(&mut self, from: NodeRid, into: NodeRid, limit: u32) -> Result<RepointReport, StoreError> {
        crate::forget::repoint_node(self.c(), from, into, limit)
    }

    fn erase_node(&mut self, node: NodeRid, t: &Tombstone) -> Result<(), StoreError> {
        crate::forget::erase_node(self.c(), node, t)
    }

    fn log_forget(&mut self, e: &ForgetLogEntry) -> Result<u64, StoreError> {
        crate::forget::log_forget(self.c(), e)
    }
    // P1b-B7 end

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

    fn update_watch_schedule(&mut self, w: WatchRid, schedule: &WatchSchedule) -> Result<(), StoreError> {
        crate::notes::update_watch_schedule(self.c(), w, schedule)
    }

    fn finish_watchpoint(&mut self, w: WatchRid, now: Millis) -> Result<bool, StoreError> {
        crate::notes::finish_watchpoint(self.c(), w, now)
    }

    fn delete_watchpoint(&mut self, w: WatchRid, t: &Tombstone) -> Result<bool, StoreError> {
        crate::notes::delete_watchpoint(self.c(), w, t)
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
        self.tally.purge(self.conn.as_ref().expect("open"))?;
        if self.knowledge_clock {
            crate::history::purge(self.c())?;
        }
        crate::maintain::purge_all_content(self.c(), now, reason)
    }

    fn release_leases(&mut self, worker: &WorkerId) -> Result<u64, StoreError> {
        crate::lease::release_leases(self.c(), worker)
    }

    // P1a-A11: import
    fn put_tombstone(&mut self, t: &TombstoneRec) -> Result<(), StoreError> {
        crate::export::put_tombstone(self.c(), t)
    }

    fn import(&mut self, r: &ExportRecord, policy: ConflictPolicy) -> Result<ImportEffect, StoreError> {
        agent_memory_core::write::import::apply(self, r, policy)
    }
    // P1a-A11 end
    // P1b-B2
    fn put_self_report_stats(&mut self, model: &str, dimension: &str, s: &SelfReportStat) -> Result<(), StoreError> {
        crate::appraisal::put_self_report_stats(self.c(), model, dimension, s)
    }

    fn set_meta_value(&mut self, key: &str, value: &str) -> Result<(), StoreError> {
        crate::appraisal::set_meta_value(self.c(), key, value)
    }
    // P1b-B2 end
    // P1b-B3
    fn put_activation(&mut self, rid: MemRid, a: &agent_memory_core::model::activation::Activation) -> Result<(), StoreError> {
        crate::activation::put_activation(self.c(), rid, a)
    }

    fn log_exposures(&mut self, scope: &ExposureScope, rows: &[(MemRid, u32)], now: Millis) -> Result<(), StoreError> {
        crate::activation::log_exposures(self.c(), scope, rows, now)
    }

    fn set_archive(&mut self, rid: MemRid, archive_at: Option<Millis>, archived: bool) -> Result<(), StoreError> {
        crate::activation::set_archive(self.c(), rid, archive_at, archived)
    }
    // P1b-B3 end
    // P1b-B11
    fn set_message_authors(&mut self, episode: EpisodeRid, authors: &[(u32, NodeRid)]) -> Result<(), StoreError> {
        crate::episode_search::set_message_authors(self.c(), episode, authors)
    }
    // P1b-B11 end
    // F1
    fn put_feedback_marks(&mut self, m: &[FeedbackMark]) -> Result<(), StoreError> {
        crate::activation::put_feedback_marks(self.c(), m)
    }

    fn clear_feedback_marks(&mut self, rids: &[MemRid]) -> Result<u64, StoreError> {
        crate::activation::clear_feedback_marks(self.c(), rids)
    }

    fn drop_feedback_terms(&mut self, terms: &[u64]) -> Result<u64, StoreError> {
        crate::activation::drop_feedback_terms(self.c(), terms)
    }

    fn put_source(&mut self, s: &Source) -> Result<SourceRid, StoreError> {
        crate::sources::put(self.c(), s)
    }
    fn put_source_chunks(&mut self, source: SourceRid, chunks: &[SourceChunk]) -> Result<(), StoreError> {
        crate::sources::put_chunks(self.c(), source, chunks)
    }

    fn put_utility(&mut self, rid: MemRid, u: &Utility) -> Result<(), StoreError> {
        crate::activation::put_utility(self.c(), rid, u)
    }
    // F1 end
    fn put_lineage(&mut self, change: u64, lineage: &[LineageRow]) -> Result<(), StoreError> {
        crate::identity::put_lineage(self.c(), change, lineage)
    }

    fn prepare_commit(mut self: Box<Self>) -> Result<CommitStep, StoreError> {
        self.prepare()
    }
}
