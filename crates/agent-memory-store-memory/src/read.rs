//! The read side of the memory backend, shared by snapshots and write transactions: each port
//! method is a function of the store's [`State`].

use agent_memory_core::model::enums::{Authority, RuleScope, Stage, Status};
use agent_memory_core::ports::Uuid;
use agent_memory_core::storage::*;

use crate::state::{JobState, State};

/// Implements `ReadTxn` for a type with `fn st(&self) -> &State`.
macro_rules! read_impl {
    ($t:ty) => {
        impl ReadTxn for $t {
            fn revision(&self) -> Result<Revision, StoreError> {
                Ok(Revision(self.st().counters.revision))
            }
            fn knowledge_revision(&self) -> Result<Revision, StoreError> {
                Ok(self.st().knowledge_latest)
            }
            fn knowledge_cutover(&self) -> Result<Revision, StoreError> {
                Ok(self.st().knowledge_cutover)
            }
            fn episode_knowledge_revision(&self, episode: EpisodeRid) -> Result<Option<Revision>, StoreError> {
                Ok(self.st().episode_revisions.get(&episode).copied())
            }
            fn historical_episode(
                &self,
                episode: EpisodeRid,
                revision: Revision,
            ) -> Result<Option<(Episode, Vec<EpisodeMessage>)>, StoreError> {
                Ok(self.st().episode_at(episode, revision))
            }
            fn historical_memories(
                &self,
                revision: Revision,
                filter: &MemoryFilter,
                after: MemRid,
                limit: u32,
            ) -> Result<Vec<Memory>, StoreError> {
                self.st().historical_memories(revision, filter, after, limit)
            }
            fn historical_evidence(&self, memories: &[MemRid], revision: Revision) -> Result<Vec<Evidence>, StoreError> {
                let mut out: Vec<_> = self
                    .st()
                    .evidence
                    .iter()
                    .copied()
                    .filter(|e| memories.contains(&e.memory) && self.st().evidence_revisions.get(e).is_some_and(|k| *k <= revision))
                    .collect();
                out.sort();
                Ok(out)
            }
            fn memories(&self, rids: &[MemRid]) -> Result<Vec<Memory>, StoreError> {
                Ok(rids.iter().filter_map(|r| self.st().memories.get(r).cloned()).collect())
            }
            fn session_rid(&self, id: &str) -> Result<Option<SessionRid>, StoreError> {
                Ok(crate::notes::session_rid(self.st(), id))
            }
            fn notes(&self, scope: NoteScope, session: SessionRid) -> Result<Vec<Note>, StoreError> {
                Ok(crate::notes::notes(self.st(), scope, session))
            }
            fn note_deltas(&self, scope: NoteScope, session: SessionRid) -> Result<Vec<NoteDelta>, StoreError> {
                Ok(crate::notes::deltas(self.st(), scope, session))
            }
            fn watchpoints(&self, active_only: bool) -> Result<Vec<Watchpoint>, StoreError> {
                Ok(crate::notes::watchpoints(self.st(), active_only, false))
            }
            fn touch_watchpoints(&self, active_only: bool) -> Result<Vec<Watchpoint>, StoreError> {
                Ok(crate::notes::watchpoints(self.st(), active_only, true))
            }
            fn pending_watches_window(
                &self,
                after_due: Option<Millis>,
                through_due: Option<Millis>,
                offset: u32,
                limit: u32,
            ) -> Result<Vec<Watchpoint>, StoreError> {
                Ok(crate::notes::pending_watches_window(
                    self.st(),
                    after_due,
                    through_due,
                    offset,
                    limit,
                ))
            }
            fn events_since(&self, seq: EventSeq, limit: u32) -> Result<Vec<(EventSeq, NewEvent)>, StoreError> {
                Ok(self
                    .st()
                    .events
                    .iter()
                    .filter(|(s, _)| s.0 > seq.0)
                    .take(limit as usize)
                    .cloned()
                    .collect())
            }
            fn by_ref(&self, short: &ShortRef) -> Result<Vec<MemRid>, StoreError> {
                Ok(self.st().refs.get(short).cloned().unwrap_or_default())
            }
            fn by_id(&self, id: &agent_memory_core::ports::Uuid) -> Result<Option<MemRid>, StoreError> {
                Ok(crate::read::by_id(self.st(), id))
            }
            fn details(&self, rids: &[MemRid]) -> Result<Vec<(MemRid, String)>, StoreError> {
                Ok(rids
                    .iter()
                    .filter_map(|r| self.st().details.get(r).map(|d| (*r, d.clone())))
                    .collect())
            }
            fn link_hints(&self, rids: &[MemRid]) -> Result<Vec<(MemRid, LinkHints)>, StoreError> {
                Ok(rids
                    .iter()
                    .filter_map(|r| self.st().link_hints.get(r).map(|h| (*r, h.clone())))
                    .collect())
            }
            fn by_text_hash(&self, hash: u64) -> Result<Vec<MemRid>, StoreError> {
                Ok(crate::read::by_text_hash(self.st(), hash))
            }
            fn query(&self, q: &MemoryQuery) -> Result<Page<Memory>, StoreError> {
                Ok(crate::query::query(self.st(), q))
            }
            fn count(&self, q: &MemoryQuery, by: GroupBy) -> Result<Vec<(String, u64)>, StoreError> {
                Ok(crate::query::count(self.st(), q, by))
            }
            fn rules(&self, scope: Option<agent_memory_core::model::enums::RuleScope>) -> Result<Vec<Memory>, StoreError> {
                Ok(crate::read::rules(self.st(), scope))
            }
            fn rule_by_key(&self, key: &RuleKey) -> Result<Option<Memory>, StoreError> {
                Ok(crate::read::rule_by_key(self.st(), key))
            }
            fn recent(&self, f: &MemoryFilter, since: Millis, limit: u32) -> Result<Vec<MemRid>, StoreError> {
                Ok(crate::lexical::recent(self.st(), f, since, limit))
            }
            fn salient(&self, f: &MemoryFilter, min: f32, limit: u32) -> Result<Vec<MemRid>, StoreError> {
                Ok(crate::lexical::salient(self.st(), f, min, limit))
            }
            fn lexical_stats(&self, index: LexIndex) -> Result<LexStats, StoreError> {
                Ok(crate::lexical::stats(self.st(), index))
            }
            fn term_docs(&self, index: LexIndex, stems: &[String]) -> Result<Vec<u64>, StoreError> {
                Ok(crate::lexical::term_docs(self.st(), index, stems))
            }
            fn lexical(&self, f: &MemoryFilter, q: &LexQuery, limit: u32) -> Result<Vec<LexHit>, StoreError> {
                Ok(crate::lexical::lexical(self.st(), f, q, limit))
            }
            fn mentions_of(&self, node: NodeRid, order: MentionOrder, f: &MemoryFilter, limit: u32) -> Result<Page<Mention>, StoreError> {
                Ok(crate::lexical::mentions_of(self.st(), node, order, f, limit))
            }
            fn edges(
                &self,
                f: &MemoryFilter,
                nodes: &[NodeRid],
                preds: Option<&[String]>,
                dir: Direction,
                per_node_limit: Option<u32>,
            ) -> Result<Vec<Edge>, StoreError> {
                Ok(crate::read::edges(self.st(), f, nodes, preds, dir, per_node_limit))
            }
            fn mentions_in(&self, memories: &[MemRid]) -> Result<Vec<Mention>, StoreError> {
                let st = self.st();
                let mut seen = std::collections::HashSet::new();
                Ok(memories
                    .iter()
                    .flat_map(|r| st.mentions.get(r).cloned().unwrap_or_default())
                    .map(|m| Mention {
                        node: st.canon(m.node),
                        ..m
                    })
                    .filter(|m| seen.insert((m.memory, m.node, m.role)))
                    .collect())
            }
            fn links(
                &self,
                memories: &[MemRid],
                dir: Direction,
                types: Option<&[LinkType]>,
                per_memory_limit: u32,
            ) -> Result<Vec<Link>, StoreError> {
                Ok(crate::read::links(self.st(), memories, dir, types, per_memory_limit))
            }
            fn nodes(&self, rids: &[NodeRid]) -> Result<Vec<Node>, StoreError> {
                Ok(rids.iter().filter_map(|r| self.st().nodes.get(r).cloned()).collect())
            }
            fn nodes_by_key(&self, keys: &[NameKey]) -> Result<Vec<Node>, StoreError> {
                let mut rids: Vec<NodeRid> = keys
                    .iter()
                    .flat_map(|k| self.st().node_keys.get(k).cloned().unwrap_or_default())
                    .map(|r| self.st().canon(r))
                    .collect();
                rids.sort();
                rids.dedup();
                self.nodes(&rids)
            }
            fn node_by_ref(&self, short: &ShortRef) -> Result<Vec<Node>, StoreError> {
                let mut rids: Vec<NodeRid> = self
                    .st()
                    .node_refs
                    .get(short)
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|r| self.st().canon(r))
                    .collect();
                rids.sort();
                rids.dedup();
                self.nodes(&rids)
            }
            fn node_by_identity(&self, id: &str) -> Result<Option<Node>, StoreError> {
                Ok(self
                    .st()
                    .nodes
                    .values()
                    .find(|n| n.identities.iter().any(|i| i == id))
                    .and_then(|n| self.st().nodes.get(&self.st().canon(n.rid)))
                    .cloned())
            }
            fn self_node(&self) -> Result<Option<Node>, StoreError> {
                Ok(self.st().nodes.values().find(|n| n.is_self).cloned())
            }
            fn nodes_fuzzy(&self, name: &str, only: &[&str], except: &[&str], limit: u32) -> Result<Vec<Node>, StoreError> {
                let key = agent_memory_core::text::name_key(name);
                let query = agent_memory_core::text::shingles(&key);
                let mut scored: Vec<(usize, &Node)> = self
                    .st()
                    .nodes
                    .values()
                    .filter(|n| {
                        !n.is_self
                            && self.st().merged(n.rid).is_none()
                            && (only.is_empty() || only.contains(&n.kind.as_str()))
                            && !except.contains(&n.kind.as_str())
                    })
                    .filter_map(|n| {
                        let shared = std::iter::once(n.name_key.clone())
                            .chain(n.aliases.iter().map(|a| agent_memory_core::text::name_key(a)))
                            .map(|k| agent_memory_core::text::shingles(&k).intersection(&query).count())
                            .max()
                            .unwrap_or(0);
                        (shared > 0).then_some((shared, n))
                    })
                    .collect();
                scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.rid.cmp(&b.1.rid)));
                Ok(scored.into_iter().take(limit as usize).map(|(_, n)| n.clone()).collect())
            }
            fn nodes_of_kinds(&self, only: &[&str], except: &[&str], after: Option<NodeRid>, limit: u32) -> Result<Vec<Node>, StoreError> {
                Ok(self
                    .st()
                    .nodes
                    .values()
                    .filter(|n| {
                        after.is_none_or(|a| n.rid > a)
                            && self.st().merged(n.rid).is_none()
                            && (only.is_empty() || only.contains(&n.kind.as_str()))
                            && !except.contains(&n.kind.as_str())
                    })
                    .take(limit as usize)
                    .cloned()
                    .collect())
            }
            fn merged_members(&self, node: NodeRid) -> Result<Vec<NodeRid>, StoreError> {
                Ok(self.st().group(node).into_iter().skip(1).collect())
            }
            fn merged_into(&self, rids: &[NodeRid]) -> Result<Vec<(NodeRid, NodeRid)>, StoreError> {
                let mut v: Vec<(NodeRid, NodeRid)> = rids.iter().filter_map(|r| self.st().merged(*r).map(|m| (*r, m))).collect();
                v.sort();
                v.dedup();
                Ok(v)
            }
            fn spans_of(&self, node: NodeRid) -> Result<Vec<MentionSpan>, StoreError> {
                Ok(crate::read::spans_of(self.st(), node))
            }
            fn spaces(&self) -> Result<Vec<EmbeddingSpace>, StoreError> {
                Ok(self.st().spaces.clone())
            }
            fn codes(&self, space: SpaceId) -> Result<Vec<CodeRow>, StoreError> {
                Ok(crate::read::codes(self.st(), space, None))
            }
            fn codes_of(&self, space: SpaceId, memories: &[MemRid]) -> Result<Vec<(MemRid, CodeRow)>, StoreError> {
                Ok(crate::read::codes_of(self.st(), space, memories))
            }
            fn vectors(&self, space: SpaceId, rids: &[VecRid]) -> Result<Vec<VectorRow>, StoreError> {
                Ok(crate::read::vectors(self.st(), space, rids))
            }
            fn pipeline_depth(&self) -> Result<PipelineDepth, StoreError> {
                Ok(crate::read::pipeline_depth(self.st()))
            }
            fn has_claimable_jobs(&self, kinds: &[JobKind], now: Millis) -> Result<bool, StoreError> {
                Ok(self.st().jobs.values().any(|j| {
                    kinds.contains(&j.kind)
                        && j.next_attempt_at <= now
                        && (j.state == JobState::Ready || (j.state == JobState::Leased && j.lease_expires_at.is_some_and(|t| t <= now)))
                }))
            }
            fn idempotent_response(&self, caller: &CredentialId, key: &str) -> Result<Option<StoredResponse>, StoreError> {
                Ok(self.st().idem.get(&(caller.clone(), key.to_string())).cloned())
            }
            fn leased_job(&self, job: JobRid) -> Result<Option<Lease>, StoreError> {
                Ok(self
                    .st()
                    .jobs
                    .get(&job)
                    .filter(|j| j.state == crate::state::JobState::Leased)
                    .and_then(|j| {
                        Some(Lease {
                            job,
                            kind: j.kind,
                            target: j.target.clone(),
                            token: j.lease_token.clone()?,
                            attempts: j.attempts,
                        })
                    }))
            }
            fn lease_active(&self, job: JobRid, token: &str, now: Millis) -> Result<bool, StoreError> {
                Ok(self.st().jobs.get(&job).is_some_and(|j| {
                    j.state == crate::state::JobState::Leased
                        && j.lease_token.as_deref() == Some(token)
                        && j.lease_expires_at.is_some_and(|deadline| deadline > now)
                }))
            }
            fn job_payload(&self, job: JobRid) -> Result<Option<String>, StoreError> {
                Ok(self.st().jobs.get(&job).and_then(|j| j.payload.clone()))
            }
            fn episode(&self, rid: EpisodeRid) -> Result<Option<(Episode, Vec<EpisodeMessage>)>, StoreError> {
                Ok(self.st().episodes.get(&rid).cloned())
            }
            fn episode_by_id(&self, id: &agent_memory_core::ports::Uuid) -> Result<Option<EpisodeRid>, StoreError> {
                Ok(self.st().episode_ids.get(id).copied())
            }
            fn evidence_of(&self, memories: &[MemRid]) -> Result<Vec<Evidence>, StoreError> {
                let mut out: Vec<Evidence> = self
                    .st()
                    .evidence
                    .iter()
                    .filter(|e| memories.contains(&e.memory))
                    .copied()
                    .collect();
                out.sort();
                Ok(out)
            }
            fn linked_messages_of(&self, memories: &[MemRid]) -> Result<Vec<Evidence>, StoreError> {
                Ok(crate::forget::linked_messages_of(self.st(), memories))
            }
            fn memories_from_messages(&self, authors: &[NodeRid], message_rows: &[u64]) -> Result<Vec<MemRid>, StoreError> {
                Ok(crate::forget::memories_from_messages(self.st(), authors, message_rows))
            }
            fn memories_heard_with(&self, authors: &[NodeRid], message_rows: &[u64]) -> Result<Vec<MemRid>, StoreError> {
                Ok(crate::forget::memories_heard_with(self.st(), authors, message_rows))
            }
            fn message_rows(&self, episode: EpisodeRid) -> Result<Vec<(u32, u64)>, StoreError> {
                let messages = self.st().episodes.get(&episode).map_or(&[][..], |e| &e.1);
                Ok(messages
                    .iter()
                    .map(|m| (m.seq, crate::forget::msg_rid(episode, m.seq)))
                    .collect())
            }
            fn message_authors(&self, episode: EpisodeRid) -> Result<Vec<(u32, NodeRid)>, StoreError> {
                Ok(crate::episode_search::message_authors(self.st(), episode))
            }
            fn episodes_by_ref(&self, r: &str) -> Result<Vec<EpisodeRid>, StoreError> {
                Ok(crate::threads::episodes_by_ref(self.st(), r))
            }
            fn session_episodes(&self, session: &str, limit: u32) -> Result<Vec<EpisodeRid>, StoreError> {
                let mut eps: Vec<(i64, EpisodeRid)> = self
                    .st()
                    .episodes
                    .values()
                    .filter(|(ep, _)| ep.session.as_deref() == Some(session))
                    .map(|(ep, _)| (ep.occurred_at, ep.rid))
                    .collect();
                eps.sort_by(|a, b| b.cmp(a));
                Ok(eps.into_iter().take(limit as usize).map(|(_, rid)| rid).collect())
            }
            fn session_infos(&self, ids: &[String]) -> Result<Vec<agent_memory_core::model::thread::SessionInfo>, StoreError> {
                Ok(crate::threads::session_infos(self.st(), ids))
            }
            fn seen_messages(&self, sessions: &[SessionRid], hashes: &[i64]) -> Result<Vec<i64>, StoreError> {
                Ok(crate::threads::seen_messages(self.st(), sessions, hashes))
            }
            fn evidence_in(&self, episode: EpisodeRid) -> Result<Vec<Evidence>, StoreError> {
                let mut out: Vec<Evidence> = self.st().evidence.iter().filter(|e| e.episode == episode).copied().collect();
                out.sort();
                Ok(out)
            }
            // P1a-A11: export (storage §14)
            fn export_rids(&self, table: ExportTable, after: u64, limit: u32) -> Result<Vec<u64>, StoreError> {
                Ok(crate::export::export_rids(self.st(), table, after, limit))
            }
            fn session_rows(&self, rids: &[SessionRid]) -> Result<Vec<(SessionRid, SessionRec)>, StoreError> {
                Ok(crate::export::session_rows(self.st(), rids))
            }
            fn node_by_id(&self, id: &agent_memory_core::ports::Uuid) -> Result<Option<NodeRid>, StoreError> {
                Ok(crate::export::node_by_id(self.st(), id))
            }
            fn signals_in(&self, memories: &[MemRid]) -> Result<Vec<SignalWrite>, StoreError> {
                Ok(crate::export::signals_in(self.st(), memories))
            }
            fn spans_in(&self, target: SpanTarget, rids: &[u64]) -> Result<Vec<MentionSpan>, StoreError> {
                Ok(crate::export::spans_in(self.st(), target, rids))
            }
            fn vector_rows(&self, space: SpaceId, after: VecRid, limit: u32) -> Result<Vec<VectorRow>, StoreError> {
                Ok(crate::export::vector_rows(self.st(), space, after, limit))
            }
            fn tombstones(&self, offset: u64, limit: u32) -> Result<Vec<TombstoneRec>, StoreError> {
                Ok(crate::export::tombstones(self.st(), offset, limit))
            }
            fn tombstone(&self, id: &str) -> Result<Option<TombstoneRec>, StoreError> {
                Ok(crate::export::tombstone(self.st(), id))
            }
            fn export(&self, opts: &ExportOpts, sink: &mut dyn RecordSink) -> Result<ExportStats, StoreError> {
                agent_memory_core::write::export::export_page(self, opts, sink)
            }
            // P1a-A11 end
            // P1b-B6: identity
            fn core_memories(&self, statuses: &[CoreStatus]) -> Result<Vec<CoreMemory>, StoreError> {
                Ok(crate::identity::core_memories(self.st(), statuses))
            }
            fn cores(&self, rids: &[CoreRid]) -> Result<Vec<CoreMemory>, StoreError> {
                Ok(crate::identity::cores_by_rid(self.st(), rids))
            }
            fn core_by_ref(&self, short: &ShortRef) -> Result<Vec<CoreMemory>, StoreError> {
                Ok(crate::identity::core_by_ref(self.st(), short))
            }
            fn relationship(&self, counterpart: NodeRid) -> Result<Option<CoreMemory>, StoreError> {
                Ok(crate::identity::relationship(self.st(), counterpart))
            }
            fn identity_log(&self, q: &IdentityQuery) -> Result<Vec<IdentityLogRow>, StoreError> {
                Ok(crate::identity::identity_log(self.st(), q))
            }
            fn identity_change(&self, seq: u64) -> Result<Option<IdentityLogRow>, StoreError> {
                Ok(crate::identity::identity_change(self.st(), seq))
            }
            fn identity_lineage(&self, change: u64) -> Result<Vec<LineageRow>, StoreError> {
                Ok(crate::identity::identity_lineage(self.st(), change))
            }
            fn entity_stats(&self, node: NodeRid) -> Result<Option<EntityStats>, StoreError> {
                Ok(crate::identity::entity_stats(self.st(), node))
            }
            // P1b-B6 end
            // P1b-B7: forgetting a person
            fn texts_containing(&self, forms: &[String], kind: TextKind, after: u64, limit: u32) -> Result<Vec<TextRow>, StoreError> {
                Ok(crate::forget::texts_containing(self.st(), forms, kind, after, limit))
            }
            fn forget_log(&self, seq: u64) -> Result<Option<ForgetLogEntry>, StoreError> {
                Ok(self.st().forget_log.get((seq as usize).wrapping_sub(1)).cloned())
            }
            fn forget_logs(&self) -> Result<Vec<ForgetLogEntry>, StoreError> {
                Ok(self.st().forget_log.clone())
            }
            // P1b-B7 end
            // P1b-B2
            fn self_report_stats(&self, model: &str, dimension: &str) -> Result<Option<SelfReportStat>, StoreError> {
                Ok(crate::appraisal::self_report_stats(self.st(), model, dimension))
            }
            fn trajectory_window(&self, trajectory: &str, from: Millis, to: Millis, limit: u32) -> Result<Vec<MemRid>, StoreError> {
                Ok(crate::appraisal::trajectory_window(self.st(), trajectory, from, to, limit))
            }
            fn meta_value(&self, key: &str) -> Result<Option<String>, StoreError> {
                Ok(self.st().kv.get(&format!("meta:{key}")).cloned())
            }
            // P1b-B2 end
            // P1b-B3
            fn activations(&self, rids: &[MemRid]) -> Result<Vec<(MemRid, agent_memory_core::model::activation::Activation)>, StoreError> {
                Ok(crate::activation::activations(self.st(), rids))
            }
            fn tier_due(&self, now: Millis, limit: u32) -> Result<Vec<MemRid>, StoreError> {
                Ok(crate::activation::tier_due(self.st(), now, limit))
            }
            fn pinned(&self, rids: &[MemRid], now: Millis) -> Result<Vec<MemRid>, StoreError> {
                Ok(crate::activation::pinned(self.st(), rids, now))
            }
            fn exposures_of(&self, rids: &[MemRid]) -> Result<Vec<Exposure>, StoreError> {
                Ok(crate::activation::exposures_of(self.st(), rids))
            }
            fn archive_due(&self, now: Millis, limit: u32) -> Result<Vec<MemRid>, StoreError> {
                Ok(crate::activation::archive_due(self.st(), now, limit))
            }
            fn detail_archived(&self, rids: &[MemRid]) -> Result<Vec<(MemRid, bool)>, StoreError> {
                Ok(crate::activation::detail_archived(self.st(), rids))
            }
            // P1b-B3 end
            // P1b-B11
            fn lexical_episodes(&self, q: &LexQuery, authors: &[NodeRid], limit: u32) -> Result<Vec<EpisodeHit>, StoreError> {
                Ok(crate::episode_search::lexical_episodes(self.st(), q, authors, limit, None))
            }
            fn lexical_episode_evidence(
                &self,
                q: &LexQuery,
                authors: &[NodeRid],
                limit: u32,
                scope: EpisodeEvidenceScope,
            ) -> Result<(Vec<EpisodeHit>, bool), StoreError> {
                Ok((
                    crate::episode_search::lexical_episodes(self.st(), q, authors, limit, Some(scope)),
                    false,
                ))
            }
            // P1b-B11 end
            // P1b-gaps
            fn support_counts(&self, rids: &[MemRid]) -> Result<Vec<(MemRid, u32)>, StoreError> {
                Ok(crate::activation::support_counts(self.st(), rids))
            }
            // P1b-gaps end
            fn feedback_marks(&self, rids: &[MemRid]) -> Result<Vec<FeedbackMark>, StoreError> {
                Ok(crate::feedback::feedback_marks(self.st(), rids))
            }
            fn utilities(&self, rids: &[MemRid]) -> Result<Vec<(MemRid, Utility)>, StoreError> {
                Ok(crate::feedback::utilities(self.st(), rids))
            }
            fn source_by_uri(&self, uri: &str) -> Result<Option<Source>, StoreError> {
                Ok(crate::sources::by_uri(self.st(), uri))
            }
            fn sources(&self, rids: &[SourceRid]) -> Result<Vec<Source>, StoreError> {
                Ok(crate::sources::by_rids(self.st(), rids))
            }
            fn source_by_ref(&self, short: &str) -> Result<Vec<Source>, StoreError> {
                Ok(crate::sources::by_ref(self.st(), short))
            }
            fn sources_of_node(&self, node: NodeRid) -> Result<Vec<Source>, StoreError> {
                Ok(crate::sources::by_node(self.st(), node))
            }
            fn source_chunks(&self, source: SourceRid) -> Result<Vec<SourceChunk>, StoreError> {
                Ok(crate::sources::chunks(self.st(), source))
            }
            fn staged(&self, trajectory: Option<&str>, limit: u32) -> Result<Vec<MemRid>, StoreError> {
                Ok(crate::appraisal::staged(self.st(), trajectory, limit))
            }
        }
    };
}

pub(crate) use read_impl;

pub fn by_id(st: &State, id: &Uuid) -> Option<MemRid> {
    st.ids.get(id).copied()
}

pub fn by_text_hash(st: &State, hash: u64) -> Vec<MemRid> {
    st.memories
        .values()
        .filter(|m| m.text_hash == hash && matches!(m.status, Status::Staged | Status::Active | Status::Probation | Status::Suspect))
        .map(|m| m.rid)
        .collect()
}

pub fn rules(st: &State, scope: Option<RuleScope>) -> Vec<Memory> {
    st.memories
        .values()
        .filter(|m| m.authority == Authority::Rule && scope.is_none_or(|s| m.rule_scope == Some(s)))
        .cloned()
        .collect()
}

pub fn rule_by_key(st: &State, key: &str) -> Option<Memory> {
    st.memories
        .values()
        .find(|m| m.rule_key.as_deref() == Some(key) && matches!(m.status, Status::Proposed | Status::Active) && m.valid_to.is_none())
        .cloned()
}

/// Claim edges in the partial index's status set (2, 3, 4) that pass the filter.
pub fn edges(st: &State, f: &MemoryFilter, nodes: &[NodeRid], preds: Option<&[String]>, dir: Direction, limit: Option<u32>) -> Vec<Edge> {
    let mut out = Vec::new();
    for (out_dir, wanted) in [(true, dir != Direction::In), (false, dir != Direction::Out)] {
        if !wanted {
            continue;
        }
        for node in nodes {
            // C6b: the node and the nodes merged into it; both ends name survivors.
            let group = st.group(*node);
            let mut v: Vec<Edge> = st
                .memories
                .values()
                .filter(|m| matches!(m.status, Status::Active | Status::Probation | Status::Suspect) && f.admits(m))
                .filter_map(|m| {
                    let (s, o, t) = (m.subject_rid?, m.object_rid?, m.triple.as_ref()?);
                    let end = if out_dir { s } else { o };
                    (group.contains(&end) && preds.is_none_or(|p| p.contains(&t.predicate))).then(|| Edge {
                        memory: m.rid,
                        subject: st.canon(s),
                        predicate: t.predicate.clone(),
                        object: st.canon(o),
                        valid_from: m.valid_from,
                        valid_to: m.valid_to,
                        recorded_at: m.recorded_at,
                        trust: m.trust,
                        status: m.status,
                    })
                })
                .collect();
            v.sort_by(|a, b| {
                a.predicate
                    .cmp(&b.predicate)
                    .then(b.valid_from.cmp(&a.valid_from))
                    .then(b.memory.cmp(&a.memory))
            });
            if let Some(l) = limit {
                v.truncate(l as usize);
            }
            out.extend(v);
        }
    }
    out
}

pub fn links(st: &State, memories: &[MemRid], dir: Direction, types: Option<&[LinkType]>, limit: u32) -> Vec<Link> {
    let mut out = Vec::new();
    for m in memories {
        let mut v: Vec<Link> = st
            .links
            .values()
            .filter(|l| {
                ((dir != Direction::In && l.from == *m) || (dir != Direction::Out && l.to == *m))
                    && types.is_none_or(|t| t.contains(&l.kind))
            })
            .cloned()
            .collect();
        v.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(a.kind.cmp(&b.kind)));
        v.truncate(limit as usize);
        out.extend(v);
    }
    out
}

pub fn spans_of(st: &State, node: NodeRid) -> Vec<MentionSpan> {
    // C6b: with the nodes merged into it.
    let group = st.group(node);
    let mut out: Vec<MentionSpan> = st
        .spans
        .iter()
        .flat_map(|((target, rid), v)| {
            v.iter().filter(|s| group.contains(&s.0)).map(move |s| MentionSpan {
                node: s.0,
                target: *target,
                target_rid: *rid,
                start: s.1,
                len: s.2,
            })
        })
        .collect();
    out.sort();
    out
}

fn flags_of(st: &State, memory: MemRid) -> u8 {
    st.memories
        .get(&memory)
        .map(|m| code_flags(m.tier, m.status, m.valid_to.is_some()))
        .unwrap_or(0)
}

/// Code rows, flags mirrored from the memory rows at read time.
pub fn codes(st: &State, space: SpaceId, only: Option<&[MemRid]>) -> Vec<CodeRow> {
    st.vectors
        .iter()
        .filter(|(_, v)| v.space == space && only.is_none_or(|o| o.contains(&v.memory)))
        .map(|(rid, v)| CodeRow {
            rid: *rid,
            code: v.code.clone(),
            flags: flags_of(st, v.memory),
        })
        .collect()
}

pub fn codes_of(st: &State, space: SpaceId, memories: &[MemRid]) -> Vec<(MemRid, CodeRow)> {
    memories
        .iter()
        .filter_map(|m| {
            let rid = st.vector_of.get(&(space, *m))?;
            let v = st.vectors.get(rid)?;
            Some((
                *m,
                CodeRow {
                    rid: *rid,
                    code: v.code.clone(),
                    flags: flags_of(st, *m),
                },
            ))
        })
        .collect()
}

pub fn vectors(st: &State, space: SpaceId, rids: &[VecRid]) -> Vec<VectorRow> {
    rids.iter()
        .filter_map(|r| {
            let v = st.vectors.get(r).filter(|v| v.space == space)?;
            Some(VectorRow {
                rid: *r,
                memory: v.memory,
                vec: v.vec.clone(),
            })
        })
        .collect()
}

pub fn pipeline_depth(st: &State) -> PipelineDepth {
    let mut d = PipelineDepth {
        pending_memories: st.memories.values().filter(|m| m.stage < Stage::Consolidated).count() as u64,
        ..Default::default()
    };
    for j in st.jobs.values() {
        match j.state {
            JobState::Ready => d.ready_jobs += 1,
            JobState::Leased => d.leased_jobs += 1,
            JobState::Dead => d.dead_jobs += 1,
        }
    }
    d
}
