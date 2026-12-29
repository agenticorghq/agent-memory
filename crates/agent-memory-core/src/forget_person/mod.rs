//! Forgetting a person: pseudonymisation (P1b B7; ingestion §14.1, interfaces §8.6). The request
//! resolves the person, allocates the placeholder and queues one resumable job per store; the job
//! (`job.rs`) runs one short step per round, its progress in the `forget_log` row's checkpoint:
//! re-point, rewrite through spans, the residual pass, the final pass with the erasure of the
//! node, physical cleanup, completion. The request's own transaction is a dry run's whole effect
//! when `dry_run` is set.

mod job;
pub(crate) use job::respan_as;
mod request;

use std::collections::BTreeSet;

pub use job::run_round;
pub use request::request;

use crate::storage::*;
use crate::text::{find_spans, fold};

/// Merges retain the original identifiers on source rows. Follow the entire group
/// while the request is live. Merge and unmerge reject fenced members until erasure.
struct PersonGroup {
    rids: Vec<NodeRid>,
    forms: Vec<String>,
    identities: Vec<String>,
    aliases: u32,
}

impl PersonGroup {
    fn load(txn: &dyn ReadTxn, root: NodeRid) -> Result<Self, crate::error::ApiError> {
        let mut rids = txn.merged_members(root)?;
        rids.push(root);
        let nodes = txn.nodes(&rids)?;
        if nodes.len() != rids.len() || nodes.iter().any(|n| n.is_self) {
            return Err(crate::error::ApiError::conflict("the person group changed before erasure"));
        }
        let mut forms = BTreeSet::new();
        let mut identities = BTreeSet::new();
        let mut aliases = 0u32;
        for node in nodes {
            forms.extend(forms_of(&node));
            forms.insert(node.id.hyphenated());
            identities.extend(node.identities);
            aliases = aliases.saturating_add(node.aliases.len() as u32);
        }
        Ok(Self {
            rids,
            forms: forms.into_iter().collect(),
            identities: identities.into_iter().collect(),
            aliases,
        })
    }
}

/// Rows per step.
pub const BATCH: u32 = 500;

/// `Person A (forgotten)`: the label of the `n`-th placeholder of a store (A..Z, AA, AB, ...).
pub fn label_of(n: u64) -> String {
    let mut n = n;
    let mut letters = String::new();
    loop {
        letters.insert(0, (b'A' + (n % 26) as u8) as char);
        if n < 26 {
            break;
        }
        n = n / 26 - 1;
    }
    format!("Person {letters} (forgotten)")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Repoint = 1,
    Spans = 2,
    Residual = 3,
    Erase = 4,
    Cleanup = 5,
}

/// The job's progress: never a name, alias or identity, only row ids.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkpoint {
    pub step: Step,
    pub node: u64,
    pub placeholder: u64,
    /// The residual pass's text kind and the last row id it finished.
    pub kind: u8,
    pub cursor: u64,
}

impl Checkpoint {
    pub fn render(&self) -> String {
        format!(
            "step={};node={};ph={};kind={};cursor={}",
            self.step as u8, self.node, self.placeholder, self.kind, self.cursor
        )
    }

    pub fn parse(s: &str) -> Option<Checkpoint> {
        let get = |k: &str| -> Option<u64> {
            s.split(';')
                .find_map(|p| p.strip_prefix(k).and_then(|r| r.strip_prefix('=')))
                .and_then(|v| v.parse().ok())
        };
        Some(Checkpoint {
            step: match get("step")? {
                1 => Step::Repoint,
                2 => Step::Spans,
                3 => Step::Residual,
                4 => Step::Erase,
                5 => Step::Cleanup,
                _ => return None,
            },
            node: get("node")?,
            placeholder: get("ph")?,
            kind: get("kind")? as u8,
            cursor: get("cursor")?,
        })
    }
}

/// What a forget changed, as `forget_log.counts` and `PersonForgotten`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub memories: u32,
    pub details: u32,
    pub messages: u32,
    pub spans: u32,
    pub residual: u32,
    pub identities: u32,
    pub aliases: u32,
    pub reembedded: u32,
    pub backups_deleted: u32,
}

const KEYS: [&str; 9] = [
    "memories",
    "details",
    "messages",
    "spans",
    "residual",
    "identities",
    "aliases",
    "reembedded",
    "backups_deleted",
];

impl Counts {
    fn fields(&mut self) -> [&mut u32; 9] {
        [
            &mut self.memories,
            &mut self.details,
            &mut self.messages,
            &mut self.spans,
            &mut self.residual,
            &mut self.identities,
            &mut self.aliases,
            &mut self.reembedded,
            &mut self.backups_deleted,
        ]
    }

    pub fn to_json(mut self) -> String {
        let vals: Vec<u32> = self.fields().into_iter().map(|f| *f).collect();
        let parts: Vec<String> = KEYS.iter().zip(vals).map(|(k, v)| format!("\"{k}\":{v}")).collect();
        format!("{{{}}}", parts.join(","))
    }

    pub fn from_json(s: &str) -> Counts {
        let mut c = Counts::default();
        for (k, f) in KEYS.iter().zip(c.fields()) {
            if let Some(i) = s.find(&format!("\"{k}\":")) {
                let rest = &s[i + k.len() + 3..];
                let end = rest.find([',', '}']).unwrap_or(rest.len());
                *f = rest[..end].trim().parse().unwrap_or(0);
            }
        }
        c
    }
}

/// The surface forms of a person, in memory only: the name, every alias, the handle part of each
/// identity (`github:alice` gives `alice`), and the ref used for direct attribution.
pub fn forms_of(n: &Node) -> Vec<String> {
    let mut all: Vec<String> = vec![n.name.clone()];
    all.push(n.r#ref.clone());
    all.extend(n.aliases.iter().cloned());
    for i in &n.identities {
        all.push(i.clone());
        if let Some((_, id)) = i.split_once(':') {
            all.push(id.to_string());
            if let Some((_, tail)) = id.rsplit_once('/') {
                if tail.len() >= 3 && tail.chars().any(char::is_alphabetic) {
                    all.push(tail.to_string());
                }
            }
        }
    }
    let mut seen: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for f in all {
        let folded = fold(&f);
        if !folded.is_empty() && !seen.contains(&folded) {
            seen.push(folded);
            out.push(f);
        }
    }
    out
}

/// Keep the source association after episode retention removes the message and its citation.
fn mark_message_memories(
    txn: &mut dyn WriteTxn,
    placeholder: NodeRid,
    authors: &[NodeRid],
    message_rows: &[u64],
    at: Millis,
) -> Result<(), StoreError> {
    let mut pending = txn.memories_from_messages(authors, message_rows)?;
    let mut lineage: BTreeSet<MemRid> = pending.iter().copied().collect();
    while !pending.is_empty() {
        pending = txn
            .links(&pending, Direction::In, Some(&[LinkType::DerivedFrom]), u32::MAX)?
            .into_iter()
            .map(|l| l.from)
            .filter(|r| lineage.insert(*r))
            .collect();
    }
    let memories: Vec<MemRid> = lineage.into_iter().collect();
    let mentions: Vec<Mention> = memories
        .iter()
        .map(|&memory| Mention {
            node: placeholder,
            memory,
            role: agent_memory_proto::v1::MentionRole::Source as i32,
            at,
        })
        .collect();
    txn.put_mentions(&mentions)?;
    txn.invalidate_assertion_history(&memories)
}

/// The folded forms the stores scan with.
pub fn scan_forms(forms: &[String]) -> Vec<String> {
    forms.iter().map(|f| fold(f)).collect()
}

/// `text` with every whole-word occurrence of a form replaced by `label`; `None` when none occurs.
pub fn redact_forms(text: &str, forms: &[String], label: &str) -> Option<String> {
    let refs: Vec<&str> = forms.iter().map(String::as_str).collect();
    let spans = find_spans(text, &refs);
    if spans.is_empty() {
        return None;
    }
    let mut out = text.to_string();
    for (start, len) in spans.into_iter().rev() {
        out.replace_range(start as usize..(start + len) as usize, label);
    }
    Some(out)
}

/// The job of one `forget_log` row: `f:<seq>`, run again for each step.
pub(crate) fn forget_job(seq: u64, now: Millis) -> NewJob {
    NewJob {
        kind: JobKind::ForgetPerson,
        target: format!("f:{seq}"),
        priority: 100,
        next_attempt_at: now,
    }
}
