//! `review` (interfaces §8.16, ingestion §11; C6): what waits for the admin and nobody else.
//! Rule suggestions are the store's proposed rules (`rule confirm` adopts one; first page only).
//! Merge candidates are pairs of `person` or `agent` nodes whose names are within shingle Jaccard
//! 0.82 (the link stage never merges those by name): unmerged, not the agent itself, of one kind,
//! and not told apart by external identities (two nodes that each hold identities and share none
//! are different). The scan pages by node; `next_cursor` resumes it.

use agent_memory_proto::v1::{MergeCandidate, ReviewInput, ReviewOutput};

use crate::dispatch::{decode_input, Ctx, Output};
use crate::error::ApiError;
use crate::model::enums::Status;
use crate::model::{memory_to_wire, node_to_wire};
use crate::render::Text;
use crate::sanitize::for_render;
use crate::storage::*;
use crate::text::{name_similarity, FUZZY_MIN};

/// Nodes scanned per page.
const PAGE: u32 = 200;
/// Fuzzy candidates read per node.
const CANDIDATES: u32 = 50;
/// The kinds only the admin (or a shared identity) merges.
pub const GUARDED: [&str; 2] = ["person", "agent"];

/// Whether `a` and `b` may be the same entity by their identities: unless both hold some and
/// share none. Give nodes [`with_group_identities`] where merges may have gathered identities.
pub fn identities_allow(a: &Node, b: &Node) -> bool {
    a.identities.is_empty() || b.identities.is_empty() || a.identities.iter().any(|i| b.identities.contains(i))
}

/// `n` with the identities of the nodes merged into it too (C6b: a survivor holds them all).
pub fn with_group_identities(txn: &dyn ReadTxn, n: &Node) -> Result<Node, StoreError> {
    let members = txn.merged_members(n.rid)?;
    let mut out = n.clone();
    if !members.is_empty() {
        for m in txn.nodes(&members)? {
            out.identities.extend(m.identities);
        }
        out.identities.sort();
        out.identities.dedup();
    }
    Ok(out)
}

/// The best similarity of two nodes' names and aliases.
pub fn similarity(a: &Node, b: &Node) -> f32 {
    let keys = |n: &Node| -> Vec<String> {
        std::iter::once(n.name_key.clone())
            .chain(n.aliases.iter().map(|x| crate::text::name_key(x)))
            .collect()
    };
    let (ka, kb) = (keys(a), keys(b));
    ka.iter()
        .flat_map(|x| kb.iter().map(move |y| name_similarity(x, y)))
        .fold(0.0, f32::max)
}

/// A candidate pair and its similarity.
pub type Pair = (Node, Node, f32);

/// The near twins of `a`: nodes of its kind found by its name or any alias, within 0.82, that
/// identities do not tell apart.
fn twins(txn: &dyn ReadTxn, a: &Node) -> Result<Vec<(Node, f32)>, StoreError> {
    let mut out: Vec<(Node, f32)> = Vec::new();
    for name in std::iter::once(&a.name).chain(&a.aliases) {
        for b in txn.nodes_fuzzy(name, &[a.kind.as_str()], &[], CANDIDATES)? {
            let b = with_group_identities(txn, &b)?;
            if b.rid == a.rid || b.is_self || b.kind != a.kind || !identities_allow(a, &b) || out.iter().any(|(x, _)| x.rid == b.rid) {
                continue;
            }
            let sim = similarity(a, &b);
            if sim >= FUZZY_MIN {
                out.push((b, sim));
            }
        }
    }
    Ok(out)
}

/// The merge candidates of one page of guarded nodes after `after`; the last node scanned when
/// more remain. A pair is reported once: from its older node, or from the newer one when the
/// older node's own search does not find it.
pub fn candidates(txn: &dyn ReadTxn, after: Option<NodeRid>) -> Result<(Vec<Pair>, Option<NodeRid>), StoreError> {
    let page: Vec<Node> = txn
        .nodes_of_kinds(&GUARDED, &[], after, PAGE)?
        .iter()
        .map(|n| with_group_identities(txn, n))
        .collect::<Result<_, _>>()?;
    let more = page.len() as u32 == PAGE;
    let mut out = Vec::new();
    for a in page.iter().filter(|a| !a.is_self) {
        for (b, sim) in twins(txn, a)? {
            if b.rid < a.rid && twins(txn, &b)?.iter().any(|(x, _)| x.rid == a.rid) {
                continue;
            }
            let (x, y) = if a.rid < b.rid { (a.clone(), b) } else { (b, a.clone()) };
            out.push((x, y, sim));
        }
    }
    Ok((out, if more { page.last().map(|n| n.rid) } else { None }))
}

pub fn handle(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: ReviewInput = decode_input(input)?;
    let after = match input.cursor.as_deref() {
        None | Some("") => None,
        Some(c) => Some(NodeRid(
            c.parse()
                .map_err(|_| ApiError::invalid("cursor", "a cursor from an earlier review"))?,
        )),
    };
    let txn = ctx.store()?.read()?;
    let mut text = Text::new();
    let mut rules = Vec::new();
    if after.is_none() {
        let mut proposed: Vec<Memory> = txn.rules(None)?.into_iter().filter(|r| r.status == Status::Proposed).collect();
        proposed.sort_by(|a, b| a.recorded_at.cmp(&b.recorded_at).then_with(|| a.r#ref.cmp(&b.r#ref)));
        for r in &proposed {
            text.line("LIST", format!("- {} PROPOSED RULE {}", r.r#ref, for_render(&r.text)));
            rules.push(memory_to_wire(r, &*txn, None)?);
        }
    }
    let (pairs, next) = candidates(&*txn, after)?;
    let mut merges = Vec::new();
    for (a, b, sim) in &pairs {
        text.line(
            "LIST",
            format!(
                "- MERGE? {} {} ~ {} {} ({} {:.2})",
                a.r#ref,
                for_render(&a.name),
                b.r#ref,
                for_render(&b.name),
                a.kind,
                sim
            ),
        );
        merges.push(MergeCandidate {
            a: Some(node_to_wire(a)),
            b: Some(node_to_wire(b)),
            similarity: *sim,
        });
    }
    if let Some(n) = next {
        text.after(format!("MORE: review --cursor {}", n.0));
    }
    let total = (rules.len() + merges.len()) as u64;
    let mut o = Output::new(&ReviewOutput {
        rule_suggestions: rules,
        merge_candidates: merges,
        next_cursor: next.map(|n| n.0.to_string()),
    });
    // The total of a paged scan is unknown until its last page.
    o.total = next.is_none().then_some(total);
    o.text = Some(text.render());
    Ok(o)
}
