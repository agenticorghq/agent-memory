//! C6b: entity merges (ingestion §11, interfaces §8.15). `entity merge` (admin) sets
//! `merged_into` on the duplicate and rewrites nothing: storage reads follow the merge (the
//! survivor answers for the duplicate's names, refs and identities and gathers its edges,
//! mentions and spans). `entity unmerge` undoes one merge from its lineage. The sleep cycle's
//! daily `consolidate_entities` merges near duplicates of one kind that are not people or agents.
//!
//! Lineage: store meta `merged_ref:<n- ref of the duplicate>` = `<from rid> <into rid> k:<kind>
//! <moved…>` (the survivor's kind before the merge when the merge changed it, and the nodes that
//! had been merged into the duplicate and were re-pointed to the survivor), and an
//! `entity_merged` event on the duplicate with the survivor, the reason and who merged.

use agent_memory_proto::v1::{EntityMergeInput, EntityMergeOutput, EntityUnmergeInput, EntityUnmergeOutput, EventKind};

use crate::dispatch::idempotency::{self, Done};
use crate::dispatch::{check_len, decode_input, Ctx, Output};
use crate::error::ApiError;
use crate::model::node_to_wire;
use crate::read::entities::{ambiguous, resolve, Resolved};
use crate::read::review::{identities_allow, similarity, with_group_identities, GUARDED};
use crate::runtime::lanes::Priority;
use crate::storage::*;
use crate::text::FUZZY_MIN;

fn lineage_key(r: &str) -> String {
    format!("merged_ref:{r}")
}

/// Whether `a` and `b` may be merged at all: distinct, unmerged, neither the agent itself, kinds
/// agreeing (or one is `concept`), not told apart by identities.
pub fn mergeable(a: &Node, b: &Node) -> Result<(), ApiError> {
    if a.rid == b.rid {
        return Err(ApiError::invalid("into", "an entity cannot be merged into itself"));
    }
    if a.is_self || b.is_self {
        return Err(ApiError::invalid("from", "the agent itself is never merged"));
    }
    if a.kind != b.kind && a.kind != "concept" && b.kind != "concept" {
        return Err(ApiError::conflict(format!("the kinds differ ({} and {})", a.kind, b.kind)));
    }
    if !identities_allow(a, b) {
        return Err(ApiError::conflict("the entities hold different external identities"));
    }
    Ok(())
}

/// Merges `from` into `into` and records the lineage; a `concept` survivor takes the duplicate's
/// more specific kind.
pub fn merge(txn: &mut dyn WriteTxn, from: &Node, into: &Node, reason: &str, by: &str, now: Millis) -> Result<(), ApiError> {
    let privacy = crate::read::privacy::Privacy::load(txn)?;
    if privacy.hides_node(from.rid) || privacy.hides_node(into.rid) {
        return Err(ApiError::conflict("a protected identity cannot be merged"));
    }
    // The identities of what was merged into either side count too.
    mergeable(&with_group_identities(&*txn, from)?, &with_group_identities(&*txn, into)?)?;
    let moved = txn.merge_node(from.rid, into.rid, now)?;
    // The survivor's kind before, when the merge changed it (restored by an unmerge).
    let mut kind_before = String::from("k:");
    if into.kind == "concept" && from.kind != "concept" {
        txn.set_node_kind(into.rid, &from.kind, now)?;
        kind_before.push_str(&into.kind);
    }
    let mut record = vec![from.rid.0.to_string(), into.rid.0.to_string(), kind_before];
    record.extend(moved.iter().map(|m| m.0.to_string()));
    txn.set_meta_value(&lineage_key(&from.r#ref), &record.join(" "))?;
    txn.append_events(&[NewEvent {
        at: now,
        kind: EventKind::EntityMerged as i32,
        subject: format!("n:{}", from.id.hyphenated()),
        session: None,
        data: vec![
            ("into".into(), into.r#ref.clone()),
            ("reason".into(), reason.into()),
            ("by".into(), by.into()),
        ],
    }])?;
    Ok(())
}

fn one(txn: &dyn ReadTxn, field: &str, name: &str, now: Millis) -> Result<Node, ApiError> {
    match resolve(txn, name)? {
        Resolved::One(n, _) => Ok(*n),
        Resolved::Ambiguous(ns) => Err(ambiguous(txn, name, &ns, field, now)?),
        Resolved::NotFound => Err(ApiError::not_found("no entity matches this name, ref or identity").field(field)),
    }
}

pub fn merge_handle(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: EntityMergeInput = decode_input(input)?;
    ctx.set_input(&input);
    check_len("from", input.from.trim(), 1, 128)?;
    check_len("into", input.into.trim(), 1, 128)?;
    check_len("reason", input.reason.trim(), 1, 500)?;
    let (now, by) = (ctx.now, ctx.caller.credential.clone());
    let result = idempotency::write(ctx, Priority::Ack, move |txn| {
        let from = one(&*txn, "from", &input.from, now)?;
        let into = one(&*txn, "into", &input.into, now)?;
        merge(txn, &from, &into, input.reason.trim(), &by, now)?;
        let node = txn.nodes(&[into.rid])?.into_iter().next().unwrap_or(into);
        Ok(Done {
            data: prost::Message::encode_to_vec(&EntityMergeOutput {
                node: Some(node_to_wire(&node)),
            }),
            affected: vec![from.id.hyphenated(), node.id.hyphenated()],
        })
    });
    let (applied, revision) = result?;
    let mut out = applied.output(revision);
    let o = <EntityMergeOutput as prost::Message>::decode(out.data.as_slice()).unwrap_or_default();
    out.text = Some(format!("ok merged into {}\n", o.node.map(|n| n.r#ref).unwrap_or_default()));
    Ok(out)
}

pub fn unmerge_handle(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: EntityUnmergeInput = decode_input(input)?;
    ctx.set_input(&input);
    let entity = input.entity.trim().to_string();
    check_len("entity", &entity, 1, 128)?;
    check_len("reason", input.reason.trim(), 1, 500)?;
    let (now, by) = (ctx.now, ctx.caller.credential.clone());
    let result = idempotency::write(ctx, Priority::Ack, move |txn| {
        let record = txn.meta_value(&lineage_key(&entity))?.unwrap_or_default();
        let kind_before = record
            .split_whitespace()
            .find_map(|x| x.strip_prefix("k:"))
            .unwrap_or("")
            .to_string();
        let rids: Vec<NodeRid> = record.split_whitespace().filter_map(|x| x.parse().ok().map(NodeRid)).collect();
        let (Some(from), Some(into)) = (rids.first().copied(), rids.get(1).copied()) else {
            return Err(ApiError::not_found("no merge of this entity (give the merged entity's n- ref)").field("entity"));
        };
        if !txn.merged_into(&[from])?.iter().any(|(_, s)| *s == into) {
            return Err(ApiError::conflict("this merge was changed since; unmerge the later merge first").field("entity"));
        }
        let privacy = crate::read::privacy::Privacy::load(txn)?;
        if rids.iter().any(|rid| privacy.hides_node(*rid)) {
            return Err(ApiError::conflict("a protected identity cannot be unmerged"));
        }
        txn.unmerge_node(from, &rids[2..], now)?;
        if !kind_before.is_empty() {
            txn.set_node_kind(into, &kind_before, now)?;
        }
        txn.set_meta_value(&lineage_key(&entity), "")?;
        let node = txn
            .nodes(&[from])?
            .into_iter()
            .next()
            .ok_or_else(|| ApiError::not_found("the entity is gone").field("entity"))?;
        txn.append_events(&[NewEvent {
            at: now,
            kind: EventKind::EntityUpdated as i32,
            subject: format!("n:{}", node.id.hyphenated()),
            session: None,
            data: vec![
                (
                    "unmerged_from".into(),
                    txn.nodes(&[into])?.first().map(|n| n.r#ref.clone()).unwrap_or_default(),
                ),
                ("reason".into(), input.reason.trim().into()),
                ("by".into(), by),
            ],
        }])?;
        Ok(Done {
            data: prost::Message::encode_to_vec(&EntityUnmergeOutput {
                node: Some(node_to_wire(&node)),
            }),
            affected: vec![node.id.hyphenated()],
        })
    });
    let (applied, revision) = result?;
    let mut out = applied.output(revision);
    let o = <EntityUnmergeOutput as prost::Message>::decode(out.data.as_slice()).unwrap_or_default();
    out.text = Some(format!("ok {}\n", o.node.map(|n| n.r#ref).unwrap_or_default()));
    Ok(out)
}

/// Store meta: when the last full `consolidate_entities` pass ended, and where a pass is.
const DONE_KEY: &str = "entities_consolidated_at";
const CURSOR_KEY: &str = "entities_cursor";
/// Nodes looked at per sleep cycle.
const PAGE: u32 = 500;
const CANDIDATES: u32 = 50;
const DAY_MS: i64 = 24 * 3_600_000;

/// One step of the daily `consolidate_entities` (ingestion §11): when a day has passed since the
/// last full pass (or a pass is under way), up to 500 unmerged nodes that are not people or agents
/// are compared with their trigram candidates of the same kind; a pair within shingle Jaccard
/// 0.82 that identities do not tell apart is merged, the newer node into the older. Returns the
/// merges made.
pub fn consolidate(txn: &mut dyn WriteTxn, now: Millis) -> Result<u32, ApiError> {
    let cursor: Option<NodeRid> = txn.meta_value(CURSOR_KEY)?.and_then(|v| v.parse().ok()).map(NodeRid);
    let last: i64 = txn.meta_value(DONE_KEY)?.and_then(|v| v.parse().ok()).unwrap_or(i64::MIN);
    if cursor.is_none() && last > now - DAY_MS {
        return Ok(0);
    }
    let page = txn.nodes_of_kinds(&[], &GUARDED, cursor, PAGE)?;
    let mut merged = 0;
    for a in &page {
        if a.is_self || !txn.merged_into(&[a.rid])?.is_empty() {
            continue;
        }
        for b in txn.nodes_fuzzy(&a.name, &[a.kind.as_str()], &[], CANDIDATES)? {
            if b.rid == a.rid || b.kind != a.kind || !identities_allow(a, &b) || similarity(a, &b) < FUZZY_MIN {
                continue;
            }
            let (from, into) = if a.rid > b.rid { (a, &b) } else { (&b, a) };
            if !txn.merged_into(&[from.rid, into.rid])?.is_empty()
                || mergeable(&with_group_identities(&*txn, from)?, &with_group_identities(&*txn, into)?).is_err()
            {
                continue;
            }
            merge(txn, from, into, "consolidate_entities", "engine", now)?;
            merged += 1;
            if from.rid == a.rid {
                break;
            }
        }
    }
    if page.len() as u32 == PAGE {
        txn.set_meta_value(CURSOR_KEY, &page.last().map_or(0, |n| n.rid.0).to_string())?;
    } else {
        txn.set_meta_value(CURSOR_KEY, "")?;
        txn.set_meta_value(DONE_KEY, &now.to_string())?;
    }
    Ok(merged)
}
