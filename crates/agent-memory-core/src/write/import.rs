//! `agent import` (P1a A11, storage §14): one record of a stream applied to a store, built on the
//! storage port's write methods, so both backends import identically. Every `put_*` is idempotent
//! or checks for the record first, so a batch replayed after a crash changes nothing; tombstones
//! win; redaction re-runs on every free text; a memory keeps the stage, status, appraisal,
//! mentions and spans it was exported with and gets only the stage jobs it still needs.

use crate::model::enums::Stage;
use crate::model::export::*;
use crate::model::notes::{NoteDelta, NoteOp};
use crate::model::{short_ref, RefKind};
use crate::pipeline::jobs;
use crate::ports::Uuid;
use crate::redact::redact;
use crate::storage::*;
use crate::text::{name_key, text_hash};

pub(super) type R<T> = Result<T, StoreError>;

fn err(kind: StoreErrorKind, msg: impl Into<String>) -> StoreError {
    StoreError::new(kind, msg)
}

fn rd(s: &str) -> String {
    redact(s).text
}

fn rd_opt(s: &Option<String>) -> Option<String> {
    s.as_deref().map(rd)
}

/// The policy's answer for a record the store already holds.
pub(crate) fn existing(policy: ConflictPolicy, what: &str, id: &str) -> R<ImportEffect> {
    match policy {
        ConflictPolicy::Fail => Err(err(StoreErrorKind::Conflict, format!("the store already holds {what} {id}"))),
        ConflictPolicy::Skip => Ok(ImportEffect::Skipped),
        ConflictPolicy::Overwrite => Ok(ImportEffect::Overwritten),
    }
}

/// Applies one record. `Header` and `Footer` are the caller's: they change nothing here.
pub fn apply(txn: &mut dyn WriteTxn, r: &ExportRecord, policy: ConflictPolicy) -> R<ImportEffect> {
    match r {
        ExportRecord::Header(_) | ExportRecord::Footer(_) => Ok(ImportEffect::Skipped),
        ExportRecord::Session(s) => {
            txn.put_session(&SessionWrite {
                id: s.id.clone(),
                parent: s.parent.clone(),
                label: s.label.clone(),
                model: s.model.clone(),
                thread: s.thread.clone(),
                now: s.started_at,
            })?;
            Ok(ImportEffect::Applied)
        }
        ExportRecord::Node(n) => node(txn, n, policy),
        ExportRecord::Memory(m) => memory(txn, m, policy),
        ExportRecord::Source(s) => crate::write::sources::import_source(txn, s, policy),
        ExportRecord::Supersede(s) => supersede(txn, s),
        ExportRecord::Signal(s) => signal(txn, s),
        ExportRecord::Link(l) => link(txn, l),
        ExportRecord::Episode(e) => episode(txn, e, policy),
        ExportRecord::Evidence(e) => evidence(txn, e),
        ExportRecord::Note(n) => note(txn, n, policy),
        ExportRecord::Watchpoint(w) => watchpoint(txn, w, policy),
        ExportRecord::Space(s) => {
            txn.put_space(&EmbeddingSpace {
                id: 0,
                name: s.name.clone(),
                model: s.model.clone(),
                weights_hash: s.weights_hash.clone(),
                dims: s.dims,
                pooling: s.pooling.clone(),
                query_prefix: s.query_prefix.clone(),
                doc_prefix: s.doc_prefix.clone(),
                max_tokens: s.max_tokens,
                code_center: s.code_center.clone(),
                center_hash: s.center_hash.clone(),
                state: s.state,
                created_at: s.created_at,
            })?;
            Ok(ImportEffect::Applied)
        }
        ExportRecord::Vector(v) => vector(txn, v),
        ExportRecord::Tombstone(t) => tombstone(txn, t),
        // The records P1b added (round 22).
        other => super::import_p1b::apply(txn, other, policy),
    }
}

pub(super) fn ensure_session(txn: &mut dyn WriteTxn, id: &str, at: Millis) -> R<SessionRid> {
    if let Some(r) = txn.session_rid(id)? {
        return Ok(r);
    }
    txn.put_session(&SessionWrite {
        id: id.to_string(),
        parent: None,
        label: None,
        model: None,
        thread: Default::default(),
        now: at,
    })
}

pub(crate) fn node_rid(txn: &dyn ReadTxn, id: &Uuid, what: &str) -> R<NodeRid> {
    txn.node_by_id(id)?.ok_or_else(|| {
        err(
            StoreErrorKind::Integrity,
            format!("{what} names a node the stream did not define: {}", id.hyphenated()),
        )
    })
}

fn mem_rid(txn: &dyn ReadTxn, id: &Uuid) -> R<Option<MemRid>> {
    txn.by_id(id)
}

fn node(txn: &mut dyn WriteTxn, n: &NodeRec, policy: ConflictPolicy) -> R<ImportEffect> {
    let id = n.id.hyphenated();
    if txn.tombstone(&id)?.is_some() {
        return Err(err(StoreErrorKind::Conflict, "a deleted node cannot be restored by import"));
    }
    if let Some(rid) = txn.node_by_id(&n.id)? {
        let e = existing(policy, "node", &id)?;
        if e == ImportEffect::Overwritten {
            let have = txn.nodes(&[rid])?.pop();
            if have.is_some_and(|h| h.kind != n.kind) {
                txn.set_node_kind(rid, &n.kind, n.updated_at)?;
            }
        }
        return Ok(e);
    }
    if n.is_self {
        if let Some(s) = txn.self_node()? {
            return Ok(ImportEffect::Remapped { from: n.id, to: s.id });
        }
    }
    let row = Node {
        rid: NodeRid(0),
        id: n.id,
        r#ref: short_ref(RefKind::Node, &n.id),
        name: n.name.clone(),
        name_key: name_key(&n.name),
        disambig: n.disambig.clone(),
        kind: n.kind.clone(),
        is_self: n.is_self,
        aliases: n.aliases.clone(),
        identities: n.identities.clone(),
        summary: rd_opt(&n.summary),
        trust: n.trust,
        created_at: n.created_at,
        updated_at: n.updated_at,
    };
    let rid = txn.put_nodes(&[row])?[0];
    match txn.nodes(&[rid])?.pop() {
        Some(got) if got.id == n.id => Ok(ImportEffect::Applied),
        // A node of the same name (or alias) was there: the stream's node means that one.
        Some(got) => Ok(ImportEffect::Remapped { from: n.id, to: got.id }),
        None => Err(err(StoreErrorKind::Integrity, "a node just written is missing")),
    }
}

fn memory(txn: &mut dyn WriteTxn, m: &MemoryRec, policy: ConflictPolicy) -> R<ImportEffect> {
    if txn.tombstone(&m.id.hyphenated())?.is_some() {
        return Ok(ImportEffect::Skipped);
    }
    if let Some(rid) = mem_rid(txn, &m.id)? {
        let e = existing(policy, "memory", &m.id.hyphenated())?;
        if e == ImportEffect::Overwritten {
            // A memory's text never changes in place (revise writes a new memory); what the
            // stream can overwrite is its state.
            txn.update_memories(&[MemoryChange {
                rid,
                stage: Some(m.stage),
                tier: Some(m.tier),
                status: Some((m.status, m.retired_reason, m.retired_at)),
                valid_to: Some(m.valid_to),
                appraisal: Some(m.appraisal),
                stale: Some(m.stale),
                ..Default::default()
            }])?;
        }
        return Ok(e);
    }
    let what = format!("memory {}", m.id.hyphenated());
    if let Some(s) = &m.session {
        ensure_session(txn, s, m.recorded_at)?;
    }
    let (subject_rid, object_rid) = match &m.claim {
        Some((s, o)) => (Some(node_rid(txn, s, &what)?), Some(node_rid(txn, o, &what)?)),
        None => (None, None),
    };
    let text = rd(&m.text);
    let detail = rd_opt(&m.detail);
    let mut hints = m.link_hints.clone();
    hints.about = hints.about.iter().map(|a| rd(a)).collect();
    let memory = Memory {
        rid: MemRid(0),
        id: m.id,
        r#ref: short_ref(RefKind::Memory, &m.id),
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
        rule_key: m.rule_key.clone(),
        text_hash: text_hash(&text),
        text: text.clone(),
        search_extra: rd(&m.search_extra),
        triple: m.triple.as_ref().map(|t| RawTriple {
            subject: rd(&t.subject),
            predicate: t.predicate.clone(),
            object: rd(&t.object),
        }),
        subject_rid,
        object_rid,
        confidence: m.confidence,
        stack: m.stack.clone(),
        epoch: m.epoch,
        session: m.session.clone(),
        trajectory: m.trajectory.clone(),
        supersedes: None,
        valid_from: m.valid_from,
        valid_to: m.valid_to,
        recorded_at: m.recorded_at,
        retired_at: m.retired_at,
        appraisal: m.appraisal,
        tags: m.tags.iter().map(|t| rd(t)).collect(),
        created_by: m.created_by.clone(),
        has_detail: false,
        source: match &m.source {
            Some(a) => Some(crate::write::sources::import_anchor(txn, a, m.recorded_at, &what)?),
            None => None,
        },
        stale: m.stale,
        row_version: 0,
    };
    let rid = txn.insert_memories(&[NewMemory { memory, link_hints: hints }])?[0];
    if let Some(d) = &detail {
        txn.put_details(&[DetailWrite {
            memory: rid,
            detail: d.clone(),
        }])?;
    }
    let mut mentions = Vec::new();
    for x in &m.mentions {
        mentions.push(MentionWrite {
            node: node_rid(txn, &x.node, &what)?,
            memory: rid,
            role: x.role,
            at: x.at,
        });
    }
    txn.put_mentions(&mentions)?;
    // Redaction can move offsets: the spans of a text it changed are dropped (the link stage's
    // derived rows), the others kept as exported.
    for (target, changed) in [(SpanTarget::Gist, text != m.text), (SpanTarget::Detail, detail != m.detail)] {
        let mut spans = Vec::new();
        for s in m.spans.iter().filter(|s| s.target == target) {
            spans.push((node_rid(txn, &s.node, &what)?, s.start, s.len));
        }
        if !spans.is_empty() && !changed {
            txn.put_spans(&[SpanWrite {
                target,
                target_rid: rid.0,
                spans,
            }])?;
        }
    }
    if let Some(kind) = jobs::job_for(m.stage) {
        txn.enqueue(&[NewJob {
            kind,
            target: jobs::target(rid),
            priority: jobs::priority(m.appraisal.salience, m.trust),
            next_attempt_at: 0,
        }])?;
    }
    Ok(ImportEffect::Applied)
}

fn supersede(txn: &mut dyn WriteTxn, s: &SupersedeRec) -> R<ImportEffect> {
    let (Some(from), Some(to)) = (mem_rid(txn, &s.memory)?, mem_rid(txn, &s.supersedes)?) else {
        return Ok(ImportEffect::Skipped);
    };
    let have = txn.memories(&[from])?.pop().and_then(|m| m.supersedes);
    if have == Some(to) {
        return Ok(ImportEffect::Skipped);
    }
    txn.update_memories(&[MemoryChange {
        rid: from,
        supersedes: Some(Some(to)),
        ..Default::default()
    }])?;
    Ok(ImportEffect::Applied)
}

fn signal(txn: &mut dyn WriteTxn, s: &SignalRec) -> R<ImportEffect> {
    let Some(memory) = mem_rid(txn, &s.memory)? else {
        return Ok(ImportEffect::Skipped);
    };
    let w = SignalWrite {
        memory,
        channel: s.channel.clone(),
        value: s.value,
        valence: s.valence,
        tags: s.tags.clone(),
        source_kind: s.source_kind.clone(),
        source_trust: s.source_trust,
        at: s.at,
    };
    if txn.signals_in(&[memory])?.contains(&w) {
        return Ok(ImportEffect::Skipped);
    }
    txn.put_signals(&[w])?;
    Ok(ImportEffect::Applied)
}

fn link(txn: &mut dyn WriteTxn, l: &LinkRec) -> R<ImportEffect> {
    let (Some(from), Some(to)) = (mem_rid(txn, &l.from)?, mem_rid(txn, &l.to)?) else {
        return Ok(ImportEffect::Skipped);
    };
    let have = txn.links(&[from], Direction::Out, Some(&[l.kind]), u32::MAX)?;
    if have.iter().any(|x| x.to == to) {
        return Ok(ImportEffect::Skipped);
    }
    txn.put_links(&[Link {
        from,
        kind: l.kind,
        to,
        weight: l.weight,
        created_at: l.created_at,
    }])?;
    Ok(ImportEffect::Applied)
}

fn episode(txn: &mut dyn WriteTxn, e: &EpisodeRec, policy: ConflictPolicy) -> R<ImportEffect> {
    if txn.tombstone(&e.id.hyphenated())?.is_some() {
        return Ok(ImportEffect::Skipped);
    }
    if let Some(rid) = txn.episode_by_id(&e.id)? {
        let eff = existing(policy, "episode", &e.id.hyphenated())?;
        if eff == ImportEffect::Overwritten {
            txn.set_episode_state(rid, e.state, e.extracted_at)?;
        }
        return Ok(eff);
    }
    if let Some(s) = &e.session {
        ensure_session(txn, s, e.recorded_at)?;
    }
    let mut messages = Vec::new();
    let mut authors: Vec<(u32, NodeRid)> = Vec::new();
    let mut bytes = e.bytes;
    let mut changed = false;
    for m in &e.messages {
        let text = rd(&m.text);
        changed |= text != m.text;
        let mut memories = Vec::new();
        for id in &m.memories {
            memories.extend(mem_rid(txn, id)?);
        }
        if let Some(a) = &m.author {
            authors.push((m.seq, node_rid(txn, a, "an episode message")?));
        }
        messages.push(EpisodeMessage {
            seq: m.seq,
            role: m.role.clone(),
            source: m.source,
            name: m.name.clone(),
            text,
            memories,
            injected: m.injected,
        });
    }
    if changed {
        bytes = messages.iter().map(|m| m.text.len() as u64).sum();
    }
    txn.put_episode(&NewEpisode {
        episode: Episode {
            rid: EpisodeRid(0),
            id: e.id,
            r#ref: short_ref(RefKind::Episode, &e.id),
            session: e.session.clone(),
            trajectory: e.trajectory.clone(),
            created_by: e.created_by.clone(),
            min_trust: e.min_trust,
            bytes,
            occurred_at: e.occurred_at,
            recorded_at: e.recorded_at,
            state: e.state,
            extracted_at: e.extracted_at,
        },
        messages,
    })?;
    if !authors.is_empty() {
        if let Some(rid) = txn.episode_by_id(&e.id)? {
            txn.set_message_authors(rid, &authors)?;
        }
    }
    Ok(ImportEffect::Applied)
}

fn evidence(txn: &mut dyn WriteTxn, e: &EvidenceRec) -> R<ImportEffect> {
    let (Some(memory), Some(ep)) = (mem_rid(txn, &e.memory)?, txn.episode_by_id(&e.episode)?) else {
        return Ok(ImportEffect::Skipped);
    };
    txn.put_evidence(memory, ep, &e.seqs)?;
    Ok(ImportEffect::Applied)
}

/// A session that stages an agent-wide note: the first one, or `import` when the store has none.
fn stager(txn: &mut dyn WriteTxn, at: Millis) -> R<SessionRid> {
    match txn.export_rids(ExportTable::Session, 0, 1)?.first() {
        Some(r) => Ok(SessionRid(*r)),
        None => ensure_session(txn, "import", at),
    }
}

fn note(txn: &mut dyn WriteTxn, n: &NoteRec, policy: ConflictPolicy) -> R<ImportEffect> {
    let (scope, owner) = match &n.session {
        Some(s) => (NoteScope::Session, ensure_session(txn, s, n.updated_at)?),
        None => (NoteScope::Agent, stager(txn, n.updated_at)?),
    };
    let committed = rd(&n.committed);
    let have = txn
        .notes(scope, if scope == NoteScope::Agent { SessionRid(0) } else { owner })?
        .into_iter()
        .find(|x| x.section == n.section && !x.updated_by.is_empty());
    if let Some(h) = &have {
        if h.committed == committed {
            return Ok(ImportEffect::Skipped);
        }
        if existing(policy, "note section", &n.section)? == ImportEffect::Skipped {
            return Ok(ImportEffect::Skipped);
        }
    }
    txn.put_note_delta(&NoteDelta {
        scope,
        section: n.section.clone(),
        session: owner,
        op: NoteOp::Set,
        text: committed,
        if_etag: None,
        created_at: n.updated_at,
    })?;
    txn.commit_notes(scope, owner, n.updated_at, &n.updated_by, u32::MAX)?;
    Ok(if have.is_some() {
        ImportEffect::Overwritten
    } else {
        ImportEffect::Applied
    })
}

fn watchpoint(txn: &mut dyn WriteTxn, w: &WatchRec, policy: ConflictPolicy) -> R<ImportEffect> {
    w.validate_schedule().map_err(|msg| err(StoreErrorKind::Integrity, msg))?;
    let id = w.id.hyphenated();
    if txn.tombstone(&id)?.is_some() {
        return Ok(ImportEffect::Skipped);
    }
    if let Some(have) = txn.watchpoints(false)?.into_iter().find(|x| x.id == w.id) {
        if existing(policy, "watchpoint", &id)? == ImportEffect::Skipped {
            return Ok(ImportEffect::Skipped);
        }
        return overwrite_watchpoint(txn, &have, w);
    }
    let on_entity = match &w.on_entity {
        Some(n) => Some(node_rid(txn, n, "a watchpoint")?),
        None => None,
    };
    let rid = txn.put_watchpoint(&NewWatchpoint {
        id: w.id,
        r#ref: short_ref(RefKind::Watchpoint, &w.id),
        on_entity,
        on_file_glob: w.on_file_glob.clone(),
        on_tool: w.on_tool.clone(),
        text: rd(&w.text),
        one_shot: w.one_shot,
        trust: w.trust,
        created_at: w.created_at,
        created_by: w.created_by.clone(),
        schedule: w.schedule,
    })?;
    if let Some(at) = w.done_at {
        txn.finish_watchpoint(rid, at)?;
    }
    Ok(ImportEffect::Applied)
}

fn overwrite_watchpoint(txn: &mut dyn WriteTxn, have: &Watchpoint, w: &WatchRec) -> R<ImportEffect> {
    match (&have.schedule, &w.schedule) {
        (Some(current), Some(incoming)) => {
            let owner = w
                .on_entity
                .as_ref()
                .map(|id| node_rid(txn, id, "a scheduled watchpoint"))
                .transpose()?;
            if have.on_entity != owner {
                return Err(err(StoreErrorKind::Conflict, "the scheduled watchpoint has a different owner"));
            }
            if have.done_at.is_some() || incoming.revision < current.revision {
                return Ok(ImportEffect::Skipped);
            }
            let mut merged = *incoming;
            if incoming.revision == current.revision {
                if incoming.due_at != current.due_at {
                    return Err(err(
                        StoreErrorKind::Conflict,
                        "the same watchpoint revision has a different due time",
                    ));
                }
                merged.acknowledged_at = current.acknowledged_at.or(incoming.acknowledged_at);
            }
            if &merged != current {
                txn.update_watch_schedule(have.rid, &merged)?;
            }
        }
        (None, None) => {}
        _ => {
            return Err(err(
                StoreErrorKind::Conflict,
                "a scheduled watchpoint and a touch watchpoint share an id",
            ))
        }
    }
    if let Some(at) = w.done_at.filter(|_| have.done_at.is_none()) {
        txn.finish_watchpoint(have.rid, at)?;
    }
    Ok(ImportEffect::Overwritten)
}

fn vector(txn: &mut dyn WriteTxn, v: &VectorRec) -> R<ImportEffect> {
    let Some(memory) = mem_rid(txn, &v.memory)? else {
        return Ok(ImportEffect::Skipped);
    };
    let space = txn.spaces()?.into_iter().find(|s| s.name == v.space).ok_or_else(|| {
        err(
            StoreErrorKind::Integrity,
            format!("vectors of the space {} come before it", v.space),
        )
    })?;
    if v.vec.len() != space.dims as usize {
        return Err(err(StoreErrorKind::Integrity, "a vector's length is not its space's dimensions"));
    }
    let code = centred_code(&v.vec, &space.code_center);
    txn.put_vectors(
        space.id,
        &[VectorWrite {
            memory,
            vec: v.vec.clone(),
            code,
        }],
    )?;
    Ok(ImportEffect::Applied)
}

fn tombstone(txn: &mut dyn WriteTxn, t: &TombstoneRec) -> R<ImportEffect> {
    let kind = TombstoneRec::static_kind(&t.kind)
        .ok_or_else(|| err(StoreErrorKind::Integrity, format!("an unknown tombstone kind {:?}", t.kind)))?;
    if let Some(id) = Uuid::parse(&t.id) {
        let deletion = || Tombstone {
            kind,
            deleted_at: t.deleted_at,
            reason: t.reason.clone(),
        };
        match kind {
            "memory" => {
                if let Some(rid) = mem_rid(txn, &id)? {
                    txn.delete_memories(&[rid], &deletion())?;
                    return Ok(ImportEffect::Overwritten);
                }
            }
            "watchpoint" => {
                if let Some(watch) = txn.watchpoints(false)?.into_iter().find(|w| w.id == id) {
                    txn.delete_watchpoint(watch.rid, &deletion())?;
                    return Ok(ImportEffect::Overwritten);
                }
            }
            _ => {}
        }
    }
    if txn.tombstone(&t.id)?.is_some() {
        return Ok(ImportEffect::Skipped);
    }
    txn.put_tombstone(t)?;
    Ok(ImportEffect::Applied)
}

/// The nodes of a stream that are other nodes of the target (the self node, a name already there):
/// later records naming the stream's node are rewritten to the target's.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NodeMap(pub std::collections::BTreeMap<Uuid, Uuid>);

impl NodeMap {
    /// Remembers what [`apply`] said about a node record.
    pub fn learn(&mut self, e: ImportEffect) {
        if let ImportEffect::Remapped { from, to } = e {
            self.0.insert(from, to);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Rewrites the node ids a record names.
    pub fn rewrite(&self, r: &mut ExportRecord) {
        if self.0.is_empty() {
            return;
        }
        let map = |id: &mut Uuid| {
            if let Some(to) = self.0.get(id) {
                *id = *to;
            }
        };
        match r {
            ExportRecord::Memory(m) => {
                if let Some((s, o)) = &mut m.claim {
                    map(s);
                    map(o);
                }
                m.mentions.iter_mut().for_each(|x| map(&mut x.node));
                m.spans.iter_mut().for_each(|x| map(&mut x.node));
                if let Some(a) = &mut m.source {
                    map(&mut a.node);
                }
            }
            ExportRecord::Source(s) => {
                map(&mut s.node);
            }
            ExportRecord::Watchpoint(w) => {
                if let Some(n) = &mut w.on_entity {
                    map(n);
                }
            }
            ExportRecord::Episode(e) => {
                for a in e.messages.iter_mut().filter_map(|m| m.author.as_mut()) {
                    map(a);
                }
            }
            ExportRecord::Core(c) => {
                if let Some(n) = &mut c.counterpart {
                    map(n);
                }
            }
            ExportRecord::EntityStats(s) => map(&mut s.node),
            ExportRecord::ForgetLog(f) => {
                if let Some(n) = &mut f.placeholder {
                    map(n);
                }
            }
            _ => {}
        }
    }
}

/// What [`finish`] queued and rebuilt.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FinishReport {
    pub rebuilt: RebuildReport,
    /// Memories (encoded or later) without a vector in an active space: `reembed` jobs queued.
    pub reembed: u64,
}

/// After the last batch: rebuilds the derived indexes, and queues a `reembed` job for every
/// memory that is past `encoded` and holds no vector in an active space (the stream carried none
/// for a matching space).
pub fn finish(txn: &mut dyn WriteTxn, now: Millis) -> R<FinishReport> {
    let rebuilt = txn.rebuild_derived()?;
    let active: Vec<SpaceId> = txn
        .spaces()?
        .into_iter()
        .filter(|s| s.state == SpaceState::Active)
        .map(|s| s.id)
        .collect();
    let mut reembed = 0;
    let mut after = 0;
    loop {
        let rids: Vec<MemRid> = txn.export_rids(ExportTable::Memory, after, 500)?.into_iter().map(MemRid).collect();
        let Some(&last) = rids.last() else { break };
        let mut has: Vec<MemRid> = Vec::new();
        for s in &active {
            has.extend(txn.codes_of(*s, &rids)?.into_iter().map(|(m, _)| m));
        }
        let mut queue = Vec::new();
        for m in txn.memories(&rids)? {
            if m.stage >= Stage::Encoded && !has.contains(&m.rid) {
                queue.push(NewJob {
                    kind: JobKind::Reembed,
                    target: jobs::target(m.rid),
                    priority: jobs::priority(m.appraisal.salience, m.trust),
                    next_attempt_at: now,
                });
            }
        }
        reembed += queue.len() as u64;
        txn.enqueue(&queue)?;
        after = last.0;
    }
    Ok(FinishReport { rebuilt, reembed })
}
