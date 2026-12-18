//! `agent export` (P1a A11, storage §14): one page of the stream, written from the storage port's
//! enumerations, so both backends produce the same records in the same order (by row id, which a
//! round trip preserves). A page keeps its read snapshot only for itself: the caller opens a new
//! one for the next page, so a large store never holds one long read transaction.

use std::collections::HashMap;

use crate::model::export::*;
use crate::ports::Uuid;
use crate::storage::*;

use super::export_p1b as p1b;

/// Rows read per step (a page may exceed `max_records` by one step).
pub(super) const ROWS: u32 = 200;

pub(super) type R<T> = Result<T, StoreError>;

/// The section after `s` that this export writes.
fn next_section(s: ExportSection, opts: &ExportOpts) -> ExportSection {
    use ExportSection::*;
    let mut n = match s {
        Sessions => Nodes,
        Nodes => Sources,
        Sources => Memories,
        Memories => Links,
        Links => Signals,
        Signals => Activations,
        Activations => Episodes,
        Episodes => Notes,
        Notes => NoteDeltas,
        NoteDeltas => Watchpoints,
        Watchpoints => Cores,
        Cores => IdentityLog,
        IdentityLog => EntityStats,
        EntityStats => ForgetLog,
        ForgetLog => Meta,
        Meta => Spaces,
        Spaces => Vectors,
        Vectors => Events,
        Events => Tombstones,
        Tombstones | Done => Done,
    };
    loop {
        match n {
            Episodes if !opts.episodes => n = Notes,
            Spaces | Vectors if !opts.vectors => n = Events,
            Events if !opts.events => n = Tombstones,
            _ => return n,
        }
    }
}

pub(super) struct Out<'a> {
    sink: &'a mut dyn RecordSink,
    n: u64,
}

impl Out<'_> {
    pub(super) fn put(&mut self, r: ExportRecord) -> R<()> {
        self.n += 1;
        self.sink.record(r)
    }
}

/// Writes the records of one page, from `opts.cursor` until `opts.max_records` are written or the
/// stream ends.
pub fn export_page(txn: &dyn ReadTxn, opts: &ExportOpts, sink: &mut dyn RecordSink) -> R<ExportStats> {
    let mut out = Out { sink, n: 0 };
    let mut cur = opts.cursor;
    let budget = u64::from(opts.max_records.max(1));
    loop {
        if cur.section == ExportSection::Done {
            return Ok(ExportStats {
                records: out.n,
                next: None,
            });
        }
        step(txn, opts, &mut cur, &mut out)?;
        if out.n >= budget {
            return Ok(ExportStats {
                records: out.n,
                next: (cur.section != ExportSection::Done).then_some(cur),
            });
        }
    }
}

fn advance(cur: &mut ExportCursor, opts: &ExportOpts) -> R<()> {
    *cur = ExportCursor {
        section: next_section(cur.section, opts),
        after: 0,
        space: 0,
    };
    Ok(())
}

fn step(txn: &dyn ReadTxn, opts: &ExportOpts, cur: &mut ExportCursor, out: &mut Out) -> R<()> {
    use ExportSection::*;
    match cur.section {
        Sessions => {
            let rids = txn.export_rids(ExportTable::Session, cur.after, ROWS)?;
            let Some(&last) = rids.last() else { return advance(cur, opts) };
            let ids: Vec<SessionRid> = rids.iter().map(|r| SessionRid(*r)).collect();
            for (_, rec) in txn.session_rows(&ids)? {
                out.put(ExportRecord::Session(rec))?;
            }
            cur.after = last;
        }
        Nodes => {
            let rids = txn.export_rids(ExportTable::Node, cur.after, ROWS)?;
            let Some(&last) = rids.last() else { return advance(cur, opts) };
            let ids: Vec<NodeRid> = rids.iter().map(|r| NodeRid(*r)).collect();
            for n in txn.nodes(&ids)? {
                out.put(ExportRecord::Node(NodeRec {
                    id: n.id,
                    name: n.name,
                    kind: n.kind,
                    is_self: n.is_self,
                    disambig: n.disambig,
                    aliases: n.aliases,
                    identities: n.identities,
                    summary: n.summary,
                    trust: n.trust,
                    created_at: n.created_at,
                    updated_at: n.updated_at,
                }))?;
            }
            cur.after = last;
        }
        Sources => {
            let rids = txn.export_rids(ExportTable::Source, cur.after, ROWS)?;
            let Some(&last) = rids.last() else { return advance(cur, opts) };
            let ids: Vec<SourceRid> = rids.iter().map(|r| SourceRid(*r)).collect();
            let sources = txn.sources(&ids)?;
            let nodes = node_ids(txn, sources.iter().map(|s| s.node).collect::<Vec<_>>())?;
            for s in sources {
                let node = *nodes.get(&s.node).ok_or_else(|| missing("node"))?;
                let chunks = txn.source_chunks(s.rid)?;
                out.put(ExportRecord::Source(Box::new(SourceRec {
                    id: s.id,
                    node,
                    uri: s.uri,
                    kind: s.kind,
                    version: s.version,
                    content_hash: s.content_hash,
                    authority: s.authority,
                    rule_policy: s.rule_policy,
                    asserted_by: s.asserted_by,
                    state: s.state,
                    reads: s.reads,
                    first_read_at: s.first_read_at,
                    last_read_at: s.last_read_at,
                    chunks,
                })))?;
            }
            cur.after = last;
        }
        Memories => {
            let rids = memory_page(txn, cur.after)?;
            let Some(&last) = rids.last() else { return advance(cur, opts) };
            memories(txn, &rids, out)?;
            cur.after = last.0;
        }
        Links => {
            let rids = memory_page(txn, cur.after)?;
            let Some(&last) = rids.last() else { return advance(cur, opts) };
            links(txn, &rids, out)?;
            cur.after = last.0;
        }
        Signals => {
            let rids = memory_page(txn, cur.after)?;
            let Some(&last) = rids.last() else { return advance(cur, opts) };
            signals(txn, &rids, out)?;
            cur.after = last.0;
        }
        Activations => {
            let rids = memory_page(txn, cur.after)?;
            let Some(&last) = rids.last() else { return advance(cur, opts) };
            p1b::activations(txn, &rids, out)?;
            cur.after = last.0;
        }
        NoteDeltas => {
            p1b::note_deltas(txn, out)?;
            advance(cur, opts)?;
        }
        Cores => {
            p1b::cores(txn, out)?;
            advance(cur, opts)?;
        }
        IdentityLog => {
            p1b::identity_log(txn, out)?;
            advance(cur, opts)?;
        }
        EntityStats => match p1b::entity_stats(txn, cur.after, out)? {
            Some(last) => cur.after = last,
            None => advance(cur, opts)?,
        },
        ForgetLog => {
            p1b::forget_log(txn, out)?;
            advance(cur, opts)?;
        }
        Meta => {
            p1b::meta(txn, out)?;
            advance(cur, opts)?;
        }
        Events => match p1b::events(txn, cur.after, out)? {
            Some(last) => cur.after = last,
            None => advance(cur, opts)?,
        },
        Episodes => {
            let rids = txn.export_rids(ExportTable::Episode, cur.after, ROWS / 4)?;
            let Some(&last) = rids.last() else { return advance(cur, opts) };
            episodes(txn, &rids, out)?;
            cur.after = last;
        }
        Notes => {
            notes(txn, out)?;
            advance(cur, opts)?;
        }
        Watchpoints => {
            watchpoints(txn, out)?;
            advance(cur, opts)?;
        }
        Spaces => {
            for s in txn.spaces()? {
                out.put(ExportRecord::Space(SpaceRec {
                    name: s.name,
                    model: s.model,
                    weights_hash: s.weights_hash,
                    dims: s.dims,
                    pooling: s.pooling,
                    query_prefix: s.query_prefix,
                    doc_prefix: s.doc_prefix,
                    max_tokens: s.max_tokens,
                    code_center: s.code_center,
                    center_hash: s.center_hash,
                    state: s.state,
                    created_at: s.created_at,
                }))?;
            }
            advance(cur, opts)?;
        }
        Vectors => vectors(txn, opts, cur, out)?,
        Tombstones => {
            let rows = txn.tombstones(cur.after, ROWS)?;
            if rows.is_empty() {
                return advance(cur, opts);
            }
            cur.after += rows.len() as u64;
            for t in rows {
                out.put(ExportRecord::Tombstone(t))?;
            }
        }
        Done => {}
    }
    Ok(())
}

fn memory_page(txn: &dyn ReadTxn, after: u64) -> R<Vec<MemRid>> {
    Ok(txn.export_rids(ExportTable::Memory, after, ROWS)?.into_iter().map(MemRid).collect())
}

pub(super) fn memory_ids(txn: &dyn ReadTxn, rids: &[MemRid]) -> R<HashMap<MemRid, Uuid>> {
    let mut uniq: Vec<MemRid> = rids.to_vec();
    uniq.sort();
    uniq.dedup();
    Ok(txn.memories(&uniq)?.into_iter().map(|m| (m.rid, m.id)).collect())
}

pub(super) fn node_ids(txn: &dyn ReadTxn, rids: impl IntoIterator<Item = NodeRid>) -> R<HashMap<NodeRid, Uuid>> {
    let mut uniq: Vec<NodeRid> = rids.into_iter().collect();
    uniq.sort();
    uniq.dedup();
    Ok(txn.nodes(&uniq)?.into_iter().map(|n| (n.rid, n.id)).collect())
}

pub(super) fn missing(what: &str) -> StoreError {
    StoreError::new(
        StoreErrorKind::Integrity,
        format!("export: a {what} the stream names is not in the store"),
    )
}

fn memories(txn: &dyn ReadTxn, rids: &[MemRid], out: &mut Out) -> R<()> {
    let mems = txn.memories(rids)?;
    let details: HashMap<MemRid, String> = txn.details(rids)?.into_iter().collect();
    let hints: HashMap<MemRid, LinkHints> = txn.link_hints(rids)?.into_iter().collect();
    let mut mentions: HashMap<MemRid, Vec<Mention>> = HashMap::new();
    for m in txn.mentions_in(rids)? {
        mentions.entry(m.memory).or_default().push(m);
    }
    let raw: Vec<u64> = rids.iter().map(|r| r.0).collect();
    let mut spans: HashMap<u64, Vec<MentionSpan>> = HashMap::new();
    for target in [SpanTarget::Gist, SpanTarget::Detail] {
        for s in txn.spans_in(target, &raw)? {
            spans.entry(s.target_rid).or_default().push(s);
        }
    }
    let mut wanted: Vec<NodeRid> = Vec::new();
    for m in &mems {
        wanted.extend(m.subject_rid);
        wanted.extend(m.object_rid);
    }
    wanted.extend(mentions.values().flatten().map(|m| m.node));
    wanted.extend(spans.values().flatten().map(|s| s.node));
    // C4a: the sources the memories are anchored to, with their nodes.
    let mut src_rids: Vec<SourceRid> = mems.iter().filter_map(|m| m.source.as_ref().map(|s| s.source)).collect();
    src_rids.sort();
    src_rids.dedup();
    let sources: HashMap<SourceRid, Source> = txn.sources(&src_rids)?.into_iter().map(|s| (s.rid, s)).collect();
    wanted.extend(sources.values().map(|s| s.node));
    let nodes = node_ids(txn, wanted)?;
    let node = |r: NodeRid| nodes.get(&r).copied().ok_or_else(|| missing("node"));
    for m in mems {
        let mut ments: Vec<MentionRec> = Vec::new();
        for x in mentions.remove(&m.rid).unwrap_or_default() {
            ments.push(MentionRec {
                node: node(x.node)?,
                role: x.role,
                at: x.at,
            });
        }
        ments.sort_by_key(|a| (a.node, a.role));
        let mut sp: Vec<SpanRec> = Vec::new();
        for s in spans.remove(&m.rid.0).unwrap_or_default() {
            sp.push(SpanRec {
                target: s.target,
                node: node(s.node)?,
                start: s.start,
                len: s.len,
            });
        }
        sp.sort_by_key(|a| (a.target, a.node, a.start));
        let claim = match (m.subject_rid, m.object_rid) {
            (Some(s), Some(o)) => Some((node(s)?, node(o)?)),
            _ => None,
        };
        let source = match &m.source {
            Some(a) => {
                let s = sources.get(&a.source).ok_or_else(|| missing("source"))?;
                Some(AnchorRec {
                    id: s.id,
                    node: node(s.node)?,
                    uri: s.uri.clone(),
                    kind: s.kind,
                    version: s.version.clone(),
                    anchor: a.anchor.clone(),
                    hash: a.hash.clone(),
                })
            }
            None => None,
        };
        out.put(ExportRecord::Memory(Box::new(MemoryRec {
            id: m.id,
            authority: m.authority,
            stored_kind: m.stored_kind,
            origin: m.origin,
            trust: m.trust,
            status: m.status,
            retired_reason: m.retired_reason,
            stage: m.stage,
            tier: m.tier,
            sensitivity: m.sensitivity,
            polarity: m.polarity,
            rule_scope: m.rule_scope,
            rule_key: m.rule_key,
            text: m.text,
            search_extra: m.search_extra,
            triple: m.triple,
            claim,
            confidence: m.confidence,
            stack: m.stack,
            epoch: m.epoch,
            session: m.session,
            trajectory: m.trajectory,
            valid_from: m.valid_from,
            valid_to: m.valid_to,
            recorded_at: m.recorded_at,
            retired_at: m.retired_at,
            appraisal: m.appraisal,
            tags: m.tags,
            created_by: m.created_by,
            stale: m.stale,
            detail: details.get(&m.rid).cloned(),
            mentions: ments,
            spans: sp,
            link_hints: hints.get(&m.rid).cloned().unwrap_or_default(),
            source,
        })))?;
    }
    Ok(())
}

fn links(txn: &dyn ReadTxn, rids: &[MemRid], out: &mut Out) -> R<()> {
    let mems = txn.memories(rids)?;
    let mut wanted: Vec<MemRid> = rids.to_vec();
    wanted.extend(mems.iter().filter_map(|m| m.supersedes));
    let links = txn.links(rids, Direction::Out, None, u32::MAX)?;
    wanted.extend(links.iter().map(|l| l.to));
    let ids = memory_ids(txn, &wanted)?;
    let id = |r: MemRid| ids.get(&r).copied().ok_or_else(|| missing("memory"));
    for m in &mems {
        if let Some(s) = m.supersedes {
            out.put(ExportRecord::Supersede(SupersedeRec {
                memory: m.id,
                supersedes: id(s)?,
            }))?;
        }
        let mut mine: Vec<&Link> = links.iter().filter(|l| l.from == m.rid).collect();
        mine.sort_by_key(|l| (l.kind.as_int(), l.to));
        for l in mine {
            out.put(ExportRecord::Link(LinkRec {
                from: m.id,
                kind: l.kind,
                to: id(l.to)?,
                weight: l.weight,
                created_at: l.created_at,
            }))?;
        }
    }
    Ok(())
}

fn signals(txn: &dyn ReadTxn, rids: &[MemRid], out: &mut Out) -> R<()> {
    let all = txn.signals_in(rids)?;
    let ids = memory_ids(txn, rids)?;
    for rid in rids {
        for s in all.iter().filter(|s| s.memory == *rid) {
            out.put(ExportRecord::Signal(SignalRec {
                memory: *ids.get(rid).ok_or_else(|| missing("memory"))?,
                channel: s.channel.clone(),
                value: s.value,
                valence: s.valence,
                tags: s.tags.clone(),
                source_kind: s.source_kind.clone(),
                source_trust: s.source_trust,
                at: s.at,
            }))?;
        }
    }
    Ok(())
}

fn episodes(txn: &dyn ReadTxn, rids: &[u64], out: &mut Out) -> R<()> {
    for rid in rids {
        let rid = EpisodeRid(*rid);
        let Some((ep, msgs)) = txn.episode(rid)? else { continue };
        let mut evidence = txn.evidence_in(rid)?;
        evidence.sort();
        let mut wanted: Vec<MemRid> = msgs.iter().flat_map(|m| m.memories.clone()).collect();
        wanted.extend(evidence.iter().map(|e| e.memory));
        let ids = memory_ids(txn, &wanted)?;
        let id = |r: &MemRid| ids.get(r).copied().ok_or_else(|| missing("memory"));
        let authors: HashMap<u32, NodeRid> = txn.message_authors(rid)?.into_iter().collect();
        let author_ids = node_ids(txn, authors.values().copied())?;
        let mut messages = Vec::new();
        for mut m in msgs {
            m.memories.sort();
            messages.push(MessageRec {
                seq: m.seq,
                role: m.role,
                source: m.source,
                name: m.name,
                text: m.text,
                memories: m.memories.iter().map(id).collect::<R<Vec<_>>>()?,
                author: match authors.get(&m.seq) {
                    Some(n) => Some(*author_ids.get(n).ok_or_else(|| missing("node"))?),
                    None => None,
                },
                injected: m.injected,
            });
        }
        out.put(ExportRecord::Episode(Box::new(EpisodeRec {
            id: ep.id,
            session: ep.session,
            trajectory: ep.trajectory,
            created_by: ep.created_by,
            min_trust: ep.min_trust,
            bytes: ep.bytes,
            occurred_at: ep.occurred_at,
            recorded_at: ep.recorded_at,
            state: ep.state,
            extracted_at: ep.extracted_at,
            messages,
        })))?;
        let mut by_memory: Vec<(MemRid, Vec<u32>)> = Vec::new();
        for e in &evidence {
            match by_memory.last_mut() {
                Some((m, seqs)) if *m == e.memory => seqs.push(e.seq),
                _ => by_memory.push((e.memory, vec![e.seq])),
            }
        }
        for (m, seqs) in by_memory {
            out.put(ExportRecord::Evidence(EvidenceRec {
                memory: id(&m)?,
                episode: ep.id,
                seqs,
            }))?;
        }
    }
    Ok(())
}

fn notes(txn: &dyn ReadTxn, out: &mut Out) -> R<()> {
    let mut put = |session: Option<&str>, rows: Vec<Note>| -> R<()> {
        for n in rows {
            // A section that only has staged deltas has no committed row: nothing to carry.
            if n.committed.is_empty() && n.updated_by.is_empty() {
                continue;
            }
            out.put(ExportRecord::Note(NoteRec {
                session: session.map(str::to_string),
                section: n.section,
                committed: n.committed,
                updated_at: n.updated_at,
                updated_by: n.updated_by,
            }))?;
        }
        Ok(())
    };
    put(None, txn.notes(NoteScope::Agent, SessionRid(0))?)?;
    let mut after = 0;
    loop {
        let rids = txn.export_rids(ExportTable::Session, after, ROWS)?;
        let Some(&last) = rids.last() else { break };
        let ids: Vec<SessionRid> = rids.iter().map(|r| SessionRid(*r)).collect();
        for (rid, rec) in txn.session_rows(&ids)? {
            put(Some(&rec.id), txn.notes(NoteScope::Session, rid)?)?;
        }
        after = last;
    }
    Ok(())
}

fn watchpoints(txn: &dyn ReadTxn, out: &mut Out) -> R<()> {
    let all = txn.watchpoints(false)?;
    let nodes = node_ids(txn, all.iter().filter_map(|w| w.on_entity))?;
    for w in all {
        out.put(ExportRecord::Watchpoint(WatchRec {
            id: w.id,
            on_entity: match w.on_entity {
                Some(n) => Some(nodes.get(&n).copied().ok_or_else(|| missing("node"))?),
                None => None,
            },
            on_file_glob: w.on_file_glob,
            on_tool: w.on_tool,
            text: w.text,
            one_shot: w.one_shot,
            trust: w.trust,
            created_at: w.created_at,
            created_by: w.created_by,
            done_at: w.done_at,
            schedule: w.schedule,
        }))?;
    }
    Ok(())
}

fn vectors(txn: &dyn ReadTxn, opts: &ExportOpts, cur: &mut ExportCursor, out: &mut Out) -> R<()> {
    let mut spaces = txn.spaces()?;
    spaces.sort_by_key(|s| s.id);
    let Some(space) = spaces.into_iter().find(|s| s.id >= cur.space) else {
        return advance(cur, opts);
    };
    let rows = txn.vector_rows(space.id, VecRid(cur.after), ROWS)?;
    let Some(last) = rows.last().map(|r| r.rid.0) else {
        cur.space = space.id + 1;
        cur.after = 0;
        return Ok(());
    };
    cur.space = space.id;
    cur.after = last;
    let ids = memory_ids(txn, &rows.iter().map(|r| r.memory).collect::<Vec<_>>())?;
    for r in rows {
        out.put(ExportRecord::Vector(VectorRec {
            memory: *ids.get(&r.memory).ok_or_else(|| missing("memory"))?,
            space: space.name.clone(),
            vec: r.vec,
        }))?;
    }
    Ok(())
}
