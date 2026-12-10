//! The read side of a store connection (reader snapshots and the writer's transaction): every
//! `ReadTxn` method as a query over one `Connection`.

use agent_memory_core::model::enums::*;
use agent_memory_core::storage::*;
use rusqlite::{params, params_from_iter, Connection, OptionalExtension};

use crate::json;
use crate::rows::{self, err, ints, marks};

/// The reads of one connection.
pub struct Reads<'c>(pub &'c Connection);

/// Implements `ReadTxn` for a type with `fn reads(&self) -> Reads<'_>`.
macro_rules! read_impl {
    ($t:ty) => {
        impl agent_memory_core::storage::ReadTxn for $t {
            fn revision(&self) -> Result<Revision, StoreError> {
                self.reads().revision()
            }
            fn memories(&self, rids: &[MemRid]) -> Result<Vec<Memory>, StoreError> {
                self.reads().memories(rids)
            }
            fn session_rid(&self, id: &str) -> Result<Option<SessionRid>, StoreError> {
                crate::notes::session_rid(self.reads().0, id)
            }
            fn notes(&self, scope: NoteScope, session: SessionRid) -> Result<Vec<Note>, StoreError> {
                crate::notes::notes(self.reads().0, scope, session)
            }
            fn note_deltas(&self, scope: NoteScope, session: SessionRid) -> Result<Vec<NoteDelta>, StoreError> {
                crate::notes::deltas(self.reads().0, scope, session)
            }
            fn watchpoints(&self, active_only: bool) -> Result<Vec<Watchpoint>, StoreError> {
                crate::notes::watchpoints(self.reads().0, active_only)
            }
            fn events_since(&self, seq: EventSeq, limit: u32) -> Result<Vec<(EventSeq, NewEvent)>, StoreError> {
                crate::maintain::events_since(self.reads().0, seq, limit)
            }
            fn by_ref(&self, short: &ShortRef) -> Result<Vec<MemRid>, StoreError> {
                self.reads().by_ref(short)
            }
            fn by_id(&self, id: &agent_memory_core::ports::Uuid) -> Result<Option<MemRid>, StoreError> {
                self.reads().by_id(id)
            }
            fn details(&self, rids: &[MemRid]) -> Result<Vec<(MemRid, String)>, StoreError> {
                self.reads().details(rids)
            }
            fn link_hints(&self, rids: &[MemRid]) -> Result<Vec<(MemRid, LinkHints)>, StoreError> {
                self.reads().link_hints(rids)
            }
            fn by_text_hash(&self, hash: u64) -> Result<Vec<MemRid>, StoreError> {
                self.reads().by_text_hash(hash)
            }
            fn query(&self, q: &MemoryQuery) -> Result<Page<Memory>, StoreError> {
                crate::query::query(self.reads().0, q)
            }
            fn count(&self, q: &MemoryQuery, by: GroupBy) -> Result<Vec<(String, u64)>, StoreError> {
                crate::query::count(self.reads().0, q, by)
            }
            fn rules(&self, scope: Option<agent_memory_core::model::enums::RuleScope>) -> Result<Vec<Memory>, StoreError> {
                self.reads().rules(scope)
            }
            fn rule_by_key(&self, key: &RuleKey) -> Result<Option<Memory>, StoreError> {
                self.reads().rule_by_key(key)
            }
            fn recent(&self, f: &MemoryFilter, since: Millis, limit: u32) -> Result<Vec<MemRid>, StoreError> {
                self.reads().recent(f, since, limit)
            }
            fn salient(&self, f: &MemoryFilter, min: f32, limit: u32) -> Result<Vec<MemRid>, StoreError> {
                self.reads().salient(f, min, limit)
            }
            fn lexical_stats(&self, index: LexIndex) -> Result<LexStats, StoreError> {
                self.reads().lexical_stats(index)
            }
            fn term_docs(&self, index: LexIndex, stems: &[String]) -> Result<Vec<u64>, StoreError> {
                self.reads().term_docs(index, stems)
            }
            fn lexical(&self, f: &MemoryFilter, q: &LexQuery, limit: u32) -> Result<Vec<LexHit>, StoreError> {
                self.reads().lexical(f, q, limit)
            }
            fn mentions_of(&self, node: NodeRid, order: MentionOrder, f: &MemoryFilter, limit: u32) -> Result<Page<Mention>, StoreError> {
                self.reads().mentions_of(node, order, f, limit)
            }
            fn edges(
                &self,
                f: &MemoryFilter,
                nodes: &[NodeRid],
                preds: Option<&[String]>,
                dir: Direction,
                per_node_limit: Option<u32>,
            ) -> Result<Vec<Edge>, StoreError> {
                self.reads().edges(f, nodes, preds, dir, per_node_limit)
            }
            fn mentions_in(&self, memories: &[MemRid]) -> Result<Vec<Mention>, StoreError> {
                self.reads().mentions_in(memories)
            }
            fn links(
                &self,
                memories: &[MemRid],
                dir: Direction,
                types: Option<&[LinkType]>,
                per_memory_limit: u32,
            ) -> Result<Vec<Link>, StoreError> {
                self.reads().links(memories, dir, types, per_memory_limit)
            }
            fn nodes(&self, rids: &[NodeRid]) -> Result<Vec<Node>, StoreError> {
                crate::rows::nodes(self.reads().0, rids)
            }
            fn nodes_by_key(&self, keys: &[NameKey]) -> Result<Vec<Node>, StoreError> {
                self.reads().nodes_by_key(keys)
            }
            fn node_by_ref(&self, short: &ShortRef) -> Result<Vec<Node>, StoreError> {
                self.reads().node_by_ref(short)
            }
            fn node_by_identity(&self, id: &str) -> Result<Option<Node>, StoreError> {
                self.reads().node_by_identity(id)
            }
            fn self_node(&self) -> Result<Option<Node>, StoreError> {
                self.reads().self_node()
            }
            fn nodes_fuzzy(&self, name: &str, only: &[&str], except: &[&str], limit: u32) -> Result<Vec<Node>, StoreError> {
                self.reads().nodes_fuzzy(name, only, except, limit)
            }
            fn nodes_of_kinds(&self, only: &[&str], except: &[&str], after: Option<NodeRid>, limit: u32) -> Result<Vec<Node>, StoreError> {
                self.reads().nodes_of_kinds(only, except, after, limit)
            }
            fn merged_members(&self, node: NodeRid) -> Result<Vec<NodeRid>, StoreError> {
                Ok(crate::merges::group(self.reads().0, node.0 as i64)?
                    .into_iter()
                    .skip(1)
                    .map(|r| NodeRid(r as u64))
                    .collect())
            }
            fn merged_into(&self, rids: &[NodeRid]) -> Result<Vec<(NodeRid, NodeRid)>, StoreError> {
                let ids: Vec<i64> = rids.iter().map(|r| r.0 as i64).collect();
                let mut v: Vec<(NodeRid, NodeRid)> = crate::merges::canon(self.reads().0, &ids)?
                    .into_iter()
                    .map(|(a, b)| (NodeRid(a as u64), NodeRid(b as u64)))
                    .collect();
                v.sort();
                Ok(v)
            }
            fn spans_of(&self, node: NodeRid) -> Result<Vec<MentionSpan>, StoreError> {
                self.reads().spans_of(node)
            }
            fn spaces(&self) -> Result<Vec<EmbeddingSpace>, StoreError> {
                self.reads().spaces()
            }
            fn codes(&self, space: SpaceId) -> Result<Vec<CodeRow>, StoreError> {
                self.reads().codes(space)
            }
            fn codes_of(&self, space: SpaceId, memories: &[MemRid]) -> Result<Vec<(MemRid, CodeRow)>, StoreError> {
                self.reads().codes_of(space, memories)
            }
            fn vectors(&self, space: SpaceId, rids: &[VecRid]) -> Result<Vec<VectorRow>, StoreError> {
                self.reads().vectors(space, rids)
            }
            fn pipeline_depth(&self) -> Result<PipelineDepth, StoreError> {
                self.reads().pipeline_depth()
            }
            fn idempotent_response(&self, caller: &CredentialId, key: &str) -> Result<Option<StoredResponse>, StoreError> {
                self.reads().idempotent_response(caller, key)
            }
            fn leased_job(&self, job: JobRid) -> Result<Option<Lease>, StoreError> {
                crate::episodes::leased_job(self.reads().0, job)
            }
            fn job_payload(&self, job: JobRid) -> Result<Option<String>, StoreError> {
                crate::episodes::job_payload(self.reads().0, job)
            }
            fn episode(&self, rid: EpisodeRid) -> Result<Option<(Episode, Vec<EpisodeMessage>)>, StoreError> {
                crate::episodes::episode(self.reads().0, rid)
            }
            fn episode_by_id(&self, id: &agent_memory_core::ports::Uuid) -> Result<Option<EpisodeRid>, StoreError> {
                crate::episodes::episode_by_id(self.reads().0, id)
            }
            fn evidence_of(&self, memories: &[MemRid]) -> Result<Vec<Evidence>, StoreError> {
                crate::episodes::evidence_of(self.reads().0, memories)
            }
            fn evidence_in(&self, episode: EpisodeRid) -> Result<Vec<Evidence>, StoreError> {
                crate::episodes::evidence_in(self.reads().0, episode)
            }
            fn message_authors(&self, episode: EpisodeRid) -> Result<Vec<(u32, NodeRid)>, StoreError> {
                crate::episode_search::message_authors(self.reads().0, episode)
            }
            fn episodes_by_ref(&self, r: &str) -> Result<Vec<EpisodeRid>, StoreError> {
                crate::threads::episodes_by_ref(self.reads().0, r)
            }
            fn session_infos(&self, ids: &[String]) -> Result<Vec<agent_memory_core::model::thread::SessionInfo>, StoreError> {
                crate::threads::session_infos(self.reads().0, ids)
            }
            fn seen_messages(&self, sessions: &[SessionRid], hashes: &[i64]) -> Result<Vec<i64>, StoreError> {
                crate::threads::seen_messages(self.reads().0, sessions, hashes)
            }
            // P1a-A11: export (storage §14)
            fn export_rids(&self, table: ExportTable, after: u64, limit: u32) -> Result<Vec<u64>, StoreError> {
                self.reads().export_rids(table, after, limit)
            }
            fn session_rows(&self, rids: &[SessionRid]) -> Result<Vec<(SessionRid, SessionRec)>, StoreError> {
                self.reads().session_rows(rids)
            }
            fn node_by_id(&self, id: &agent_memory_core::ports::Uuid) -> Result<Option<NodeRid>, StoreError> {
                self.reads().node_by_id(id)
            }
            fn signals_in(&self, memories: &[MemRid]) -> Result<Vec<SignalWrite>, StoreError> {
                self.reads().signals_in(memories)
            }
            fn spans_in(&self, target: SpanTarget, rids: &[u64]) -> Result<Vec<MentionSpan>, StoreError> {
                self.reads().spans_in(target, rids)
            }
            fn vector_rows(&self, space: SpaceId, after: VecRid, limit: u32) -> Result<Vec<VectorRow>, StoreError> {
                self.reads().vector_rows(space, after, limit)
            }
            fn tombstones(&self, offset: u64, limit: u32) -> Result<Vec<TombstoneRec>, StoreError> {
                self.reads().tombstones(offset, limit)
            }
            fn tombstone(&self, id: &str) -> Result<Option<TombstoneRec>, StoreError> {
                self.reads().tombstone(id)
            }
            fn export(&self, opts: &ExportOpts, sink: &mut dyn RecordSink) -> Result<ExportStats, StoreError> {
                agent_memory_core::write::export::export_page(self, opts, sink)
            }
            // P1a-A11 end
            // P1b-B6: identity
            fn core_memories(&self, statuses: &[CoreStatus]) -> Result<Vec<CoreMemory>, StoreError> {
                crate::identity::core_memories(self.reads().0, statuses)
            }
            fn cores(&self, rids: &[CoreRid]) -> Result<Vec<CoreMemory>, StoreError> {
                crate::identity::cores_by_rid(self.reads().0, rids)
            }
            fn core_by_ref(&self, short: &ShortRef) -> Result<Vec<CoreMemory>, StoreError> {
                crate::identity::core_by_ref(self.reads().0, short)
            }
            fn relationship(&self, counterpart: NodeRid) -> Result<Option<CoreMemory>, StoreError> {
                crate::identity::relationship(self.reads().0, counterpart)
            }
            fn identity_log(&self, q: &IdentityQuery) -> Result<Vec<IdentityLogRow>, StoreError> {
                crate::identity::identity_log(self.reads().0, q)
            }
            fn identity_change(&self, seq: u64) -> Result<Option<IdentityLogRow>, StoreError> {
                crate::identity::identity_change(self.reads().0, seq)
            }
            fn identity_lineage(&self, change: u64) -> Result<Vec<LineageRow>, StoreError> {
                crate::identity::identity_lineage(self.reads().0, change)
            }
            fn entity_stats(&self, node: NodeRid) -> Result<Option<EntityStats>, StoreError> {
                crate::identity::entity_stats(self.reads().0, node)
            }
            // P1b-B6 end
            // P1b-B7: forgetting a person
            fn texts_containing(&self, forms: &[String], kind: TextKind, after: u64, limit: u32) -> Result<Vec<TextRow>, StoreError> {
                crate::forget::texts_containing(self.reads().0, forms, kind, after, limit)
            }
            fn forget_log(&self, seq: u64) -> Result<Option<ForgetLogEntry>, StoreError> {
                crate::forget::forget_log(self.reads().0, seq)
            }
            fn forget_logs(&self) -> Result<Vec<ForgetLogEntry>, StoreError> {
                crate::forget::forget_logs(self.reads().0)
            }
            // P1b-B7 end
            // P1b-B2
            fn self_report_stats(&self, model: &str, dimension: &str) -> Result<Option<SelfReportStat>, StoreError> {
                crate::appraisal::self_report_stats(self.reads().0, model, dimension)
            }
            fn trajectory_window(&self, trajectory: &str, from: Millis, to: Millis, limit: u32) -> Result<Vec<MemRid>, StoreError> {
                crate::appraisal::trajectory_window(self.reads().0, trajectory, from, to, limit)
            }
            fn meta_value(&self, key: &str) -> Result<Option<String>, StoreError> {
                crate::appraisal::meta_value(self.reads().0, key)
            }
            // P1b-B2 end
            // P1b-B3
            fn activations(&self, rids: &[MemRid]) -> Result<Vec<(MemRid, agent_memory_core::model::activation::Activation)>, StoreError> {
                crate::activation::activations(self.reads().0, rids)
            }
            fn tier_due(&self, now: Millis, limit: u32) -> Result<Vec<MemRid>, StoreError> {
                crate::activation::tier_due(self.reads().0, now, limit)
            }
            fn pinned(&self, rids: &[MemRid], now: Millis) -> Result<Vec<MemRid>, StoreError> {
                crate::activation::pinned(self.reads().0, rids, now)
            }
            fn exposures_of(&self, rids: &[MemRid]) -> Result<Vec<Exposure>, StoreError> {
                crate::activation::exposures_of(self.reads().0, rids)
            }
            fn archive_due(&self, now: Millis, limit: u32) -> Result<Vec<MemRid>, StoreError> {
                crate::activation::archive_due(self.reads().0, now, limit)
            }
            fn detail_archived(&self, rids: &[MemRid]) -> Result<Vec<(MemRid, bool)>, StoreError> {
                crate::activation::detail_archived(self.reads().0, rids)
            }
            // P1b-B3 end
            // P1b-B11
            fn lexical_episodes(&self, q: &LexQuery, authors: &[NodeRid], limit: u32) -> Result<Vec<EpisodeHit>, StoreError> {
                crate::episode_search::lexical_episodes(self.reads().0, q, authors, limit)
            }
            // P1b-B11 end
            // P1b-gaps
            fn support_counts(&self, rids: &[MemRid]) -> Result<Vec<(MemRid, u32)>, StoreError> {
                crate::activation::support_counts(self.reads().0, rids)
            }
            // P1b-gaps end
            fn feedback_marks(&self, rids: &[MemRid]) -> Result<Vec<FeedbackMark>, StoreError> {
                crate::activation::feedback_marks(self.reads().0, rids)
            }
            fn utilities(&self, rids: &[MemRid]) -> Result<Vec<(MemRid, Utility)>, StoreError> {
                crate::activation::utilities(self.reads().0, rids)
            }
            fn source_by_uri(&self, uri: &str) -> Result<Option<Source>, StoreError> {
                crate::sources::by_uri(self.reads().0, uri)
            }
            fn sources(&self, rids: &[SourceRid]) -> Result<Vec<Source>, StoreError> {
                crate::sources::by_rids(self.reads().0, rids)
            }
            fn source_by_ref(&self, short: &str) -> Result<Vec<Source>, StoreError> {
                crate::sources::by_ref(self.reads().0, short)
            }
            fn sources_of_node(&self, node: NodeRid) -> Result<Vec<Source>, StoreError> {
                crate::sources::by_node(self.reads().0, node)
            }
            fn source_chunks(&self, source: SourceRid) -> Result<Vec<SourceChunk>, StoreError> {
                crate::sources::chunks(self.reads().0, source)
            }
            fn staged(&self, trajectory: Option<&str>, limit: u32) -> Result<Vec<MemRid>, StoreError> {
                crate::appraisal::staged(self.reads().0, trajectory, limit)
            }
        }
    };
}

pub(crate) use read_impl;

fn rids_in_order<T, K: PartialEq + Copy>(wanted: &[K], mut found: Vec<T>, key: impl Fn(&T) -> K) -> Vec<T> {
    let mut out = Vec::with_capacity(found.len());
    for w in wanted {
        if let Some(i) = found.iter().position(|x| key(x) == *w) {
            out.push(found.swap_remove(i));
        }
    }
    out
}

/// The SQL of the filter every method applies (storage §5 rule 2), for the alias `m`: the status
/// set as literals (rule 7), validity, trust and personal rows; and its parameters.
pub fn filter_sql(f: &MemoryFilter, sql: &mut String, args: &mut Vec<rusqlite::types::Value>) {
    use rusqlite::types::Value;
    let statuses: Vec<String> = f.statuses.iter().map(|s| s.as_int().to_string()).collect();
    let own = f.own_trajectory.clone();
    match (statuses.is_empty(), own) {
        (false, Some(t)) => {
            sql.push_str(&format!(
                " AND (m.status IN ({}) OR (m.status = 1 AND m.trajectory_id = ?))",
                statuses.join(",")
            ));
            args.push(Value::Text(t));
        }
        (false, None) => sql.push_str(&format!(" AND m.status IN ({})", statuses.join(","))),
        (true, Some(t)) => {
            sql.push_str(" AND m.status = 1 AND m.trajectory_id = ?");
            args.push(Value::Text(t));
        }
        (true, None) => sql.push_str(" AND 0"),
    }
    if let TimeSel::Current(t) | TimeSel::AsOf(t) = f.at {
        sql.push_str(" AND m.valid_from <= ? AND (m.valid_to IS NULL OR m.valid_to > ?)");
        args.push(Value::Integer(t));
        args.push(Value::Integer(t));
    }
    if let Some(t) = f.min_trust {
        sql.push_str(" AND m.trust <= ?");
        args.push(Value::Integer(t.as_int()));
    }
    if !f.include_personal {
        sql.push_str(" AND m.sensitivity = 0");
    }
}

impl Reads<'_> {
    pub fn revision(&self) -> Result<Revision, StoreError> {
        let n: i64 = self
            .0
            .query_row("SELECT coalesce(max(seq), 0) FROM ops_log", [], |r| r.get(0))
            .map_err(|e| err("revision", e))?;
        Ok(Revision(n as u64))
    }

    pub fn memories(&self, rids: &[MemRid]) -> Result<Vec<Memory>, StoreError> {
        let mut found = Vec::with_capacity(rids.len());
        for chunk in rids.chunks(500) {
            let sql = format!("{} WHERE m.rid IN ({})", rows::MEMORY_SELECT, marks(chunk.len()));
            let mut st = self.0.prepare_cached(&sql).map_err(|e| err("memories", e))?;
            let ids: Vec<i64> = chunk.iter().map(|r| r.0 as i64).collect();
            let it = st
                .query_map(params_from_iter(ids.iter()), rows::memory)
                .map_err(|e| err("memories", e))?;
            for m in it {
                found.push(m.map_err(|e| err("memories", e))?);
            }
        }
        Ok(rids_in_order(rids, found, |m| m.rid))
    }

    fn rid_list(&self, op: &str, sql: &str, p: impl rusqlite::Params) -> Result<Vec<i64>, StoreError> {
        let mut st = self.0.prepare_cached(sql).map_err(|e| err(op, e))?;
        let v = st
            .query_map(p, |r| r.get::<_, i64>(0))
            .map_err(|e| err(op, e))?
            .collect::<rusqlite::Result<Vec<i64>>>()
            .map_err(|e| err(op, e))?;
        Ok(v)
    }

    pub fn by_ref(&self, short: &str) -> Result<Vec<MemRid>, StoreError> {
        let v = self.rid_list("by_ref", "SELECT rid FROM memories WHERE ref = ? ORDER BY rid", [short])?;
        Ok(v.into_iter().map(|r| MemRid(r as u64)).collect())
    }

    pub fn by_id(&self, id: &agent_memory_core::ports::Uuid) -> Result<Option<MemRid>, StoreError> {
        let v = self.rid_list("by_id", "SELECT rid FROM memories WHERE id = ?", [id.hyphenated()])?;
        Ok(v.first().map(|r| MemRid(*r as u64)))
    }

    pub fn details(&self, rids: &[MemRid]) -> Result<Vec<(MemRid, String)>, StoreError> {
        let mut found = Vec::new();
        for chunk in rids.chunks(500) {
            let sql = format!(
                "SELECT memory_rid, detail FROM memory_details WHERE memory_rid IN ({})",
                marks(chunk.len())
            );
            let mut st = self.0.prepare_cached(&sql).map_err(|e| err("details", e))?;
            let it = st
                .query_map(params_from_iter(ints(&chunk.iter().map(|r| r.0 as i64).collect::<Vec<_>>())), |r| {
                    Ok((MemRid(r.get::<_, i64>(0)? as u64), r.get::<_, String>(1)?))
                })
                .map_err(|e| err("details", e))?;
            for x in it {
                found.push(x.map_err(|e| err("details", e))?);
            }
        }
        Ok(rids_in_order(rids, found, |x| x.0))
    }

    pub fn link_hints(&self, rids: &[MemRid]) -> Result<Vec<(MemRid, LinkHints)>, StoreError> {
        let mut found = Vec::new();
        for chunk in rids.chunks(500) {
            let sql = format!(
                "SELECT memory_rid, about, entity_kinds FROM memory_link_hints WHERE memory_rid IN ({})",
                marks(chunk.len())
            );
            let mut st = self.0.prepare_cached(&sql).map_err(|e| err("link_hints", e))?;
            let it = st
                .query_map(params_from_iter(ints(&chunk.iter().map(|r| r.0 as i64).collect::<Vec<_>>())), |r| {
                    Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
                })
                .map_err(|e| err("link_hints", e))?;
            for x in it {
                let (rid, about, kinds) = x.map_err(|e| err("link_hints", e))?;
                let h = LinkHints {
                    about: json::parse_array(&about).ok_or_else(|| rows::integrity("link hints"))?,
                    entity_kinds: json::parse_object(&kinds).ok_or_else(|| rows::integrity("link hints"))?,
                };
                if !h.is_empty() {
                    found.push((MemRid(rid as u64), h));
                }
            }
        }
        Ok(rids_in_order(rids, found, |x| x.0))
    }

    pub fn by_text_hash(&self, hash: u64) -> Result<Vec<MemRid>, StoreError> {
        let v = self.rid_list(
            "by_text_hash",
            "SELECT rid FROM memories WHERE text_hash = ? AND status IN (1,2,3,4) ORDER BY rid",
            [rows::hash_to_db(hash)],
        )?;
        Ok(v.into_iter().map(|r| MemRid(r as u64)).collect())
    }

    pub fn memories_where(&self, op: &str, where_sql: &str, args: Vec<rusqlite::types::Value>) -> Result<Vec<Memory>, StoreError> {
        let sql = format!("{} WHERE {where_sql}", rows::MEMORY_SELECT);
        let mut st = self.0.prepare_cached(&sql).map_err(|e| err(op, e))?;
        let it = st.query_map(params_from_iter(args), rows::memory).map_err(|e| err(op, e))?;
        it.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| err(op, e))
    }

    pub fn rules(&self, scope: Option<RuleScope>) -> Result<Vec<Memory>, StoreError> {
        match scope {
            Some(s) => self.memories_where(
                "rules",
                "m.authority = 4 AND m.rule_scope = ? ORDER BY m.rid",
                vec![rusqlite::types::Value::Integer(s.as_int())],
            ),
            None => self.memories_where("rules", "m.authority = 4 ORDER BY m.rid", vec![]),
        }
    }

    pub fn rule_by_key(&self, key: &str) -> Result<Option<Memory>, StoreError> {
        let v = self.memories_where(
            "rule_by_key",
            "m.rule_key = ? AND m.status IN (0,2) AND m.valid_to IS NULL",
            vec![rusqlite::types::Value::Text(key.to_string())],
        )?;
        Ok(v.into_iter().next())
    }

    /// H5 / H6: one covering-index range scan per node and direction.
    pub fn edges(
        &self,
        f: &MemoryFilter,
        nodes: &[NodeRid],
        preds: Option<&[String]>,
        dir: Direction,
        limit: Option<u32>,
    ) -> Result<Vec<Edge>, StoreError> {
        use rusqlite::types::Value;
        let mut out = Vec::new();
        for (end, wanted) in [("subject_rid", dir != Direction::In), ("object_rid", dir != Direction::Out)] {
            if !wanted {
                continue;
            }
            let index = if end == "subject_rid" { "mem_edges_out" } else { "mem_edges_in" };
            let mut sql = format!(
                "SELECT m.rid, m.subject_rid, m.predicate, m.object_rid, m.valid_from, m.valid_to, m.recorded_at, m.trust, m.status
                 FROM memories m INDEXED BY {index}
                 WHERE m.{end} = ? AND m.{end} IS NOT NULL AND m.status IN (2,3,4)"
            );
            let mut tail = Vec::new();
            filter_sql(f, &mut sql, &mut tail);
            if let Some(p) = preds {
                sql.push_str(&format!(" AND m.predicate IN ({})", marks(p.len())));
                tail.extend(p.iter().map(|x| Value::Text(x.clone())));
            }
            sql.push_str(" ORDER BY m.predicate, m.valid_from DESC, m.rid DESC");
            if let Some(l) = limit {
                sql.push_str(&format!(" LIMIT {l}"));
            }
            let mut st = self.0.prepare_cached(&sql).map_err(|e| err("edges", e))?;
            for node in nodes {
                let group = crate::merges::group(self.0, node.0 as i64)?;
                let mut v = Vec::new();
                for member in &group {
                    let mut args = vec![Value::Integer(*member)];
                    args.extend(tail.iter().cloned());
                    let it = st
                        .query_map(params_from_iter(args), |r| {
                            Ok(Edge {
                                memory: MemRid(r.get::<_, i64>(0)? as u64),
                                subject: NodeRid(r.get::<_, i64>(1)? as u64),
                                predicate: r.get(2)?,
                                object: NodeRid(r.get::<_, i64>(3)? as u64),
                                valid_from: r.get(4)?,
                                valid_to: r.get(5)?,
                                recorded_at: r.get(6)?,
                                trust: Trust::from_int(r.get(7)?).unwrap_or(Trust::External),
                                status: Status::from_int(r.get(8)?).unwrap_or(Status::Active),
                            })
                        })
                        .map_err(|e| err("edges", e))?;
                    for e in it {
                        v.push(e.map_err(|e| err("edges", e))?);
                    }
                }
                if group.len() > 1 {
                    // C6b: the nodes merged into this one answer as it, in the one order and limit.
                    v.sort_by(|a, b| {
                        a.predicate
                            .cmp(&b.predicate)
                            .then(b.valid_from.cmp(&a.valid_from))
                            .then(b.memory.cmp(&a.memory))
                    });
                    v.dedup_by_key(|e| e.memory);
                    if let Some(l) = limit {
                        v.truncate(l as usize);
                    }
                }
                out.extend(v);
            }
        }
        // C6b: both ends name surviving nodes.
        let ends: Vec<i64> = out.iter().flat_map(|e| [e.subject.0 as i64, e.object.0 as i64]).collect();
        let canon = crate::merges::canon(self.0, &ends)?;
        if !canon.is_empty() {
            for e in &mut out {
                let c = |n: NodeRid| canon.get(&(n.0 as i64)).map_or(n, |x| NodeRid(*x as u64));
                e.subject = c(e.subject);
                e.object = c(e.object);
            }
        }
        Ok(out)
    }

    pub fn mentions_in(&self, memories: &[MemRid]) -> Result<Vec<Mention>, StoreError> {
        let mut out = Vec::new();
        let mut st = self
            .0
            .prepare_cached("SELECT node_rid, role, at FROM mentions WHERE memory_rid = ? ORDER BY role, node_rid")
            .map_err(|e| err("mentions_in", e))?;
        for m in memories {
            let it = st
                .query_map([m.0 as i64], |r| {
                    Ok(Mention {
                        node: NodeRid(r.get::<_, i64>(0)? as u64),
                        memory: *m,
                        role: r.get::<_, i64>(1)? as i32,
                        at: r.get(2)?,
                    })
                })
                .map_err(|e| err("mentions_in", e))?;
            for x in it {
                out.push(x.map_err(|e| err("mentions_in", e))?);
            }
        }
        // C6b: a mention of a merged node is a mention of its survivor.
        let canon = crate::merges::canon(self.0, &out.iter().map(|m| m.node.0 as i64).collect::<Vec<_>>())?;
        if !canon.is_empty() {
            for m in &mut out {
                if let Some(c) = canon.get(&(m.node.0 as i64)) {
                    m.node = NodeRid(*c as u64);
                }
            }
            let mut seen = std::collections::HashSet::new();
            out.retain(|m| seen.insert((m.memory, m.node, m.role)));
        }
        Ok(out)
    }

    pub fn links(&self, memories: &[MemRid], dir: Direction, types: Option<&[LinkType]>, limit: u32) -> Result<Vec<Link>, StoreError> {
        let types_sql = types
            .map(|t| {
                format!(
                    " AND type IN ({})",
                    t.iter().map(|x| x.as_int().to_string()).collect::<Vec<_>>().join(",")
                )
            })
            .unwrap_or_default();
        let cols = "SELECT from_rid, type, to_rid, weight, created_at FROM links";
        let mut parts = Vec::new();
        if dir != Direction::In {
            parts.push(format!("{cols} WHERE from_rid = ?1{types_sql}"));
        }
        if dir != Direction::Out {
            parts.push(format!("{cols} WHERE to_rid = ?1{types_sql}"));
        }
        let sql = format!("{} ORDER BY 5 DESC, 2, 1, 3 LIMIT {limit}", parts.join(" UNION "));
        let mut st = self.0.prepare_cached(&sql).map_err(|e| err("links", e))?;
        let mut out = Vec::new();
        for m in memories {
            let it = st
                .query_map([m.0 as i64], |r| {
                    Ok(Link {
                        from: MemRid(r.get::<_, i64>(0)? as u64),
                        kind: LinkType::from_int(r.get(1)?).unwrap_or(LinkType::Related),
                        to: MemRid(r.get::<_, i64>(2)? as u64),
                        weight: r.get::<_, f64>(3)? as f32,
                        created_at: r.get(4)?,
                    })
                })
                .map_err(|e| err("links", e))?;
            for x in it {
                out.push(x.map_err(|e| err("links", e))?);
            }
        }
        Ok(out)
    }

    pub fn nodes_by_key(&self, keys: &[NameKey]) -> Result<Vec<Node>, StoreError> {
        if keys.is_empty() {
            return Ok(vec![]);
        }
        let m = marks(keys.len());
        let sql = format!(
            "SELECT rid FROM nodes WHERE name_key IN ({m}) AND merged_into IS NULL
             UNION SELECT merged_into FROM nodes WHERE name_key IN ({m}) AND merged_into IS NOT NULL
             UNION SELECT COALESCE(n.merged_into, n.rid) FROM node_aliases a JOIN nodes n ON n.rid = a.node_rid
             WHERE a.alias_key IN ({m}) ORDER BY 1"
        );
        let args: Vec<&str> = keys.iter().chain(keys.iter()).chain(keys.iter()).map(String::as_str).collect();
        let rids = self.rid_list("nodes_by_key", &sql, params_from_iter(args))?;
        rows::nodes(self.0, &rids.into_iter().map(|r| NodeRid(r as u64)).collect::<Vec<_>>())
    }

    pub fn node_by_ref(&self, short: &str) -> Result<Vec<Node>, StoreError> {
        let rids = self.rid_list(
            "node_by_ref",
            "SELECT DISTINCT COALESCE(merged_into, rid) FROM nodes WHERE ref = ? ORDER BY 1",
            [short],
        )?;
        rows::nodes(self.0, &rids.into_iter().map(|r| NodeRid(r as u64)).collect::<Vec<_>>())
    }

    pub fn node_by_identity(&self, id: &str) -> Result<Option<Node>, StoreError> {
        let Some((ns, ext)) = id.split_once(':') else { return Ok(None) };
        let rids = self.rid_list(
            "node_by_identity",
            "SELECT COALESCE(n.merged_into, n.rid) FROM node_identities i JOIN nodes n ON n.rid = i.node_rid
             WHERE i.namespace = ? AND i.external_id = ?",
            params![ns, ext],
        )?;
        Ok(
            rows::nodes(self.0, &rids.into_iter().map(|r| NodeRid(r as u64)).collect::<Vec<_>>())?
                .into_iter()
                .next(),
        )
    }

    /// Trigram candidates: each 3-character shingle of the name's key (with `_` and with a space
    /// between words, since `node_names` holds the raw names) as an FTS5 phrase, OR'd, ranked by
    /// bm25 over `node_names` (name and aliases); merged nodes and the self node left out.
    pub fn nodes_fuzzy(&self, name: &str, only: &[&str], except: &[&str], limit: u32) -> Result<Vec<Node>, StoreError> {
        use rusqlite::types::Value;
        let key = agent_memory_core::text::name_key(name);
        let mut grams: Vec<String> = agent_memory_core::text::shingles(&key)
            .into_iter()
            .chain(agent_memory_core::text::shingles(&key.replace('_', " ")))
            .filter(|g| !g.trim().is_empty())
            .map(|g| format!("\"{}\"", g.replace('"', "\"\"")))
            .collect();
        grams.sort();
        grams.dedup();
        if grams.is_empty() {
            return Ok(vec![]);
        }
        let mut sql = String::from(
            "SELECT f.rowid FROM node_names f JOIN nodes n ON n.rid = f.rowid
             WHERE node_names MATCH ? AND n.merged_into IS NULL AND n.is_self = 0",
        );
        let mut args = vec![Value::Text(grams.join(" OR "))];
        if !only.is_empty() {
            sql.push_str(&format!(" AND n.kind IN ({})", marks(only.len())));
            args.extend(only.iter().map(|k| Value::Text((*k).to_string())));
        }
        if !except.is_empty() {
            sql.push_str(&format!(" AND n.kind NOT IN ({})", marks(except.len())));
            args.extend(except.iter().map(|k| Value::Text((*k).to_string())));
        }
        sql.push_str(" ORDER BY f.rank LIMIT ?");
        args.push(Value::Integer(i64::from(limit)));
        let rids = self.rid_list("nodes_fuzzy", &sql, params_from_iter(args))?;
        rows::nodes(self.0, &rids.into_iter().map(|r| NodeRid(r as u64)).collect::<Vec<_>>())
    }

    pub fn nodes_of_kinds(&self, only: &[&str], except: &[&str], after: Option<NodeRid>, limit: u32) -> Result<Vec<Node>, StoreError> {
        let mut sql = String::from("SELECT rid FROM nodes WHERE merged_into IS NULL AND rid > ?");
        let mut args: Vec<rusqlite::types::Value> = vec![rusqlite::types::Value::Integer(after.map_or(0, |a| a.0 as i64))];
        if !only.is_empty() {
            sql.push_str(&format!(" AND kind IN ({})", marks(only.len())));
            args.extend(only.iter().map(|k| rusqlite::types::Value::Text((*k).to_string())));
        }
        if !except.is_empty() {
            sql.push_str(&format!(" AND kind NOT IN ({})", marks(except.len())));
            args.extend(except.iter().map(|k| rusqlite::types::Value::Text((*k).to_string())));
        }
        sql.push_str(" ORDER BY rid LIMIT ?");
        args.push(rusqlite::types::Value::Integer(i64::from(limit)));
        let rids = self.rid_list("nodes_of_kinds", &sql, params_from_iter(args))?;
        rows::nodes(self.0, &rids.into_iter().map(|r| NodeRid(r as u64)).collect::<Vec<_>>())
    }

    pub fn self_node(&self) -> Result<Option<Node>, StoreError> {
        let rids = self.rid_list("self_node", "SELECT rid FROM nodes WHERE is_self = 1", [])?;
        Ok(
            rows::nodes(self.0, &rids.into_iter().map(|r| NodeRid(r as u64)).collect::<Vec<_>>())?
                .into_iter()
                .next(),
        )
    }

    /// The spans of the node and of the nodes merged into it (C6b), each with its own node.
    pub fn spans_of(&self, node: NodeRid) -> Result<Vec<MentionSpan>, StoreError> {
        let mut out = Vec::new();
        for member in crate::merges::group(self.0, node.0 as i64)? {
            out.extend(self.spans_of_one(NodeRid(member as u64))?);
        }
        Ok(out)
    }

    fn spans_of_one(&self, node: NodeRid) -> Result<Vec<MentionSpan>, StoreError> {
        let mut st = self
            .0
            .prepare_cached(
                "SELECT target, target_rid, start, len FROM mention_spans WHERE node_rid = ? ORDER BY target, target_rid, start",
            )
            .map_err(|e| err("spans_of", e))?;
        let it = st
            .query_map([node.0 as i64], |r| {
                Ok(MentionSpan {
                    node,
                    target: SpanTarget::from_int(r.get(0)?).unwrap_or(SpanTarget::Gist),
                    target_rid: r.get::<_, i64>(1)? as u64,
                    start: r.get::<_, i64>(2)? as u32,
                    len: r.get::<_, i64>(3)? as u32,
                })
            })
            .map_err(|e| err("spans_of", e))?;
        it.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| err("spans_of", e))
    }

    pub fn pipeline_depth(&self) -> Result<PipelineDepth, StoreError> {
        let pending: i64 = self
            .0
            .query_row("SELECT count(*) FROM memories WHERE stage < 4", [], |r| r.get(0))
            .map_err(|e| err("pipeline_depth", e))?;
        let mut d = PipelineDepth {
            pending_memories: pending as u64,
            ..Default::default()
        };
        let mut st = self
            .0
            .prepare_cached("SELECT state, count(*) FROM pipeline_jobs GROUP BY state")
            .map_err(|e| err("pipeline_depth", e))?;
        let it = st
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)? as u64)))
            .map_err(|e| err("pipeline_depth", e))?;
        for x in it {
            match x.map_err(|e| err("pipeline_depth", e))? {
                (0, n) => d.ready_jobs = n,
                (1, n) => d.leased_jobs = n,
                (_, n) => d.dead_jobs += n,
            }
        }
        Ok(d)
    }

    pub fn idempotent_response(&self, caller: &str, key: &str) -> Result<Option<StoredResponse>, StoreError> {
        let row = self
            .0
            .query_row(
                "SELECT input_hash, response, seq, at FROM ops_log WHERE caller = ? AND idempotency_key = ?",
                params![caller, key],
                |r| {
                    Ok((
                        r.get::<_, Option<String>>(0)?,
                        r.get::<_, Option<Vec<u8>>>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, i64>(3)?,
                    ))
                },
            )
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
}
