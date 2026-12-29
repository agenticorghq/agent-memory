//! The second half of `forget --purge`: what was said about the deleted memories goes too (ingestion §14).
//!
//! Without this the fact stays in the conversation it came from, where Recall quotes it, background learning finds it
//! again and `maintain relearn` has it read once more. So before the memories are deleted this looks for
//!
//! 1. the sentences that say the same ([`super::said`]), in the conversations that the memories came from and in others
//!    that share words with them. They are replaced by `[…]`, everything else in the conversation stays;
//! 2. memories that background learning made of such sentences. They go as well, and what else they said is kept in a
//!    memory of its own;
//! 3. memories that say the same but were saved on purpose, and those that only come close. They stay, and the answer
//!    names them, so that whoever asked can look at them and delete them too.
//!
//! The models read outside of the transaction, so a text that changed in between is left alone and counted as unread.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;
use std::time::Duration;

use crate::dispatch::Ctx;
use crate::error::ApiError;
use crate::forget_person::respan_as;
use crate::model::enums::Status;
use crate::pipeline::{distill, neighbors::Finder};
use crate::ports::{CuratorAction, IdSource};
use crate::read::lexical;
use crate::storage::*;

use super::said::{cut, Limits, Passage, Statements, GAP, MOST};

const LIMITS: Limits = Limits {
    sentences: 512,
    time: Duration::from_secs(8),
};
/// Messages and memories looked at for sharing words with one deleted sentence.
const MESSAGES: u32 = 64;
const MEMORIES: u32 = 24;

/// A message's text now, and without what is to go.
#[derive(Debug, Clone)]
pub(super) struct Edit {
    pub seq: u32,
    pub before: String,
    pub after: String,
}

/// A memory that background learning made of deleted sentences, and what else it says.
struct Copy {
    memory: Memory,
    rest: String,
}

/// What goes together with the deleted memories.
pub(super) struct Plan {
    pub statements: Arc<Statements>,
    messages: BTreeMap<EpisodeRid, Vec<Edit>>,
    copies: Vec<Copy>,
    /// Refs of the memories that stay although they say the same, or may.
    pub left: Vec<String>,
    pub unread: usize,
}

/// Made by background learning, not saved by anybody.
fn learned(m: &Memory) -> bool {
    m.created_by == distill::ACTOR || m.created_by.starts_with("pipeline:") || m.created_by.starts_with("extractor:")
}

/// What was read of the store for [`look`].
#[derive(Default)]
struct Material {
    /// By episode and `seq`: the text, and whether a deleted memory came from it.
    messages: BTreeMap<(EpisodeRid, u32), (String, bool)>,
    memories: Vec<(Memory, Option<String>)>,
}

impl Material {
    fn read(ctx: &Ctx, txn: &dyn ReadTxn, purged: &[Memory], statements: &Statements) -> Result<Self, ApiError> {
        let mut out = Self::default();
        let rids: Vec<MemRid> = purged.iter().map(|m| m.rid).collect();
        let mut cited = txn.evidence_of(&rids)?;
        cited.extend(txn.linked_messages_of(&rids)?);
        let cited: BTreeSet<(EpisodeRid, u32)> = cited.into_iter().map(|e| (e.episode, e.seq)).collect();
        for episode in cited.iter().map(|c| c.0).collect::<BTreeSet<_>>() {
            for m in txn.episode(episode)?.map(|e| e.1).unwrap_or_default() {
                let from_here = cited.contains(&(episode, m.seq));
                out.messages.insert((episode, m.seq), (m.text, from_here));
            }
        }
        let mut near = BTreeSet::new();
        let any = super::forget::any_status(ctx.now);
        for text in statements.texts() {
            let query = LexQuery {
                index: LexIndex::Memories,
                terms: lexical::query_terms(text).into_iter().map(|t| t.token).collect(),
                shape: LexShape::Ranked,
                exclude_rules: true,
            };
            for hit in txn.lexical_episodes(&query, &[], MESSAGES)? {
                out.messages.entry((hit.episode, hit.seq)).or_insert((hit.text, false));
            }
            let hits = lexical::search(txn, &any, text, MEMORIES, &ctx.engine.lexical_config())?.hits;
            near.extend(hits.into_iter().map(|h| h.0.rid));
        }
        if let Some(finder) = Finder::open(ctx.engine, ctx.agent()?, txn, ctx.now)? {
            for m in purged.iter().take(MOST) {
                near.extend(finder.nearest(m)?.into_iter().flatten().map(|n| n.rid));
            }
        }
        for episode in out.messages.keys().map(|k| k.0).collect::<BTreeSet<_>>() {
            near.extend(txn.evidence_in(episode)?.into_iter().map(|e| e.memory));
        }
        rids.iter().for_each(|rid| {
            near.remove(rid);
        });
        let near: Vec<MemRid> = near.into_iter().collect();
        let mut details: BTreeMap<MemRid, String> = txn.details(&near)?.into_iter().collect();
        for m in txn.memories(&near)?.into_iter().filter(|m| !m.is_rule()) {
            let detail = details.remove(&m.rid);
            out.memories.push((m, detail));
        }
        Ok(out)
    }
}

/// The sentences of the memories that are to be deleted.
pub(super) fn statements(txn: &dyn ReadTxn, purged: &[Memory]) -> Result<Statements, ApiError> {
    let details = txn.details(&purged.iter().map(|m| m.rid).collect::<Vec<_>>())?;
    let texts = purged.iter().map(|m| m.text.as_str());
    Ok(Statements::of(texts.chain(details.iter().map(|d| d.1.as_str()))))
}

/// Looks for everything that says the same as the memories that are to be deleted. Changes nothing.
pub(super) fn look(ctx: &Ctx, purged: &[Memory], statements: Arc<Statements>) -> Result<Plan, ApiError> {
    let material = Material::read(ctx, &*ctx.store()?.read()?, purged, &statements)?;
    let mut passages: Vec<Passage> = vec![];
    for (text, cited) in material.messages.values() {
        passages.push(Passage { text, cited: *cited });
    }
    for (m, detail) in &material.memories {
        for text in [Some(&m.text), detail.as_ref()].into_iter().flatten() {
            passages.push(Passage { text, cited: true });
        }
    }
    let found = statements.find(ctx.engine, &passages, LIMITS);
    let mut parts = found.parts.into_iter().zip(found.close);
    let mut messages: BTreeMap<EpisodeRid, Vec<Edit>> = BTreeMap::new();
    for ((episode, seq), (text, _)) in &material.messages {
        let (gone, _) = parts.next().unwrap_or_default();
        if !gone.is_empty() {
            messages.entry(*episode).or_default().push(Edit {
                seq: *seq,
                before: text.clone(),
                after: cut(text, &gone, GAP),
            });
        }
    }
    let (mut copies, mut left) = (vec![], vec![]);
    for (memory, detail) in &material.memories {
        let (gone, mut close) = parts.next().unwrap_or_default();
        let mut says_it = !gone.is_empty();
        if detail.is_some() {
            let (in_detail, detail_close) = parts.next().unwrap_or_default();
            says_it |= !in_detail.is_empty();
            close |= detail_close;
        }
        if !says_it && !close {
            continue;
        }
        if says_it && learned(memory) && ctx.grant.trust.may_supersede(memory.trust) {
            let rest = cut(&memory.text, &gone, " ").split_whitespace().collect::<Vec<_>>().join(" ");
            let rest = if rest.contains(char::is_alphanumeric) {
                rest
            } else {
                String::new()
            };
            let memory = memory.clone();
            copies.push(Copy { memory, rest });
        } else if memory.status != Status::Retired {
            left.push(memory.r#ref.clone());
        }
    }
    Ok(Plan {
        statements,
        messages,
        copies,
        left,
        unread: found.unread,
    })
}

impl Plan {
    /// Takes the sentences out of the conversations. Returns how many messages changed.
    pub fn erase(&self, txn: &mut dyn WriteTxn) -> Result<usize, ApiError> {
        let mut changed = 0;
        for (episode, edits) in &self.messages {
            changed += erase(txn, *episode, edits)?;
        }
        Ok(changed)
    }

    /// The learned memories that are to be deleted as well. What else they said is kept in new ones.
    pub fn copies(
        &self,
        txn: &mut dyn WriteTxn,
        purged: &HashSet<MemRid>,
        ids: &Arc<dyn IdSource>,
        now: Millis,
    ) -> Result<Vec<Memory>, ApiError> {
        let mut out = vec![];
        for copy in &self.copies {
            let rid = copy.memory.rid;
            let Some(m) = txn
                .memories(&[rid])?
                .pop()
                .filter(|m| m.text == copy.memory.text && !purged.contains(&rid))
            else {
                continue;
            };
            if !copy.rest.is_empty() && m.status == Status::Active {
                keep_rest(txn, &m, &copy.rest, ids, now)?;
            }
            out.push(m);
        }
        Ok(out)
    }
}

/// Stores the rest of a learned memory: from the same turns, and it holds for the same time.
fn keep_rest(txn: &mut dyn WriteTxn, m: &Memory, rest: &str, ids: &Arc<dyn IdSource>, now: Millis) -> Result<(), ApiError> {
    let by = super::reconcile::Author {
        name: &m.created_by,
        session: m.session.as_deref(),
    };
    let action = CuratorAction::said(rest, m.valid_from);
    let new = super::reconcile::apply_observation_actions(txn, "", &[action], ids, now, by)?.created;
    let mut from: BTreeMap<EpisodeRid, Vec<u32>> = BTreeMap::new();
    for e in txn.evidence_of(&[m.rid])? {
        from.entry(e.episode).or_default().push(e.seq);
    }
    for rid in new {
        for (episode, seqs) in &from {
            txn.put_evidence(rid, *episode, seqs)?;
        }
        if m.valid_to.is_some() {
            txn.update_memories(&[MemoryChange {
                rid,
                valid_to: Some(m.valid_to),
                ..Default::default()
            }])?;
        }
    }
    Ok(())
}

/// Replaces the texts of an episode's messages that are still as they were read.
pub(super) fn erase(txn: &mut dyn WriteTxn, episode: EpisodeRid, edits: &[Edit]) -> Result<usize, ApiError> {
    let Some((_, now)) = txn.episode(episode)? else { return Ok(0) };
    let rows: BTreeMap<u32, u64> = txn.message_rows(episode)?.into_iter().collect();
    let mut changed = 0;
    for e in edits.iter().filter(|e| now.iter().any(|m| m.seq == e.seq && m.text == e.before)) {
        let Some(&rid) = rows.get(&e.seq) else { continue };
        txn.rewrite_texts(&[TextRewrite {
            kind: TextKind::Message,
            rid,
            key: String::new(),
            text: e.after.clone(),
            extra: None,
        }])?;
        respan_as(txn, SpanTarget::Message, rid, &e.after, |node| node, None)?;
        changed += 1;
    }
    Ok(changed)
}
