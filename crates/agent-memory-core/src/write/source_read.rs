//! C4a2: `source read` (ingestion §9.2), an admin operation on one agent's store. It upserts the
//! source and its entity with the asserted authority and rule policy, diffs the manifest against
//! the chunks last read, and queues `project` jobs: a new anchor is projected, a changed one marks
//! its memories stale and is projected again, a removed one ends its memories (`valid_to = now`,
//! stale); a first read also queues the whole document (`#`).

use agent_memory_proto::v1::{EventKind, SourceDiff, SourceReadInput, SourceReadOutput};
use prost::Message;

use crate::dispatch::idempotency::{self, Done};
use crate::dispatch::{check_len, decode_input, Ctx, Output};
use crate::error::ApiError;
use crate::model::query::{MemoryFilter, MemoryQuery};
use crate::model::source::{self, Source, SourceAuthority, SourceChunk, SourceKind};
use crate::model::{short_ref, RefKind};
use crate::runtime::lanes::Priority;
use crate::storage::*;

/// The most chunks one manifest lists (ingestion §9.2).
pub const CHUNKS_MAX: usize = 2_000;
const HASH_MAX: usize = 128;
/// The most anchored memories one anchor's diff touches.
const ANCHORED_MAX: u32 = 10_000;

/// The target of the `project` job for one anchor: `p:<source rid><anchor>` (anchors start with `#`).
pub fn job_target(source: SourceRid, anchor: &str) -> String {
    format!("p:{}{anchor}", source.0)
}

/// The source and anchor a `project` job names.
pub fn parse_target(t: &str) -> Option<(SourceRid, String)> {
    let rest = t.strip_prefix("p:")?;
    let i = rest.find('#')?;
    Some((SourceRid(rest[..i].parse().ok()?), rest[i..].to_string()))
}

fn authority(v: Option<i32>) -> Result<SourceAuthority, ApiError> {
    Ok(match v {
        None | Some(0) | Some(1) => SourceAuthority::None,
        Some(2) => SourceAuthority::System,
        Some(3) => SourceAuthority::Admin,
        _ => return Err(ApiError::invalid("authority", "none, system or admin")),
    })
}

fn policy(v: Option<i32>) -> Result<u8, ApiError> {
    Ok(match v {
        None | Some(0) | Some(1) => 0,
        Some(2) => 1,
        Some(3) => 2,
        _ => return Err(ApiError::invalid("rule_policy", "ignore, propose or adopt")),
    })
}

pub(crate) fn hash_ok(h: &str) -> bool {
    !h.is_empty() && h.len() <= HASH_MAX && !h.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// The anchored memories of one anchor that are current now.
fn anchored(txn: &dyn ReadTxn, s: SourceRid, anchor: &str, now: Millis) -> Result<Vec<Memory>, StoreError> {
    let mut q = MemoryQuery::new(MemoryFilter::current(now));
    q.source = Some(s);
    q.anchor = Some(anchor.to_string());
    q.limit = ANCHORED_MAX;
    Ok(txn.query(&q)?.items)
}

/// Checks a manifest's chunks (at most 2,000; anchors once each, `#` reserved).
pub fn manifest(input: &[agent_memory_proto::v1::ChunkRef], version: &Option<String>) -> Result<Vec<SourceChunk>, ApiError> {
    if input.len() > CHUNKS_MAX {
        return Err(ApiError::invalid("chunks", "at most 2,000 chunks"));
    }
    let mut chunks: Vec<SourceChunk> = Vec::with_capacity(input.len());
    for (i, c) in input.iter().enumerate() {
        let anchor = crate::write::sources::normalize_anchor(Some(&c.anchor));
        if !source::valid_anchor(&anchor) || anchor == source::WHOLE {
            return Err(ApiError::invalid(
                format!("chunks[{i}].anchor"),
                "a section anchor of 1 to 256 bytes, not #",
            ));
        }
        if !hash_ok(&c.hash) {
            return Err(ApiError::invalid(format!("chunks[{i}].hash"), "the blake3 of the chunk text"));
        }
        if chunks.iter().any(|x| x.anchor == anchor) {
            return Err(ApiError::invalid(format!("chunks[{i}].anchor"), "each anchor once"));
        }
        chunks.push(SourceChunk {
            anchor,
            hash: c.hash.clone(),
            seen_version: version.clone(),
            state: 0,
        });
    }
    Ok(chunks)
}

pub fn handle(ctx: &mut Ctx, raw: &[u8]) -> Result<Output, ApiError> {
    let mut input: SourceReadInput = decode_input(raw)?;
    ctx.set_input(&input);
    let uri = input.uri.trim().to_string();
    if !source::valid_uri(&uri) {
        return Err(ApiError::invalid("uri", "a URI of 1 to 1,024 bytes without spaces"));
    }
    // C4c: a workspace document without a manifest is read here and its sections registered; its
    // jobs are the built-in worker's (`ProjectWorkspace`).
    let mut job_kind = JobKind::Project;
    if input.content_hash.is_empty() && input.chunks.is_empty() {
        if let Some(ws) = ctx.engine.workspace.clone() {
            if let Some(text) = ws.read(&uri).map_err(|e| ApiError::invalid("uri", e.message))? {
                input.content_hash = crate::workspace::hash(&text);
                input.chunks = crate::workspace::sections(&uri, &text)
                    .into_iter()
                    .map(|(anchor, t)| agent_memory_proto::v1::ChunkRef {
                        hash: crate::workspace::hash(&t),
                        anchor,
                    })
                    .collect();
                job_kind = JobKind::ProjectWorkspace;
            }
        }
    }
    if !hash_ok(&input.content_hash) {
        return Err(ApiError::invalid("content_hash", "the blake3 of the version read"));
    }
    if let Some(v) = &input.version {
        if !hash_ok(v) {
            return Err(ApiError::invalid("version", "a version label of 1 to 128 bytes without spaces"));
        }
    }
    if let Some(t) = &input.title {
        check_len("title", t.trim(), 1, 128)?;
    }
    let kind = match input.kind.trim() {
        "" => SourceKind::of_uri(&uri),
        k => SourceKind::from_word(k).ok_or_else(|| ApiError::invalid("kind", "document, file, web or other"))?,
    };
    let (auth, rule_policy) = (authority(input.authority)?, policy(input.rule_policy)?);
    let chunks = manifest(&input.chunks, &input.version)?;
    let (now, by) = (ctx.now, ctx.caller.credential.clone());
    let (source_id, node_id) = (ctx.engine.ids.uuid_v7(now), ctx.engine.ids.uuid_v7(now));
    let title = input.title.as_deref().map(str::trim).map(String::from);
    let (version, content_hash) = (input.version.clone(), input.content_hash.clone());
    let (applied, revision) = idempotency::write(ctx, Priority::Foreground, move |txn| {
        let existing = txn.source_by_uri(&uri)?;
        let first = existing.is_none();
        let mut s = match existing {
            Some(s) => s,
            None => {
                let name = title.clone().unwrap_or_else(|| source::node_name(&uri));
                let node = crate::write::sources::source_node(txn, &uri, name, node_id, kind, crate::model::enums::Trust::Admin, now)?;
                Source {
                    rid: SourceRid(0),
                    id: source_id,
                    r#ref: short_ref(RefKind::Source, &source_id),
                    node,
                    uri: uri.clone(),
                    kind,
                    version: None,
                    content_hash: String::new(),
                    authority: SourceAuthority::None,
                    rule_policy: 0,
                    asserted_by: None,
                    state: 0,
                    reads: 0,
                    first_read_at: now,
                    last_read_at: now,
                }
            }
        };
        let old_hash = s.content_hash.clone();
        // A raised rule policy (or a new admin authority) re-projects the sections already read,
        // so a document switched to `propose` or `adopt` yields its rules without a text change.
        let raised = !first
            && auth == SourceAuthority::Admin
            && rule_policy > 0
            && (s.authority != SourceAuthority::Admin || s.rule_policy != rule_policy);
        // A lowered one (`ignore`, or no longer `admin`) ends the rules the document gave.
        let lowered = !first
            && crate::write::source_rules::yields_rules(s.authority, s.rule_policy)
            && !crate::write::source_rules::yields_rules(auth, rule_policy);
        s.version = version.clone().or(s.version);
        s.content_hash = content_hash.clone();
        s.authority = auth;
        s.rule_policy = rule_policy;
        s.asserted_by = Some(by.clone());
        s.state = 0;
        s.reads = s.reads.saturating_add(1);
        s.last_read_at = now;
        let rid = txn.put_source(&s)?;
        s.rid = rid;
        let mut diff = apply_manifest(txn, rid, &uri, &chunks, (first, &old_hash, &content_hash), Some(job_kind), now)?;
        if lowered {
            let prefix = crate::write::source_rules::source_prefix(&uri);
            crate::write::source_rules::deprecate(txn, &prefix, "the source no longer yields rules", now)?;
        }
        if raised {
            let queued: Vec<&String> = diff.added.iter().chain(&diff.changed).collect();
            let mut again: Vec<NewJob> = chunks
                .iter()
                .filter(|c| !queued.contains(&&c.anchor))
                .map(|c| project_job(rid, &c.anchor, job_kind, now))
                .collect();
            if old_hash == content_hash {
                again.push(project_job(rid, source::WHOLE, job_kind, now));
            }
            diff.jobs += again.len() as u32;
            txn.enqueue(&again)?;
        }
        let node = txn.nodes(&[s.node])?.pop();
        txn.append_events(&[NewEvent {
            at: now,
            kind: EventKind::SourceRead as i32,
            subject: format!("s:{}", s.id.hyphenated()),
            session: None,
            data: vec![
                ("ref".into(), s.r#ref.clone()),
                ("added".into(), diff.added.len().to_string()),
                ("changed".into(), diff.changed.len().to_string()),
                ("removed".into(), diff.removed.len().to_string()),
                ("jobs".into(), diff.jobs.to_string()),
            ],
        }])?;
        let stale = diff.changed.len() as u32;
        let out = SourceReadOutput {
            source: node.map(|n| crate::read::about_sources::source_to_wire(&s, &n, stale)),
            diff: Some(diff),
        };
        Ok(Done {
            data: out.encode_to_vec(),
            affected: vec![s.id.hyphenated()],
        })
    })?;
    let mut o = applied.output(revision);
    let out = SourceReadOutput::decode(o.data.as_slice()).unwrap_or_default();
    let d = out.diff.unwrap_or_default();
    o.text = Some(format!(
        "ok {} added {} changed {} removed {} jobs {}\n",
        out.source.map(|s| s.r#ref).unwrap_or_default(),
        d.added.len(),
        d.changed.len(),
        d.removed.len(),
        d.jobs
    ));
    Ok(o)
}

/// Applies a manifest to source `rid`: stale marks for changed anchors, ended memories for removed
/// ones, the chunk rows, and, when `queue`, the `project` jobs (a changed anchor left unqueued keeps
/// state `changed`, so the next `source read` projects it). `hashes` is (first read, old content
/// hash, new content hash).
pub fn apply_manifest(
    txn: &mut dyn WriteTxn,
    rid: SourceRid,
    uri: &str,
    chunks: &[SourceChunk],
    hashes: (bool, &str, &str),
    queue: Option<JobKind>,
    now: Millis,
) -> Result<SourceDiff, ApiError> {
    let (first, old_hash, content_hash) = hashes;
    let kind = queue.unwrap_or(JobKind::Project);
    // The diff against the chunks last read.
    let before = txn.source_chunks(rid)?;
    let live = |c: &&SourceChunk| c.state != 2;
    let mut diff = SourceDiff::default();
    let mut jobs: Vec<NewJob> = Vec::new();
    let mut changes: Vec<MemoryChange> = Vec::new();
    let mut put: Vec<SourceChunk> = Vec::new();
    for c in chunks {
        match before.iter().filter(live).find(|b| b.anchor == c.anchor) {
            None => diff.added.push(c.anchor.clone()),
            Some(b) if b.hash != c.hash || b.state == 1 => {
                diff.changed.push(c.anchor.clone());
                for m in anchored(&*txn, rid, &c.anchor, now)? {
                    if !m.stale {
                        changes.push(MemoryChange {
                            rid: m.rid,
                            stale: Some(true),
                            ..Default::default()
                        });
                    }
                }
            }
            Some(_) => continue,
        }
        jobs.push(project_job(rid, &c.anchor, kind, now));
        put.push(SourceChunk {
            state: if queue.is_some() { 0 } else { 1 },
            ..c.clone()
        });
    }
    for b in before.iter().filter(live) {
        if chunks.iter().any(|c| c.anchor == b.anchor) {
            continue;
        }
        diff.removed.push(b.anchor.clone());
        for m in anchored(&*txn, rid, &b.anchor, now)? {
            changes.push(MemoryChange {
                rid: m.rid,
                stale: Some(true),
                valid_to: Some(Some(m.valid_to.map_or(now, |t| t.min(now)))),
                ..Default::default()
            });
        }
        put.push(SourceChunk { state: 2, ..b.clone() });
        // The section's rules (suggestions included) go with it.
        let prefix = crate::write::source_rules::key_prefix(uri, &b.anchor);
        crate::write::source_rules::deprecate(txn, &prefix, "the section is gone from the source", now)?;
    }
    // The whole document (`#`): on the first read, and again when its content hash changed.
    if first {
        jobs.push(project_job(rid, source::WHOLE, kind, now));
    } else if old_hash != content_hash {
        for m in anchored(&*txn, rid, source::WHOLE, now)? {
            if !m.stale {
                changes.push(MemoryChange {
                    rid: m.rid,
                    stale: Some(true),
                    ..Default::default()
                });
            }
        }
        jobs.push(project_job(rid, source::WHOLE, kind, now));
    }
    diff.stale_memories = changes.len() as u32;
    diff.jobs = jobs.len() as u32;
    for ch in changes.chunks(500) {
        txn.update_memories(ch)?;
    }
    txn.put_source_chunks(rid, &put)?;
    if queue.is_some() {
        txn.enqueue(&jobs)?;
    } else {
        diff.jobs = 0;
    }
    Ok(diff)
}

fn project_job(source: SourceRid, anchor: &str, kind: JobKind, now: Millis) -> NewJob {
    NewJob {
        kind,
        target: job_target(source, anchor),
        priority: 100,
        next_attempt_at: now,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_round_trip() {
        assert_eq!(
            parse_target(&job_target(SourceRid(7), "#deploy/canary")),
            Some((SourceRid(7), "#deploy/canary".into()))
        );
        assert_eq!(parse_target(&job_target(SourceRid(3), "#")), Some((SourceRid(3), "#".into())));
        assert_eq!(parse_target("e:5"), None);
    }
}
