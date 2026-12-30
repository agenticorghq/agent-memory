//! The second half of `forget --purge`: what was said about the deleted memories goes too (ingestion §14.2).
//!
//! Without this the fact stays in the conversation it came from, where Recall quotes it, background learning finds it
//! again and `maintain relearn` has it read once more. So before the memories are deleted this looks for
//!
//! 1. the sentences that say the same ([`super::said`]), in the conversations that the memories came from and in others
//!    that share words with them. They are replaced by `[…]`, everything else in the conversation stays;
//! 2. memories that background learning made of such sentences. They go as well, or only the sentence when they say more;
//! 3. memories that say the same but were saved on purpose, that replaced a deleted one, or that only come close. They stay,
//!    with the sentence they were made of, and the answer names them, so that whoever asked can look at them. So does what
//!    another person said: "I prefer tea" is a fact about each who says it.
//!
//! What goes in other words can be another fact by mistake, so the answer quotes it. The models read outside of the
//! transaction. What was stored meanwhile is searched for the same words inside it ([`Plan::catch_up`]).

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Range;
use std::time::{Duration, Instant};

use crate::dispatch::Ctx;
use crate::error::ApiError;
use crate::forget_person::respan_as;
use crate::model::enums::{RetiredReason, Status, Trust};
use crate::model::graph::{Direction, LinkType};
use crate::model::identity::CoreStatus;
use crate::model::memory::PINNED_TAG;
use crate::pipeline::{distill, jobs, listen::parts, neighbors::Finder};
use crate::read::{lexical, said_by::SaidBy};
use crate::sanitize::for_render;
use crate::storage::*;

use super::quoted::{quoted_in_answer, LEARNED, LEARNED_TOO};
use super::said::{cut, words, Hit, Limits, Models, Passage, Statements, FEW_WORDS, GAP, MOST, SAME, SURE};
use super::speaker::{self, differ, learned, Speaker};

/// What the models may read for one call, and how long all of the search may take.
const SENTENCES: usize = 512;
const TIME: Duration = Duration::from_secs(8);
/// The same for what was stored meanwhile, inside the transaction.
const CATCH_UP: Duration = Duration::from_millis(500);
/// Messages and memories looked at for sharing words with one deleted sentence, and messages for having all of them in a
/// row.
const MESSAGES: u32 = 64;
const MEMORIES: u32 = 24;
const SAME_WORDS: u32 = 1024;

type MessageKey = (EpisodeRid, u32);

/// A message's text now, and without what is to go.
#[derive(Debug, Clone)]
pub(super) struct Edit {
    pub seq: u32,
    pub before: String,
    pub after: String,
    /// The places in `before` that are not in `after`.
    pub gone: Vec<Range<usize>>,
}

impl Edit {
    pub fn new(seq: u32, before: &str, gone: Vec<Range<usize>>) -> Edit {
        Edit {
            seq,
            before: before.into(),
            after: cut(before, &gone, GAP),
            gone,
        }
    }
}

/// A sentence that goes although it is not the same words, or that goes with a memory. It can be another fact.
#[derive(Debug, Clone, Default)]
pub(super) struct Quote {
    said: String,
    speaker: Option<Speaker>,
    /// Who said it, when, and in which episode.
    by: Option<String>,
    /// Background learning had made a memory of it.
    memory: bool,
    /// It only means something next to another sentence.
    leans: bool,
}

impl Quote {
    /// Where it stands, without its words.
    pub fn place(&self) -> String {
        match (&self.by, self.memory) {
            (Some(by), true) => format!("{by}{LEARNED_TOO}"),
            (Some(by), false) => by.clone(),
            (None, _) => LEARNED.into(),
        }
    }
}

impl std::fmt::Display for Quote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.place(), for_render(&self.said))
    }
}

/// A memory that background learning made of deleted sentences, and what else it says.
#[derive(Clone)]
struct Copy {
    memory: Memory,
    rest: String,
    detail: Option<String>,
}

/// What goes together with the deleted memories.
#[derive(Clone, Default)]
pub(super) struct Plan {
    messages: BTreeMap<EpisodeRid, Vec<Edit>>,
    copies: Vec<Copy>,
    /// In a dry run, every memory that would be deleted, with its words.
    pub going: Vec<String>,
    /// Refs of the memories that stay although they say the same, or may.
    pub left: Vec<String>,
    /// All that goes and is not in the deleted words.
    pub quotes: Vec<Quote>,
    /// The same words or the same in other words, said by another person than the deleted ones. They stay.
    pub theirs: Vec<Quote>,
    /// Sentences of conversations that come close and stay, the closest first.
    pub close: Vec<Quote>,
    /// Messages that say it and stay, because the writer may not change what somebody more trusted said.
    pub trusted: usize,
    pub unread: usize,
    /// Messages and memories rewritten.
    pub taken_out: (usize, usize),
    /// What [`look`] saw of the store.
    episodes: BTreeSet<EpisodeRid>,
    seen: (HashSet<MessageKey>, HashSet<MemRid>),
}

/// Which learned memories and messages a delete may take along.
struct May {
    trust: Trust,
    identity: HashSet<MemRid>,
}

impl May {
    fn read(txn: &dyn ReadTxn, trust: Trust) -> Result<May, ApiError> {
        let core = txn.core_memories(&[CoreStatus::Candidate, CoreStatus::Probation, CoreStatus::Active])?;
        let identity = core.into_iter().map(|c| c.memory).collect();
        Ok(May { trust, identity })
    }

    /// Made by background learning and not kept by anybody since.
    fn delete(&self, txn: &dyn ReadTxn, m: &Memory) -> Result<bool, ApiError> {
        let kept = self.identity.contains(&m.rid) || m.tags.iter().any(|t| t == PINNED_TAG);
        Ok(!kept && !m.is_rule() && self.trust.may_supersede(m.trust) && learned(txn, m)?)
    }
}

/// A message that may say it.
struct Message {
    text: String,
    by: Option<Speaker>,
    /// A deleted memory came from it.
    cited: bool,
}

struct Near {
    memory: Memory,
    by: Option<Speaker>,
    detail: Option<String>,
    /// A deleted memory came from the same message.
    cited: bool,
    /// It replaced a deleted memory, was replaced by one or is in conflict with one: another value for the same thing.
    other_value: bool,
}

/// What was read of the store for [`look`].
#[derive(Default)]
struct Material {
    messages: BTreeMap<MessageKey, Message>,
    memories: Vec<Near>,
    /// Sentences that the time was too short for.
    unread: usize,
}

/// Which person's words the messages of a conversation have.
fn speakers(txn: &dyn ReadTxn, episode: EpisodeRid, messages: &[EpisodeMessage], deleted: &Statements) -> Result<Speakers, ApiError> {
    if !deleted.spoken() {
        return Ok(Speakers::new());
    }
    speaker::of_messages(txn, &distill::voices(txn, episode, messages)?, messages, Some(deleted))
}

type Speakers = HashMap<u32, Speaker>;

/// Who said a message, when, and in which episode.
fn source(txn: &dyn ReadTxn, episode: &Episode, message: &EpisodeMessage) -> Result<String, ApiError> {
    let voices = distill::voices(txn, episode.rid, std::slice::from_ref(message))?;
    let who = voices.get(&message.seq).map_or(&message.role, |v| &v.name);
    let day = agent_memory_proto::time::format_day(episode.occurred_at);
    Ok(format!("{}, {day}, {}", for_render(who), episode.r#ref))
}

fn query(text: &str) -> LexQuery {
    LexQuery {
        index: LexIndex::Memories,
        terms: lexical::query_terms(text).into_iter().map(|t| t.token).collect(),
        shape: LexShape::Ranked,
        exclude_rules: true,
    }
}

/// The messages that share the most words with a sentence, and those further down that have all of them in a row.
fn messages_like(txn: &dyn ReadTxn, text: &str, unread: &mut usize) -> Result<Vec<EpisodeHit>, ApiError> {
    let mut hits = txn.lexical_episodes(&query(text), &[], MESSAGES)?;
    if hits.len() == MESSAGES as usize {
        let one = Statements::of([text]);
        let more = txn.lexical_episodes(&query(text), &[], SAME_WORDS)?;
        // Those with all of the words are ranked high. When the last ones still have them, there can be others.
        let has = |h: &EpisodeHit| !one.same_words(&h.text, None).is_empty();
        *unread += usize::from(more.len() == SAME_WORDS as usize && more.iter().rev().take(MESSAGES as usize).any(has));
        hits.extend(more.into_iter().skip(MESSAGES as usize).filter(has));
    }
    Ok(hits)
}

impl Material {
    fn read(ctx: &Ctx, txn: &dyn ReadTxn, purged: &[Memory], statements: &Statements, until: Instant) -> Result<Self, ApiError> {
        let mut out = Self::default();
        let rids: Vec<MemRid> = purged.iter().map(|m| m.rid).collect();
        let mut cited = txn.evidence_of(&rids)?;
        cited.extend(txn.linked_messages_of(&rids)?);
        let cited: BTreeSet<MessageKey> = cited.into_iter().map(|e| (e.episode, e.seq)).collect();
        for episode in cited.iter().map(|c| c.0).collect::<BTreeSet<_>>() {
            for m in txn.episode(episode)?.map(|e| e.1).unwrap_or_default() {
                let cited = cited.contains(&(episode, m.seq));
                out.messages.insert(
                    (episode, m.seq),
                    Message {
                        text: m.text,
                        by: None,
                        cited,
                    },
                );
            }
        }
        let mut near = BTreeSet::new();
        let any = super::forget::any_status(ctx.now);
        for (i, text) in statements.texts().enumerate() {
            if Instant::now() >= until {
                out.unread += statements.texts().count() - i;
                break;
            }
            for hit in messages_like(txn, text, &mut out.unread)? {
                let message = Message {
                    text: hit.text,
                    by: None,
                    cited: false,
                };
                out.messages.entry((hit.episode, hit.seq)).or_insert(message);
            }
            let hits = lexical::search(txn, &any, text, MEMORIES, &ctx.engine.lexical_config())?.hits;
            near.extend(hits.into_iter().map(|h| h.0.rid));
        }
        if let Some(finder) = Finder::open(ctx.engine, ctx.agent()?, txn, ctx.now)? {
            for m in purged.iter().take(MOST).take_while(|_| Instant::now() < until) {
                near.extend(finder.nearest(m)?.into_iter().flatten().map(|n| n.rid));
            }
        }
        let mut same_message = HashSet::new();
        for episode in out.messages.keys().map(|k| k.0).collect::<BTreeSet<_>>() {
            let messages = match statements.spoken() {
                true => txn.episode(episode)?.map(|e| e.1).unwrap_or_default(),
                false => vec![],
            };
            for (seq, by) in speakers(txn, episode, &messages, statements)? {
                out.messages.entry((episode, seq)).and_modify(|m| m.by = Some(by));
            }
            for e in txn.evidence_in(episode)? {
                near.insert(e.memory);
                if cited.contains(&(e.episode, e.seq)) {
                    same_message.insert(e.memory);
                }
            }
        }
        // Nothing finds a merged memory by its words. It is reached from the one that says the same, which can
        // itself have been merged into another, and the other way round when the merged one is deleted.
        let mut reached: BTreeSet<MemRid> = near.iter().chain(&rids).copied().collect();
        let mut open: Vec<MemRid> = reached.iter().copied().collect();
        while !open.is_empty() {
            let merged = txn.links(&open, Direction::Both, Some(&[LinkType::SameEvent]), u32::MAX)?;
            open = merged
                .into_iter()
                .flat_map(|l| [l.from, l.to])
                .filter(|rid| reached.insert(*rid))
                .collect();
            near.extend(&open);
        }
        rids.iter().for_each(|rid| {
            near.remove(rid);
        });
        let types = [LinkType::Supersedes, LinkType::Contradicts];
        let mut links = txn.links(&rids, Direction::Both, Some(&types), u32::MAX)?;
        // A wish that was told again ended the older one, and says the same.
        let same = txn.links(&rids, Direction::Both, Some(&[LinkType::SameEvent]), u32::MAX)?;
        links.retain(|l| !same.iter().any(|s| (s.from, s.to) == (l.to, l.from)));
        let mut others: HashSet<MemRid> = links.iter().flat_map(|l| [l.from, l.to]).collect();
        others.extend(purged.iter().filter_map(|m| m.supersedes));
        let near: Vec<MemRid> = near.into_iter().collect();
        let mut details: BTreeMap<MemRid, String> = txn.details(&near)?.into_iter().collect();
        let near = txn.memories(&near)?;
        let mut by = match statements.spoken() {
            true => speaker::of_memories(txn, &near, Some(statements))?,
            false => HashMap::new(),
        };
        for memory in near.into_iter().filter(|m| !m.is_rule()) {
            let other_value = others.contains(&memory.rid) || memory.supersedes.is_some_and(|s| rids.contains(&s));
            out.memories.push(Near {
                detail: details.remove(&memory.rid),
                by: by.remove(&memory.rid),
                cited: same_message.contains(&memory.rid),
                other_value,
                memory,
            });
        }
        Ok(out)
    }
}

/// The sentences of the memories that are to be deleted.
pub(super) fn statements(txn: &dyn ReadTxn, purged: &[Memory]) -> Result<Statements, ApiError> {
    let rids: Vec<MemRid> = purged.iter().map(|m| m.rid).collect();
    let mut details: HashMap<MemRid, String> = txn.details(&rids)?.into_iter().collect();
    let mut by = speaker::of_memories(txn, purged, None)?;
    let texts = purged.iter().map(|m| {
        let text = match details.remove(&m.rid) {
            Some(detail) => format!("{}\n{detail}", m.text),
            None => m.text.clone(),
        };
        (text, by.remove(&m.rid))
    });
    Ok(Statements::said_by(texts))
}

fn overlap(a: &Range<usize>, b: &Range<usize>) -> bool {
    a.start < b.end && b.start < a.end
}

fn places(hits: &[Hit]) -> Vec<Range<usize>> {
    hits.iter().map(|h| h.part.clone()).collect()
}

fn copy(memory: &Memory, hits: &[Hit], detail: Option<&(&str, Vec<Hit>)>) -> Copy {
    let rest = cut(&memory.text, &places(hits), " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let hit = |part: &Range<usize>| hits.iter().any(|h| h.part.start < part.end && part.start < h.part.end);
    // "Noted:", left of a sentence, is no memory. A sentence of its own is one, however short.
    let says_more = words(&rest).len() >= FEW_WORDS || parts(&memory.text).iter().any(|part| !hit(part));
    // The triple of an extractor would go on saying what the text no longer does.
    let triple = memory.triple.is_some() || memory.subject_rid.is_some() || memory.object_rid.is_some();
    let stays = hits.is_empty() || says_more && !triple;
    Copy {
        memory: memory.clone(),
        rest: if stays { rest } else { String::new() },
        // Background learning gives no memory a detail today, so none is lost with a text that says nothing else.
        detail: detail.filter(|d| !d.1.is_empty()).map(|(text, hits)| cut(text, &places(hits), GAP)),
    }
}

/// Whether `m` still stands for what it says: a memory that was merged into one that says the same does.
fn still_says(m: &Memory) -> bool {
    m.status != Status::Retired || m.retired_reason == Some(RetiredReason::Merged)
}

/// Looks for everything that says the same as the memories that are to be deleted. Changes nothing.
pub(super) fn look(ctx: &Ctx, purged: &[Memory], statements: &Statements) -> Result<Plan, ApiError> {
    let until = Instant::now() + TIME;
    let store = ctx.store()?;
    let material = Material::read(ctx, &*store.read()?, purged, statements, until)?;
    let mut passages: Vec<Passage> = vec![];
    for ((episode, _), m) in &material.messages {
        passages.push(Passage {
            text: &m.text,
            talk: episode.0 as usize,
            cited: m.cited,
            by: m.by.as_ref(),
        });
    }
    // Rows of memories and of episodes are counted apart.
    let talk = |m: &Memory| usize::MAX - m.rid.0 as usize;
    for near in &material.memories {
        for text in [Some(&near.memory.text), near.detail.as_ref()].into_iter().flatten() {
            passages.push(Passage {
                text,
                talk: talk(&near.memory),
                cited: near.cited,
                by: near.by.as_ref(),
            });
        }
    }
    let sentences = SENTENCES;
    let found = statements.find(Models::of(ctx.engine), &passages, Limits { sentences, until });
    let mut plan = Plan {
        unread: found.unread + material.unread,
        ..Default::default()
    };
    let mut hits = found.hits.into_iter().zip(found.close).zip(found.theirs);
    let in_messages: Vec<_> = hits.by_ref().take(material.messages.len()).collect();

    let txn = store.read()?;
    let may = May::read(&*txn, ctx.grant.trust)?;
    // What a memory that stays says is not taken out of the conversation either, unless in the deleted words.
    let mut stays: HashMap<Vec<String>, Vec<Option<&Speaker>>> = HashMap::new();
    for near in &material.memories {
        let m = &near.memory;
        let sure = |h: &Hit| h.word_for_word() || h.odds >= SURE && !near.other_value;
        let current = still_says(m);
        let by = format!("{}, {}", near.by.as_ref().map_or("", |by| &by.name), m.r#ref);
        let ((gist, gist_close), theirs) = hits.next().unwrap_or_default();
        let mut close = !gist_close.is_empty();
        plan.theirs(&m.text, theirs.into_iter().filter(|_| current), &by);
        let (gist, mut unsure): (Vec<Hit>, Vec<Hit>) = gist.into_iter().partition(sure);
        let mut detail = None;
        if let Some(text) = &near.detail {
            let ((hits, detail_close), theirs) = hits.next().unwrap_or_default();
            plan.theirs(text, theirs.into_iter().filter(|_| current), &by);
            let (hits, detail_unsure): (Vec<Hit>, Vec<Hit>) = hits.into_iter().partition(sure);
            close |= !detail_close.is_empty();
            unsure.extend(detail_unsure);
            detail = Some((text.as_str(), hits));
        }
        let says_it = !gist.is_empty() || detail.as_ref().is_some_and(|d| !d.1.is_empty());
        let mut rest = m.text.clone();
        if says_it && may.delete(&*txn, m)? {
            plan.quote(&m.text, &gist, None, near.by.as_ref());
            detail
                .iter()
                .for_each(|(text, hits)| plan.quote(text, hits, None, near.by.as_ref()));
            let copy = copy(m, &gist, detail.as_ref());
            rest = copy.rest.clone();
            plan.delete(copy, &gist);
        }
        if current && !rest.is_empty() {
            for part in parts(&rest) {
                stays.entry(words(&rest[part])).or_default().push(near.by.as_ref());
            }
            let goes = plan.copies.last().is_some_and(|c| c.memory.rid == m.rid);
            if !unsure.is_empty() || !goes && (close || says_it) {
                plan.left.push(m.r#ref.clone());
            }
        }
    }
    let mut episodes: HashMap<EpisodeRid, Option<(Episode, Vec<EpisodeMessage>)>> = HashMap::new();
    let mut close: Vec<(f32, Quote)> = vec![];
    // In the answer of an earlier dry run a sentence is only a copy: it goes if the sentence itself does. That is only known
    // of one that was found somewhere else, too.
    let answers: Vec<_> = material.messages.values().map(|m| quoted_in_answer(&m.text)).collect();
    let mut elsewhere: HashSet<Vec<String>> = stays.keys().cloned().collect();
    elsewhere.extend(plan.quotes.iter().map(|q| words(&q.said)));
    for ((m, ((hits, near), theirs)), quoted) in material.messages.values().zip(&in_messages).zip(&answers) {
        let found = hits.iter().chain(near).map(|h| &h.part).chain(theirs);
        let own = found.filter(|part| !quoted.iter().any(|q| overlap(q, part)));
        elsewhere.extend(own.map(|part| words(&m.text[part.clone()])));
    }
    let mut going: HashSet<Vec<String>> = plan.quotes.iter().map(|q| words(&q.said)).collect();
    let mut trusted: HashSet<MessageKey> = HashSet::new();
    for ((&(episode, seq), m), (((mut hits, mut near), mut theirs), quoted)) in
        material.messages.iter().zip(in_messages.into_iter().zip(&answers))
    {
        let kept = |h: &Hit| {
            let same = stays.get(&words(&m.text[h.part.clone()]));
            same.is_some_and(|by| by.iter().any(|by| !differ(*by, m.by.as_ref())))
        };
        hits.retain(|h| h.odds >= SAME && (h.word_for_word() || !kept(h)));
        // The memory that keeps such a sentence is named already, and so is the person who said it.
        near.retain(|h| !kept(h) && !theirs.contains(&h.part));
        let copy = |part: &Range<usize>| {
            let mut inside = quoted.iter().filter(|q| overlap(q, part)).peekable();
            inside.peek().is_some() && inside.all(|q| elsewhere.contains(&words(&m.text[q.clone()])))
        };
        hits.retain(|h| h.word_for_word() || !copy(&h.part));
        near.retain(|h| !copy(&h.part));
        theirs.retain(|part| !copy(part));
        if hits.is_empty() && theirs.is_empty() && near.is_empty() {
            continue;
        }
        if let Entry::Vacant(e) = episodes.entry(episode) {
            e.insert(txn.episode(episode)?);
        }
        let Some((e, all)) = &episodes[&episode] else { continue };
        let Some(row) = all.iter().find(|m| m.seq == seq) else { continue };
        let by = source(&*txn, e, row)?;
        plan.theirs(&m.text, theirs, &by);
        close.extend(near.into_iter().map(|h| {
            let quote = Quote {
                said: m.text[h.part].into(),
                by: Some(by.clone()),
                ..Default::default()
            };
            (h.odds, quote)
        }));
        if hits.is_empty() {
            continue;
        }
        going.extend(hits.iter().map(|h| words(&m.text[h.part.clone()])));
        if !m.cited && !may.trust.may_supersede(row.source) {
            trusted.insert((episode, seq));
            continue;
        }
        plan.quote(&m.text, &hits, Some(by), m.by.as_ref());
        plan.messages
            .entry(episode)
            .or_default()
            .push(Edit::new(seq, &m.text, places(&hits)));
    }
    close.sort_by(|a, b| b.0.total_cmp(&a.0));
    plan.close = close.into_iter().map(|c| c.1).collect();
    plan.episodes = material.messages.keys().map(|k| k.0).collect();
    // Now the copies, except where the writer may not change the message.
    for ((&(episode, seq), m), quoted) in material.messages.iter().zip(answers) {
        let gone: Vec<_> = quoted.into_iter().filter(|q| going.contains(&words(&m.text[q.clone()]))).collect();
        if gone.is_empty() || trusted.contains(&(episode, seq)) {
            continue;
        }
        let row = txn.episode(episode)?.and_then(|(_, all)| all.into_iter().find(|m| m.seq == seq));
        let Some(row) = row else { continue };
        if !m.cited && !may.trust.may_supersede(row.source) {
            trusted.insert((episode, seq));
            continue;
        }
        plan.take_out(episode, seq, &m.text, gone);
    }
    plan.trusted = trusted.len();
    plan.seen.0 = material.messages.into_keys().collect();
    plan.seen.1 = material.memories.iter().map(|n| n.memory.rid).collect();
    plan.seen.1.extend(purged.iter().map(|m| m.rid));
    Ok(plan)
}

impl Plan {
    /// Takes more places out of a message.
    fn take_out(&mut self, episode: EpisodeRid, seq: u32, before: &str, mut gone: Vec<Range<usize>>) {
        let edits = self.messages.entry(episode).or_default();
        if let Some(at) = edits.iter().position(|e| e.seq == seq) {
            gone.extend(edits.remove(at).gone);
        }
        edits.push(Edit::new(seq, before, gone));
    }

    /// What the answer is made of, without the texts that were changed.
    pub fn told(self) -> Plan {
        Plan {
            going: self.going,
            left: self.left,
            quotes: self.quotes,
            theirs: self.theirs,
            close: self.close,
            trusted: self.trusted,
            unread: self.unread,
            taken_out: self.taken_out,
            ..Default::default()
        }
    }

    /// Notes what another person says too, each sentence once for a person and conversation.
    fn theirs(&mut self, text: &str, parts: impl IntoIterator<Item = Range<usize>>, by: &str) {
        for part in parts {
            let quote = Quote {
                said: text[part].into(),
                by: Some(for_render(by)),
                ..Default::default()
            };
            if !self.theirs.iter().any(|q| q.said == quote.said && q.by == quote.by) {
                self.theirs.push(quote);
            }
        }
    }

    /// Notes the places that are not in the deleted words: of a message that somebody said, or of a learned memory.
    fn quote(&mut self, text: &str, hits: &[Hit], by: Option<String>, speaker: Option<&Speaker>) {
        for h in hits.iter().filter(|h| !h.word_for_word()) {
            let said = &text[h.part.clone()];
            let memory = by.is_none();
            if let Some(q) = self.quotes.iter_mut().find(|q| q.said == said && (q.by.is_none() || memory)) {
                q.memory |= memory;
                q.by = q.by.take().or_else(|| by.clone());
            } else {
                self.quotes.push(Quote {
                    said: said.into(),
                    speaker: speaker.cloned(),
                    by: by.clone(),
                    memory,
                    leans: h.leans,
                });
            }
        }
    }

    /// Notes a learned memory. When it goes as a whole and says more, the rest is quoted.
    fn delete(&mut self, copy: Copy, hits: &[Hit]) {
        let text = &copy.memory.text;
        // How many words of a sentence are not in the deleted ones.
        let left = |part: &Range<usize>| {
            let inside = hits.iter().filter(|h| h.part.start < part.end && part.start < h.part.end);
            let hit: Vec<usize> = inside.map(|h| words(&text[h.part.clone()]).len()).collect();
            (hit.is_empty(), words(&text[part.clone()]).len().saturating_sub(hit.iter().sum()))
        };
        if copy.rest.is_empty() {
            let says_more = |part: &Range<usize>| matches!(left(part), (untouched, n) if untouched || n >= FEW_WORDS);
            for part in parts(text).into_iter().filter(says_more) {
                self.quotes.push(Quote {
                    said: text[part].into(),
                    memory: true,
                    leans: true,
                    ..Default::default()
                });
            }
        }
        self.copies.push(copy);
    }

    /// The sentences that went in other words and mean something alone.
    pub fn reworded(&self) -> impl Iterator<Item = (&str, Option<Speaker>)> {
        let alone = self.quotes.iter().filter(|q| !q.leans);
        alone.map(|q| (q.said.as_str(), q.speaker.clone()))
    }

    /// The words of every sentence that an answer can quote.
    pub fn quoted(&self) -> Vec<Vec<String>> {
        let all = self.quotes.iter().chain(&self.close).chain(&self.theirs);
        all.map(|q| words(&q.said)).collect()
    }

    /// Adds what was stored after [`look`] read the store: messages with the same words, and memories that were learned of
    /// what goes. No model reads here, since a transaction is open.
    pub fn catch_up(&mut self, txn: &dyn ReadTxn, statements: &Statements, trust: Trust) -> Result<(), ApiError> {
        let (until, may) = (Instant::now() + CATCH_UP, May::read(txn, trust)?);
        for text in statements.texts() {
            if Instant::now() >= until {
                self.unread += 1;
                break;
            }
            for hit in messages_like(txn, text, &mut self.unread)? {
                if !self.seen.0.insert((hit.episode, hit.seq)) {
                    continue;
                }
                self.episodes.insert(hit.episode);
                let all = statements.same_words(&hit.text, None);
                let read = if all.is_empty() { None } else { txn.episode(hit.episode)? };
                let Some((episode, messages)) = read else { continue };
                let speakers = speakers(txn, hit.episode, &messages, statements)?;
                let by = speakers.get(&hit.seq);
                let hits = statements.same_words(&hit.text, by);
                if hits.is_empty() {
                    if let Some(m) = messages.iter().find(|m| m.seq == hit.seq) {
                        self.theirs(&hit.text, places(&all), &source(txn, &episode, m)?);
                    }
                    continue;
                }
                if messages.iter().any(|m| m.seq == hit.seq && may.trust.may_supersede(m.source)) {
                    self.messages
                        .entry(hit.episode)
                        .or_default()
                        .push(Edit::new(hit.seq, &hit.text, places(&hits)));
                } else {
                    self.trusted += 1;
                }
            }
        }
        let mut new = BTreeSet::new();
        for episode in &self.episodes {
            new.extend(
                txn.evidence_in(*episode)?
                    .into_iter()
                    .map(|e| e.memory)
                    .filter(|m| !self.seen.1.contains(m)),
            );
        }
        let reworded = Statements::said_by(self.quotes.iter().filter(|q| q.by.is_some()).map(|q| (&q.said, q.speaker.clone())));
        let new: Vec<MemRid> = new.into_iter().collect();
        let new = txn.memories(&new)?;
        let by = speaker::of_memories(txn, &new, Some(statements))?;
        for m in new {
            let mut hits = statements.same_words(&m.text, by.get(&m.rid));
            hits.extend(reworded.same_words(&m.text, by.get(&m.rid)));
            if hits.is_empty() {
                if let Some(by) = by.get(&m.rid).filter(|_| still_says(&m)) {
                    let all = statements.same_words(&m.text, None);
                    self.theirs(&m.text, places(&all), &format!("{}, {}", by.name, m.r#ref));
                }
                continue;
            }
            if may.delete(txn, &m)? {
                self.delete(copy(&m, &hits, None), &hits);
            } else if still_says(&m) {
                self.left.push(m.r#ref.clone());
            }
        }
        Ok(())
    }

    /// Takes the sentences out of the conversations and out of the learned memories that say more. Returns the learned
    /// memories that say nothing else, which are to be deleted.
    pub fn apply(&mut self, txn: &mut dyn WriteTxn, purged: &HashSet<MemRid>, now: Millis) -> Result<Vec<Memory>, ApiError> {
        let mut heard = BTreeSet::new();
        for (episode, edits) in &self.messages {
            let changed = erase(txn, *episode, edits)?;
            if changed > 0 {
                heard.extend(txn.evidence_in(*episode)?.into_iter().map(|e| e.memory));
            }
            self.taken_out.0 += changed;
            self.unread += edits.len() - changed;
        }
        let mut gone = vec![];
        for copy in self.copies.iter().filter(|c| !purged.contains(&c.memory.rid)) {
            let Some(m) = txn.memories(&[copy.memory.rid])?.pop() else {
                continue;
            };
            if m.text != copy.memory.text {
                self.unread += 1;
            } else if copy.rest.is_empty() {
                gone.push(m);
            } else {
                rewrite(txn, &m, copy, now)?;
                self.taken_out.1 += 1;
            }
        }
        // Their vectors were made with what stood around them.
        let heard: Vec<MemRid> = heard.into_iter().filter(|m| !purged.contains(m)).collect();
        jobs::embed_anew(txn, &heard, now)?;
        Ok(gone)
    }
}

/// Leaves a learned memory with what else it says.
fn rewrite(txn: &mut dyn WriteTxn, m: &Memory, copy: &Copy, now: Millis) -> Result<(), ApiError> {
    txn.invalidate_assertion_history(&[m.rid])?;
    let by = SaidBy::load(txn, &[m.rid])?;
    let texts = [
        (TextKind::Gist, SpanTarget::Gist, (copy.rest != m.text).then_some(&copy.rest)),
        (TextKind::Detail, SpanTarget::Detail, copy.detail.as_ref()),
    ];
    for (kind, target, text) in texts {
        let Some(text) = text else { continue };
        txn.rewrite_texts(&[TextRewrite {
            kind,
            rid: m.rid.0,
            key: String::new(),
            text: text.clone(),
            // Of the names and words that it was also found by, only who said it is left.
            extra: (kind == TextKind::Gist).then(|| by.name(m.rid).unwrap_or_default().to_string()),
        }])?;
        respan_as(txn, target, m.rid.0, text, |node| node, None)?;
    }
    txn.enqueue(&[jobs::new_job_for(JobKind::Reembed, m, now)])?;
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
