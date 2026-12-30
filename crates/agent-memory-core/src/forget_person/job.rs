//! The `forget_person` job (ingestion §14.1 steps 4-10): one short step per round, the progress in
//! the `forget_log` row's checkpoint, committed with the step's changes, so a killed job resumes
//! where it was and ends as an uninterrupted one does (FP-10). The surface forms are collected
//! again at each step from the person's node, which exists until the erasing step.
//!
//! SPEC: the late-writes pass and the erasure are one step (one transaction): a memory written
//! while the job ran is redacted by the full pass of that step, and no step runs after the node
//! is gone that still needs its names.

use std::collections::BTreeMap;
use std::sync::Arc;

use agent_memory_proto::v1::{EventKind, MentionRole};

use super::{forget_job, mark_message_memories, redact_forms, scan_forms, Checkpoint, Counts, PersonGroup, Step, BATCH};
use crate::engine::Engine;
use crate::error::ApiError;
use crate::model::enums::Status;
use crate::pipeline::{jobs, LEASE_MS, WORKER};
use crate::runtime::lanes::Priority;
use crate::storage::*;
use crate::text::find_spans;

/// What one step needs besides its transaction.
struct StepCtx {
    now: Millis,
    agent: AgentId,
    backend: Arc<dyn Backend>,
    /// Backups deleted by the physical step, outside the transaction.
    backups: u32,
}

/// What a step did.
struct Stepped {
    more: bool,
    rewrote: bool,
}

fn seq_of(target: &str) -> Option<u64> {
    target.strip_prefix("f:")?.parse().ok()
}

/// Runs the agent's ready `forget_person` jobs (one step each); returns how many ran.
pub fn run_round(engine: &Engine, agent: &AgentId) -> Result<u64, ApiError> {
    let Some((_, store)) = engine.stores.active(agent)? else {
        return Ok(0);
    };
    let now = engine.now();
    if !store.read()?.has_claimable_jobs(&[JobKind::ForgetPerson], now)? {
        return Ok(0);
    }
    let (leases, _) = engine.lanes.submit(agent, store.clone(), Priority::Pipeline, move |txn| {
        Ok(txn.claim(WORKER, &[JobKind::ForgetPerson], now, LEASE_MS, 1)?)
    })?;
    let mut ran = 0;
    for lease in leases {
        ran += 1;
        let Some(seq) = seq_of(&lease.target) else {
            engine.lanes.submit(agent, store.clone(), Priority::Pipeline, move |txn| {
                txn.finish(lease.job, &lease.token, &JobOutcome::Done)?;
                Ok(())
            })?;
            continue;
        };
        let at_cleanup = {
            let r = store.read()?;
            r.forget_log(seq)?
                .and_then(|l| l.checkpoint.as_deref().and_then(Checkpoint::parse))
                .is_some_and(|c| c.step == Step::Cleanup)
        };
        let mut backups = 0;
        if at_cleanup {
            match physical(engine, agent, &store, now) {
                Ok(n) => backups = n,
                Err(e) => {
                    fail(engine, agent, &store, &lease, seq, now, &e.message)?;
                    continue;
                }
            }
        }
        let sc = StepCtx {
            now,
            agent: agent.clone(),
            backend: engine.stores.backend().clone(),
            backups,
        };
        let l2 = lease.clone();
        let result = engine.lanes.submit(agent, store.clone(), Priority::Foreground, move |txn| {
            let s = step(txn, seq, &sc)?;
            txn.finish(l2.job, &l2.token, &JobOutcome::Done)?;
            if s.more {
                txn.enqueue(&[forget_job(seq, sc.now)])?;
            }
            Ok(s)
        });
        match result {
            Ok((s, _)) => {
                if s.rewrote {
                    // No vector of an old text survives, in the resident index or the query cache.
                    engine.codes.forget(agent);
                    engine.forget_query_vectors(agent);
                }
            }
            Err(e) => fail(engine, agent, &store, &lease, seq, now, &e.message)?,
        }
    }
    Ok(ran)
}

/// A step failed: its writes rolled back; the job retries, or the log row says it failed.
fn fail(engine: &Engine, agent: &AgentId, store: &Arc<dyn Store>, lease: &Lease, seq: u64, now: Millis, why: &str) -> Result<(), ApiError> {
    let outcome = jobs::failure(lease, now, why);
    let dead = matches!(outcome, JobOutcome::Failed { retry_at: None, .. });
    let (job, token) = (lease.job, lease.token.clone());
    engine.lanes.submit(agent, store.clone(), Priority::Foreground, move |txn| {
        txn.finish(job, &token, &outcome)?;
        if dead {
            if let Some(mut l) = txn.forget_log(seq)? {
                l.state = ForgetState::Failed;
                txn.log_forget(&l)?;
            }
        }
        Ok(())
    })?;
    Ok(())
}

/// Step 9, outside any transaction: merge the indexes, compact, truncate the WAL, delete the
/// store's older backups, clear the caches. Returns the backups deleted.
fn physical(engine: &Engine, agent: &AgentId, store: &Arc<dyn Store>, now: Millis) -> Result<u32, ApiError> {
    store.secure_cleanup()?;
    let mut deleted = 0;
    if let Some(dir) = &engine.cfg.backup_dir {
        let safe: String = agent
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                let ts = name
                    .strip_prefix(&format!("{safe}-"))
                    .and_then(|r| r.strip_suffix(".db"))
                    .and_then(|r| r.parse::<i64>().ok());
                if ts.is_some_and(|t| t <= now) && std::fs::remove_file(e.path()).is_ok() {
                    deleted += 1;
                }
            }
        }
    }
    engine.stores.backend().registry().apply(RegistryChange::Compact)?;
    engine.codes.forget(agent);
    engine.forget_query_vectors(agent);
    Ok(deleted)
}

/// The spans of a text recomputed for the nodes that are in it (the person's replaced by the
/// placeholder), after the text was rewritten.
fn respan(txn: &mut dyn WriteTxn, target: SpanTarget, rid: u64, text: &str, node: NodeRid, ph: NodeRid) -> Result<(), ApiError> {
    respan_as(txn, target, rid, text, |n| if n == node { ph } else { n }, Some(ph))
}

/// Finds the names in a rewritten text again: of the entities that it named before, each as `who` says, and of `also`.
pub(crate) fn respan_as(
    txn: &mut dyn WriteTxn,
    target: SpanTarget,
    rid: u64,
    text: &str,
    who: impl Fn(NodeRid) -> NodeRid,
    also: Option<NodeRid>,
) -> Result<(), ApiError> {
    let mut nodes: Vec<NodeRid> = txn.spans_in(target, &[rid])?.into_iter().map(|s| who(s.node)).collect();
    nodes.extend(also);
    nodes.sort();
    nodes.dedup();
    let mut spans = Vec::new();
    for n in txn.nodes(&nodes)? {
        let mut names: Vec<&str> = vec![n.name.as_str()];
        names.extend(n.aliases.iter().map(String::as_str));
        for (start, len) in find_spans(text, &names) {
            spans.push((n.rid, start, len));
        }
    }
    spans.sort_by_key(|s| (s.1, s.0));
    spans.dedup_by_key(|s| s.1);
    txn.put_spans(&[SpanWrite {
        target,
        target_rid: rid,
        spans,
    }])?;
    Ok(())
}

/// Every memory of what `node` said, whatever became of it.
pub(super) fn said(txn: &dyn ReadTxn, node: NodeRid, now: Millis) -> Result<Vec<MemRid>, ApiError> {
    let mut every = MemoryFilter::current(now);
    every.at = TimeSel::Any;
    every.statuses = (0..).map_while(Status::from_int).collect();
    let mentions = txn.mentions_of(node, MentionOrder::Recent, &every, u32::MAX)?.items;
    let by_them = mentions.into_iter().filter(|m| m.role == MentionRole::Author as i32);
    Ok(by_them.map(|m| m.memory).collect())
}

/// One page of what `node` said and of what was learned from conversations with `authors`, after the memory `after`: vectors
/// that were made with the name of its speaker, or with a request that these authors wrote, are made again. A memory that
/// holds the name itself is left to the residual pass. Returns the last one read, and how many.
fn unvoice(
    txn: &mut dyn WriteTxn,
    node: NodeRid,
    authors: &[NodeRid],
    forms: &[String],
    after: u64,
    limit: usize,
    now: Millis,
) -> Result<(Option<u64>, u32), ApiError> {
    let mut said = said(txn, node, now)?;
    said.extend(txn.memories_heard_with(authors, &[])?);
    said.retain(|m| m.0 > after);
    said.sort_unstable();
    said.dedup();
    said.truncate(limit);
    let holds = |text: &str| redact_forms(text, forms, "x").is_some();
    let same = txn
        .memories(&said)?
        .into_iter()
        .filter(|m| !holds(&m.text) && !holds(&m.search_extra));
    let same: Vec<MemRid> = same.map(|m| m.rid).collect();
    Ok((said.last().map(|m| m.0), jobs::embed_anew(txn, &same, now)?))
}

/// Queues the re-embedding of the memories whose text changed.
fn reembed(txn: &mut dyn WriteTxn, rids: &[u64], now: Millis) -> Result<(), ApiError> {
    let mut jobs_: Vec<NewJob> = Vec::new();
    for m in txn.memories(&rids.iter().map(|r| MemRid(*r)).collect::<Vec<_>>())? {
        jobs_.push(jobs::new_job_for(JobKind::Reembed, &m, now));
    }
    txn.enqueue(&jobs_)?;
    Ok(())
}

/// Step 5, second half: one page of a text kind, every occurrence of a form replaced.
#[allow(clippy::too_many_arguments)]
fn residual_page(
    txn: &mut dyn WriteTxn,
    forms: &[String],
    label: &str,
    node: NodeRid,
    ph: NodeRid,
    kind: TextKind,
    after: u64,
    now: Millis,
    counts: &mut Counts,
) -> Result<(u64, bool, bool), ApiError> {
    let limit = if kind == TextKind::Note { u32::MAX } else { BATCH };
    let rows = txn.texts_containing(&scan_forms(forms), kind, after, limit)?;
    let mut rewrites = Vec::new();
    for r in &rows {
        let t = redact_forms(&r.text, forms, label);
        let x = r.extra.as_deref().and_then(|x| redact_forms(x, forms, label));
        if t.is_some() || x.is_some() {
            rewrites.push(TextRewrite {
                kind,
                rid: r.rid,
                key: r.key.clone(),
                text: t.unwrap_or_else(|| r.text.clone()),
                extra: x.or_else(|| r.extra.clone()),
            });
        }
    }
    if !rewrites.is_empty() {
        if kind == TextKind::Message {
            let rows: Vec<u64> = rewrites.iter().map(|r| r.rid).collect();
            mark_message_memories(txn, ph, &[], &rows, now)?;
            // What the assistant said was embedded with the request that it replied to.
            let heard = txn.memories_heard_with(&[], &rows)?;
            counts.reembedded += jobs::embed_anew(txn, &heard, now)?;
        }
        txn.rewrite_texts(&rewrites)?;
        counts.residual += rewrites.len() as u32;
        if matches!(kind, TextKind::Gist | TextKind::Detail) {
            let target = if kind == TextKind::Gist {
                SpanTarget::Gist
            } else {
                SpanTarget::Detail
            };
            for w in &rewrites {
                respan(txn, target, w.rid, &w.text, node, ph)?;
            }
            let rids: Vec<u64> = rewrites.iter().map(|w| w.rid).collect();
            reembed(txn, &rids, now)?;
            counts.reembedded += rids.len() as u32;
        }
    }
    let last = rows.last().map_or(after, |r| r.rid);
    let exhausted = kind == TextKind::Note || (rows.len() as u32) < BATCH;
    Ok((last, exhausted, !rewrites.is_empty()))
}

fn step(txn: &mut dyn WriteTxn, seq: u64, sc: &StepCtx) -> Result<Stepped, ApiError> {
    let Some(mut log) = txn.forget_log(seq)? else {
        return Ok(Stepped {
            more: false,
            rewrote: false,
        });
    };
    let Some(mut cp) = log.checkpoint.as_deref().and_then(Checkpoint::parse) else {
        return Ok(Stepped {
            more: false,
            rewrote: false,
        });
    };
    let mut counts = Counts::from_json(&log.counts);
    let (node_rid, ph) = (NodeRid(cp.node), NodeRid(cp.placeholder));
    let label = log.label.clone().unwrap_or_default();
    let mut rewrote = false;
    let mut more = true;
    match cp.step {
        Step::Repoint => {
            let mut owners = txn.merged_members(node_rid)?;
            owners.push(node_rid);
            let mut left = BATCH;
            let mut done = true;
            let authors: Vec<NodeRid> = owners.iter().copied().chain([ph]).collect();
            for owner in owners {
                if left == 0 {
                    done = false;
                    break;
                }
                let moved = txn.repoint_node(owner, ph, left)?;
                left = left.saturating_sub(moved.rows);
                if !moved.done {
                    done = false;
                    break;
                }
            }
            if done {
                let forms = PersonGroup::load(txn, node_rid)?.forms;
                let (last, made) = unvoice(txn, ph, &authors, &forms, cp.cursor, BATCH as usize, sc.now)?;
                counts.reembedded += made;
                rewrote = made > 0;
                match last {
                    Some(last) => cp.cursor = last,
                    None => cp.step = Step::Spans,
                }
            }
        }
        Step::Spans => {
            let all = txn.spans_of(node_rid)?;
            let mut groups: BTreeMap<(u8, u64), usize> = BTreeMap::new();
            for s in &all {
                *groups.entry((s.target as u8, s.target_rid)).or_default() += 1;
            }
            let mut rewrites = Vec::new();
            let mut memory_rids = Vec::new();
            for ((t, rid), n) in groups.into_iter().take(BATCH as usize) {
                let target = SpanTarget::from_int(i64::from(t)).unwrap_or(SpanTarget::Gist);
                let text = match target {
                    SpanTarget::Gist => txn.memories(&[MemRid(rid)])?.into_iter().next().map(|m| m.text),
                    SpanTarget::Detail => txn.details(&[MemRid(rid)])?.into_iter().next().map(|d| d.1),
                    SpanTarget::Message => None,
                };
                let mine: Vec<&MentionSpan> = all.iter().filter(|s| s.target == target && s.target_rid == rid).collect();
                let Some(mut text) = text else {
                    // The row is gone: its spans go with it; nothing to rewrite.
                    txn.put_spans(&[SpanWrite {
                        target,
                        target_rid: rid,
                        spans: vec![],
                    }])?;
                    continue;
                };
                for s in mine.iter().rev() {
                    let (a, b) = (s.start as usize, (s.start + s.len) as usize);
                    if b <= text.len() && text.is_char_boundary(a) && text.is_char_boundary(b) {
                        text.replace_range(a..b, &label);
                    }
                }
                counts.spans += n as u32;
                match target {
                    SpanTarget::Gist => counts.memories += 1,
                    SpanTarget::Detail => counts.details += 1,
                    SpanTarget::Message => counts.messages += 1,
                }
                if target != SpanTarget::Message {
                    memory_rids.push(rid);
                }
                rewrites.push((target, rid, text));
            }
            let batch: Vec<TextRewrite> = rewrites
                .iter()
                .map(|(t, rid, text)| TextRewrite {
                    kind: if *t == SpanTarget::Gist { TextKind::Gist } else { TextKind::Detail },
                    rid: *rid,
                    key: String::new(),
                    text: text.clone(),
                    extra: None,
                })
                .collect();
            txn.rewrite_texts(&batch)?;
            for (t, rid, text) in &rewrites {
                respan(txn, *t, *rid, text, node_rid, ph)?;
            }
            memory_rids.sort();
            memory_rids.dedup();
            reembed(txn, &memory_rids, sc.now)?;
            counts.reembedded += memory_rids.len() as u32;
            rewrote = !batch.is_empty();
            if txn.spans_of(node_rid)?.is_empty() {
                cp.step = Step::Residual;
                cp.kind = 1;
                cp.cursor = 0;
            }
        }
        Step::Residual => {
            let group = PersonGroup::load(txn, node_rid)?;
            let forms = group.forms;
            let kind = TextKind::from_int(cp.kind).unwrap_or(TextKind::Gist);
            let (last, exhausted, did) = residual_page(txn, &forms, &label, node_rid, ph, kind, cp.cursor, sc.now, &mut counts)?;
            rewrote = did;
            if exhausted {
                match TextKind::from_int(cp.kind + 1) {
                    Some(next) => {
                        cp.kind = next.as_int();
                        cp.cursor = 0;
                    }
                    None => cp.step = Step::Erase,
                }
            } else {
                cp.cursor = last;
            }
        }
        Step::Erase => {
            let group = PersonGroup::load(txn, node_rid)?;
            let forms = group.forms;
            // The late-writes pass: what refers to the node once more, then every text once more.
            let mut authors = group.rids.clone();
            authors.push(ph);
            mark_message_memories(txn, ph, &authors, &[], sc.now)?;
            for &owner in &group.rids {
                counts.reembedded += unvoice(txn, owner, &[owner], &forms, 0, usize::MAX, sc.now)?.1;
                txn.repoint_node(owner, ph, u32::MAX)?;
            }
            for kind in TextKind::ALL {
                let mut after = 0;
                loop {
                    let (last, exhausted, did) = residual_page(txn, &forms, &label, node_rid, ph, kind, after, sc.now, &mut counts)?;
                    rewrote |= did;
                    if exhausted {
                        break;
                    }
                    after = last;
                }
            }
            // F1: a feedback mark keeps a question's term hashes; every mark that holds one of the
            // person's names or aliases goes (the hash of a name is a name).
            txn.drop_feedback_terms(&crate::model::feedback::name_terms(&forms))?;
            if !group.identities.is_empty() {
                sc.backend.registry().apply(RegistryChange::Identities {
                    agent: sc.agent.clone(),
                    identities: group.identities,
                    known: false,
                })?;
            }
            // Erase duplicates first. Removing the survivor alone would make
            // merged names, identities and watches reachable again on SQLite.
            let tombstone = Tombstone {
                kind: "node",
                deleted_at: sc.now,
                reason: "forgotten".into(),
            };
            for owner in group.rids {
                if owner != node_rid {
                    txn.unmerge_node(owner, &[], sc.now)?;
                }
                txn.erase_node(owner, &tombstone)?;
            }
            cp.step = Step::Cleanup;
        }
        Step::Cleanup => {
            counts.backups_deleted = sc.backups;
            let phn = txn.nodes(&[ph])?.into_iter().next();
            log.state = ForgetState::Completed;
            log.checkpoint = None;
            log.counts = counts.to_json();
            txn.log_forget(&log)?;
            if let Some(p) = phn {
                txn.append_events(&[NewEvent {
                    at: sc.now,
                    kind: EventKind::PersonForgotten as i32,
                    subject: format!("n:{}", p.id.hyphenated()),
                    session: None,
                    data: vec![
                        ("placeholder".into(), p.r#ref.clone()),
                        ("label".into(), label.clone()),
                        ("memories".into(), counts.memories.to_string()),
                        ("details".into(), counts.details.to_string()),
                        ("episode_messages".into(), counts.messages.to_string()),
                        ("residual".into(), counts.residual.to_string()),
                        ("reembedded".into(), counts.reembedded.to_string()),
                        ("backups_deleted".into(), counts.backups_deleted.to_string()),
                    ],
                }])?;
            }
            more = false;
        }
    }
    if more {
        log.checkpoint = Some(cp.render());
        log.counts = counts.to_json();
        txn.log_forget(&log)?;
    }
    Ok(Stepped { more, rewrote })
}
