//! Stage consolidate (ingestion §6): initializes activation, settles accessibility tier and
//! archive check time, and runs **asynchronous background semantic reconciliation** off the write
//! transaction (`plan`) before applying pre-computed `LinkType::Contradicts` / `LinkType::Supports`
//! edges and validated [`crate::ports::MemoryCurator`] actions inside the sliced background commit.
//!
//! Because semantic comparison runs in the background worker pool outside any foreground request,
//! live `Remember` stays `< 1 ms` and live `Recall` can surface pre-computed conflicts in `O(1)`
//! even with synchronous read verification disabled (`verify_on_read = false`).
//!
//! A memory is compared with the few closest to it. The verifier says how likely each answers the same
//! question, and if so, whether it says the same, was replaced or disagrees ([`Relation`]). People also
//! tell a change without repeating the question ("he left the bakery"). That takes more knowledge of the
//! world than the verifier has, so what a conversation taught is also put to the curator that read it, and
//! what an agent stores directly too if `check_saved_facts` is on.
//!
//! "The server is in Oslo", and later "The server is in Turin": neither says that something changed, so the
//! verifier calls it a conflict. So does it with "Restarted it: the disk was full" and "Restarted it: a slow
//! query", which are both true for good. The curator tells the two cases apart ([`update`]), and is asked for
//! that about what an agent stores too, whatever `check_saved_facts` says.
//!
//! "He gave up golf as well" doesn't end "I play golf". The verifier takes it for the end, so what it takes for over ends only
//! if the curator, where it is asked at all, finds that possible ([`POSSIBLE`]).

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use crate::engine::Engine;
use crate::error::ApiError;
use crate::model::activation::{Activation, Use};
use crate::model::enums::{Kind, Stage, Status, Trust};
use crate::model::memory::Origin;
use crate::ports::{CuratorAction, ExistingMemoryView, MemoryCurator, Relation, Verifier};
use crate::read::said_by::SaidBy;
use crate::storage::*;
use crate::text::fts;

use super::neighbors::{comparable, eligible, Finder, NEIGHBORS as MAX_NEIGHBORS};
use super::word_order::reordered;
use super::{decay, jobs, listen, partial, restate, StageCtx};

/// How sure the verifier must be that a newer memory can stand for an older one before that is closed:
/// closing takes it out of every current answer. A link hides nothing and only has to be more likely
/// than not.
pub(super) const SURE: f32 = 0.9;
/// How likely the curator must find it that an older memory is over when the verifier is [`SURE`] that the
/// newer one disagrees with it. The curator alone needs [`SURE`].
const LIKELY: f32 = 0.5;
/// How likely it must find it at least when the verifier is [`SURE`] that the newer one replaces the older. The
/// verifier takes what somebody else gave up for the end of what the speaker does.
const POSSIBLE: f32 = 0.1;
/// Maximum closely-overlapping neighbors forwarded to the background Tier 2 Curator SLM.
const MAX_CURATOR_NEIGHBORS: usize = 3;

/// Off-transaction background reconciliation work computed before acquiring the writer lane.
#[derive(Debug, Default)]
pub struct ConsolidatePlan {
    pub contradicts: Vec<(MemRid, MemRid, f32)>,
    pub supports: Vec<(MemRid, MemRid, f32)>,
    /// The pairs of `supports` that may be merged ([`restate::mergeable`]).
    pub merges: Vec<(MemRid, MemRid)>,
    /// System-1 bi-temporal invalidations: `(newer_rid, older_rid, close_valid_to_ms, confidence)`.
    pub supersedes: Vec<(MemRid, MemRid, Millis, f32)>,
    /// Partial updates to multi-part memories: `(newer_rid, older_rid, confidence)` recorded as
    /// `LinkType::Supersedes` without closing `older.valid_to`.
    pub partial_supersedes: Vec<(MemRid, MemRid, f32)>,
    pub actions: Vec<CuratorAction>,
}

impl ConsolidatePlan {
    pub(super) fn is_empty(&self) -> bool {
        self.contradicts.is_empty()
            && self.supports.is_empty()
            && self.supersedes.is_empty()
            && self.partial_supersedes.is_empty()
            && self.actions.is_empty()
    }

    /// Plans a link that leaves `older` open where `verdict` is against it but the news ends only one
    /// of its parts. Returns whether it did.
    pub(super) fn record_part(&mut self, newer: &Memory, older: &Memory, verdict: Verdict, said_by: &SaidBy) -> bool {
        let (Verdict::Replaces(confidence) | Verdict::Contradicts(confidence)) = verdict else {
            return false;
        };
        let part = partial::ends_one_part(newer, older, said_by);
        if part {
            self.partial_supersedes.push((newer.rid, older.rid, confidence));
        }
        part
    }

    /// Plans what `verdict` asks for. Returns whether `older` is to be closed.
    pub(super) fn record(&mut self, newer: &Memory, older: &Memory, verdict: Verdict) -> bool {
        match verdict {
            Verdict::Replaces(p) => self.supersedes.push((newer.rid, older.rid, newer.valid_from, p)),
            Verdict::Contradicts(p) => self.contradicts.push((newer.rid, older.rid, p)),
            Verdict::Supports(p) => self.supports.push((newer.rid, older.rid, p)),
            Verdict::Unclear => {}
        }
        matches!(verdict, Verdict::Replaces(_))
    }
}

/// What a newer memory means for an older one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Verdict {
    Replaces(f32),
    Contradicts(f32),
    Supports(f32),
    Unclear,
}

/// The pair in time order, newer first.
pub(super) fn by_time<'a>(a: &'a Memory, b: &'a Memory) -> (&'a Memory, &'a Memory) {
    let key = |m: &Memory| (m.valid_from, m.recorded_at, m.rid);
    if key(a) >= key(b) {
        (a, b)
    } else {
        (b, a)
    }
}

/// Whether background work may close `older` in favor of `newer`: trust permits it, both are
/// still open (a bounded or already-superseded memory never closes an unbounded one), and neither
/// is an event (what happened stays true).
pub(super) fn may_replace(newer: &Memory, older: &Memory) -> bool {
    newer.valid_to.is_none()
        && older.valid_to.is_none()
        && older.valid_from <= newer.valid_from
        && (older.valid_from < newer.valid_from || older.recorded_at < newer.recorded_at)
        && newer.trust.may_supersede(older.trust)
        && newer.kind() != Kind::Event
        && older.kind() != Kind::Event
}

/// `m` as the curator is shown it.
pub(super) fn view(m: &Memory) -> ExistingMemoryView {
    ExistingMemoryView {
        r#ref: m.r#ref.clone(),
        kind: m.kind(),
        text: m.text.clone(),
        valid_from_ms: m.valid_from,
    }
}

/// A memory that probably answers the same question as another.
pub(super) struct Match {
    pub memory: Memory,
    pub relation: Relation,
}

/// Those of `near` that more likely than not answer the same question as `m`, surest first. `None`
/// when `v` cannot tell. A repeated sentence says the same without asking: the verifier can find that
/// it conflicts with itself. The same words in another order never say the same ([`reordered`]).
pub(super) fn matches(v: &dyn Verifier, m: &Memory, near: &[Memory], said_by: &SaidBy) -> Option<Vec<Match>> {
    let near: Vec<&Memory> = near.iter().filter(|n| comparable(m, n)).collect();
    if near.is_empty() {
        return Some(vec![]); // an idle model is not loaded for nothing
    }
    let (repeats, others): (Vec<&Memory>, Vec<&Memory>) = near.into_iter().partition(|n| said_by.repeats(m, n));
    let voices: Vec<_> = others
        .iter()
        .map(|n| by_time(m, n))
        .map(|(newer, older)| said_by.voices(newer, older))
        .collect();
    let texts: Vec<(&str, &str)> = voices.iter().map(|(newer, older)| (newer.as_ref(), older.as_ref())).collect();
    let mut relations = if texts.is_empty() { vec![] } else { v.relate(&texts).ok()?? };
    for (r, _) in relations.iter_mut().zip(&texts).filter(|(_, (a, b))| reordered(a, b)) {
        r.same = 0.0;
    }
    let same = Relation {
        same: 1.0,
        ..Default::default()
    };
    let mut found: Vec<Match> = repeats
        .into_iter()
        .map(|n| (n, same))
        .chain(others.into_iter().zip(relations))
        .filter(|(_, r)| r.related() > 0.5)
        .map(|(n, relation)| Match {
            memory: n.clone(),
            relation,
        })
        .collect();
    found.sort_by(|a, b| b.relation.related().total_cmp(&a.relation.related()));
    Some(found)
}

/// What `newer` means for `older`, given how they are related.
pub(super) fn verdict(r: &Relation, newer: &Memory, older: &Memory) -> Verdict {
    let disagree = r.disagree();
    let replaces = r.replaces > r.same && r.covers() >= SURE && may_replace(newer, older);
    // News that only adds neither ends what was known nor disagrees with it.
    if (replaces || disagree > 0.5) && partial::only_adds(&newer.text) {
        Verdict::Unclear
    } else if replaces {
        Verdict::Replaces(r.covers())
    } else if disagree > 0.5 {
        Verdict::Contradicts(disagree)
    } else if r.same > 0.5 {
        Verdict::Supports(r.same)
    } else {
        Verdict::Unclear
    }
}

/// Plans what the matches of `m` ask for, surest first: several outdated versions of one fact all close,
/// also one that is less sure than a memory that says the same as `m`. Stops at the first that neither
/// closes nor says the same. Returns the memories that `m` disagrees with and that stay. `m` itself stays if
/// it `holds` in spite of a later match.
fn settle(m: &Memory, matches: Vec<Match>, said_by: &SaidBy, holds: impl Fn(&Match) -> bool, p: &mut ConsolidatePlan) -> Vec<Memory> {
    for found in matches {
        // News that was stored before `m` was compared may end `m`.
        if holds(&found) {
            continue;
        }
        let Match { memory, relation } = found;
        let (newer, older) = by_time(m, &memory);
        let whole = verdict(&relation, newer, older);
        // What is ended only in part stays open, so `m` has more to be held against.
        if p.record_part(newer, older, whole, said_by) {
            continue;
        }
        if !p.record(newer, older, whole) {
            if matches!(whole, Verdict::Supports(_)) {
                continue;
            }
            return match whole {
                Verdict::Contradicts(_) => vec![memory],
                _ => vec![],
            };
        }
        if older.rid == m.rid {
            break;
        }
    }
    vec![]
}

/// Whether the curator may be asked if `m` ends `older`. A text longer than a quote says more than one thing, so
/// one piece of news does not end it, nor does a long note act as one piece of news.
fn askable(m: &Memory, older: &Memory) -> bool {
    let short = |n: &Memory| !n.has_detail && n.text.chars().count() <= listen::MAX_QUOTE_CHARS;
    short(m) && short(older) && comparable(m, older) && may_replace(m, older) && !partial::only_adds(&m.text)
}

/// How likely the curator finds it, for each of `older`, that it no longer holds now that `m` is true.
fn outdated<'a>(curator: &dyn MemoryCurator, m: &Memory, older: Vec<&'a Memory>, said_by: &SaidBy) -> Vec<(&'a Memory, f32)> {
    let mut out = Vec::with_capacity(older.len());
    // The news is read once for all it is held against, so with its speaker for what others said.
    let (others, own): (Vec<&Memory>, Vec<&Memory>) = older.into_iter().partition(|n| said_by.differ(m, n));
    for (group, news) in [(own, Cow::Borrowed(m.text.as_str())), (others, said_by.voice(m))] {
        let voices: Vec<_> = group.iter().map(|n| said_by.voices(m, n).1).collect();
        let texts: Vec<&str> = voices.iter().map(|v| v.as_ref()).collect();
        if texts.is_empty() {
            continue;
        }
        let Ok(Some(odds)) = curator.outdated(&news, &texts) else {
            break;
        };
        out.extend(group.into_iter().zip(odds));
    }
    out
}

/// Whether `m` was learned from a conversation.
fn told(m: &Memory) -> bool {
    m.created_by.starts_with("curator:")
}

/// Whether all that `m` may end is put to the curator: what a conversation taught, and what an agent stored if its model
/// may be loaded for that.
fn in_full(engine: &Engine, m: &Memory) -> bool {
    let saved_too = engine.cfg.check_saved_facts || engine.cfg.auto_curate_writes;
    told(m) || (saved_too && saved(m))
}

/// Whether an agent stored `m` itself.
fn saved(m: &Memory) -> bool {
    m.origin == Origin::Remember && !is_curator_generated(m)
}

/// Whether the verifier takes `m` for the end of all of `older`, and the curator has a say in it.
fn contestable(engine: &Engine, r: &Relation, m: &Memory, older: &Memory, said_by: &SaidBy) -> bool {
    matches!(verdict(r, m, older), Verdict::Replaces(_))
        && in_full(engine, m)
        && askable(m, older)
        // Where only one part is over, the older one stays anyway.
        && !partial::ends_one_part(m, older, said_by)
}

/// Whether the curator finds `m` surely true, although the verifier takes the later `f` for its end.
fn outlives(engine: &Engine, curator: &dyn MemoryCurator, m: &Memory, f: &Match, said_by: &SaidBy) -> bool {
    contestable(engine, &f.relation, &f.memory, m, said_by)
        && outdated(curator, &f.memory, vec![m], said_by)
            .iter()
            .any(|(_, odds)| *odds < POSSIBLE)
}

/// Those of `found` whose end, or that of `m` by them, the verifier sees and the curator surely doesn't.
pub(super) fn contested(engine: &Engine, curator: &dyn MemoryCurator, m: &Memory, found: &[Match], said_by: &SaidBy) -> HashSet<MemRid> {
    let older = found
        .iter()
        .filter(|f| contestable(engine, &f.relation, m, &f.memory, said_by))
        .map(|f| &f.memory)
        .collect();
    let hold = outdated(curator, m, older, said_by)
        .into_iter()
        .filter(|(_, odds)| *odds < POSSIBLE);
    let mut out: HashSet<MemRid> = hold.map(|(n, _)| n.rid).collect();
    out.extend(
        found
            .iter()
            .filter(|f| outlives(engine, curator, m, f, said_by))
            .map(|f| f.memory.rid),
    );
    out
}

/// Lets the curator decide with the verifier. Those that `m` surely disagrees with close if it finds it likely that they
/// are over; what somebody else said stays. Of those that `m` replaces, the ones stay that it finds surely true.
/// Takes both out of `matches`.
fn update(
    engine: &Engine,
    curator: &dyn MemoryCurator,
    m: &Memory,
    matches: &mut Vec<Match>,
    said_by: &SaidBy,
    p: &mut ConsolidatePlan,
) -> Answers {
    let replaces = |f: &Match| matches!(verdict(&f.relation, m, &f.memory), Verdict::Replaces(_));
    let doubtful = |f: &&Match| match verdict(&f.relation, m, &f.memory) {
        Verdict::Contradicts(sure) => sure >= SURE && said_by.one_voice(m, &f.memory) && askable(m, &f.memory),
        Verdict::Replaces(_) => contestable(engine, &f.relation, m, &f.memory, said_by),
        _ => false,
    };
    let older = matches.iter().filter(doubtful).map(|f| &f.memory).collect();
    let mut odds: HashMap<MemRid, f32> = outdated(curator, m, older, said_by)
        .into_iter()
        .map(|(n, odds)| (n.rid, odds))
        .collect();
    let mut objected = false;
    matches.retain(|f| {
        let Some(&sure) = odds.get(&f.memory.rid) else {
            return true;
        };
        if replaces(f) {
            let agreed = sure >= POSSIBLE;
            if agreed {
                odds.remove(&f.memory.rid);
            }
            objected |= !agreed;
            return agreed;
        }
        let over = Verdict::Replaces(sure);
        if sure >= LIKELY && !p.record_part(m, &f.memory, over, said_by) {
            p.record(m, &f.memory, over);
        }
        sure < LIKELY
    });
    Answers {
        settled: odds.into_keys().collect(),
        objected,
    }
}

/// What the curator said in [`update`].
#[derive(Default)]
struct Answers {
    /// The memories that it need not be asked about again.
    settled: HashSet<MemRid>,
    /// Whether it found one surely true that the verifier takes for over.
    objected: bool,
}

/// Closes those of `near` that no longer hold now that `m` is true, going by the curator alone.
fn overtake(curator: &dyn MemoryCurator, m: &Memory, near: &[Memory], asked: &HashSet<MemRid>, said_by: &SaidBy, p: &mut ConsolidatePlan) {
    let handled = |n: &Memory| p.supersedes.iter().any(|s| s.1 == n.rid) || p.partial_supersedes.iter().any(|s| s.1 == n.rid);
    if p.supersedes.iter().any(|s| s.1 == m.rid) {
        return;
    }
    let older = near
        .iter()
        .filter(|n| askable(m, n) && !said_by.repeats(m, n) && !handled(n) && !asked.contains(&n.rid))
        .collect();
    for (n, odds) in outdated(curator, m, older, said_by).into_iter().filter(|(_, odds)| *odds >= SURE) {
        p.contradicts.retain(|c| c.1 != n.rid);
        p.supports.retain(|c| c.1 != n.rid);
        let over = Verdict::Replaces(odds);
        if !p.record_part(m, n, over, said_by) {
            p.record(m, n, over);
        }
    }
}

/// Computes semantic neighbor comparisons and curator reconciliation **outside** any write
/// transaction (storage §5 rule 4) for all claimed `Consolidate` jobs in the batch.
///
/// A memory with a vector is compared with the closest in meaning ([`super::neighbors`]). Without one
/// (no embedder, or not embedded yet) it is compared with a few recent memories that share an entity
/// or words with it.
pub fn plan(engine: &Engine, store: &dyn Store, leases: &[Lease]) -> Result<HashMap<JobRid, ConsolidatePlan>, ApiError> {
    let verifier = engine.verifier().filter(|v| v.ready());
    let listener = engine.curator().filter(|c| c.ready());
    let curator = listener.filter(|c| engine.cfg.auto_curate_writes && c.writes());
    if verifier.is_none() && listener.is_none() {
        return Ok(HashMap::new());
    }

    let targets: Vec<(JobRid, MemRid)> = leases
        .iter()
        .filter(|l| l.kind == JobKind::Consolidate)
        .filter_map(|l| jobs::parse_target(&l.target).map(|rid| (l.job, rid)))
        .collect();
    if targets.is_empty() {
        return Ok(HashMap::new());
    }

    let now = engine.now();
    struct Work {
        job: JobRid,
        m: Memory,
        neighbors: Vec<Memory>,
        said_by: SaidBy,
    }
    // Phase 1: short read-only snapshot to collect target memories and their active neighbors.
    let mut work: Vec<Work> = Vec::with_capacity(targets.len());
    {
        let txn = store.read()?;
        let rids: Vec<MemRid> = targets.iter().map(|(_, r)| *r).collect();
        let mem_map: HashMap<MemRid, Memory> = txn.memories(&rids)?.into_iter().map(|m| (m.rid, m)).collect();
        let filter = MemoryFilter::current(now);
        let finder = Finder::open(engine, store.agent(), txn.as_ref(), now)?;

        for (job, rid) in targets {
            let Some(m) = mem_map.get(&rid) else { continue };
            if m.stage >= Stage::Consolidated || !eligible(m) {
                continue;
            }
            let near = match &finder {
                Some(f) => f.nearest(m)?,
                None => None,
            };
            let neighbors = match near {
                Some(near) => near,
                None => gather_neighbors(txn.as_ref(), m, &filter)?,
            };
            if !neighbors.is_empty() {
                let rids: Vec<MemRid> = std::iter::once(m.rid).chain(neighbors.iter().map(|n| n.rid)).collect();
                work.push(Work {
                    said_by: SaidBy::load(txn.as_ref(), &rids)?,
                    job,
                    m: m.clone(),
                    neighbors,
                });
            }
        }
    }
    // Read snapshot is dropped before any CPU model inference runs.

    let mut plans = HashMap::with_capacity(work.len());
    for Work {
        job,
        m,
        neighbors,
        said_by,
    } in work
    {
        let mut p = ConsolidatePlan::default();
        let mut found = verifier.and_then(|v| matches(v.as_ref(), &m, &neighbors, &said_by));
        let all = in_full(engine, &m);
        let mut asked = Answers::default();
        if let (Some(c), Some(found)) = (listener, &mut found) {
            if all || saved(&m) {
                asked = update(engine, c.as_ref(), &m, found, &said_by, &mut p);
            }
        }
        let holds = |f: &Match| listener.is_some_and(|c| outlives(engine, c.as_ref(), &m, f, &said_by));
        let suspects = found.map(|found| settle(&m, found, &said_by, holds, &mut p));
        // What a curator was told or heard is put to it as a whole. For a saved fact its model may have to be loaded.
        if let Some(c) = listener.filter(|_| all) {
            overtake(c.as_ref(), &m, &neighbors, &asked.settled, &said_by, &mut p);
        }
        if let Some(c) = curator {
            if !is_curator_generated(&m) {
                // System 1 -> System 2 escalation: when a fast non-autoregressive verifier is
                // present, only wake the generative Curator on neighbors System 1 flagged as
                // potential updates/contradictions (skips ~95% of routine writes in < 10 ms).
                let close: Vec<&Memory> = match &suspects {
                    Some(suspects) => suspects.iter().collect(),
                    None => curator_neighbors(&m, &neighbors),
                }
                .into_iter()
                .filter(|n| !p.supersedes.iter().any(|s| s.1 == n.rid) && !p.partial_supersedes.iter().any(|s| s.1 == n.rid))
                .collect();
                if !close.is_empty() {
                    let named = |n: &Memory| ExistingMemoryView {
                        text: said_by.voice(n).into_owned(),
                        ..view(n)
                    };
                    let views: Vec<ExistingMemoryView> = close.iter().map(|n| named(n)).collect();
                    if let Ok(mut actions) = c.reconcile(&said_by.voice(&m), &views) {
                        // `m` is stored already: a text made from it alone would only say it again.
                        actions.retain(|a| !matches!(a, CuratorAction::Add { .. } | CuratorAction::UpsertProcedure { .. }));
                        // If System 2 resolved a pair as clean Supersede (evolved state), drop any
                        // provisional System-1 Contradicts edge on that retired target ref.
                        let superseded_refs: HashSet<&str> = actions
                            .iter()
                            .filter_map(|a| match a {
                                CuratorAction::Supersede { target_ref, .. } => Some(target_ref.as_str()),
                                _ => None,
                            })
                            .collect();
                        if !superseded_refs.is_empty() {
                            let retired_rids: HashSet<MemRid> = close
                                .iter()
                                .filter(|n| superseded_refs.contains(n.r#ref.as_str()))
                                .map(|n| n.rid)
                                .collect();
                            p.contradicts.retain(|&(_, other, _)| !retired_rids.contains(&other));
                        }
                        p.actions = actions;
                    }
                }
            }
        }
        // News that may have ended a memory is no mere repetition of a still older one.
        if let Some(v) = verifier.filter(|_| !asked.objected) {
            let known: Vec<&Memory> = std::iter::once(&m).chain(&neighbors).collect();
            p.merges = restate::mergeable(v.as_ref(), &p.supports, &known, &said_by);
        }
        if !p.is_empty() {
            plans.insert(job, p);
        }
    }
    Ok(plans)
}

fn is_curator_generated(m: &Memory) -> bool {
    m.created_by.starts_with("pipeline:") || m.created_by.starts_with("curator:")
}

/// Filters neighbors to closely overlapping active records (shared entity mention or >= 2 shared
/// content terms) so isolated archival writes do not invoke the Tier 2 SLM needlessly on CPU.
fn curator_neighbors<'a>(m: &Memory, neighbors: &'a [Memory]) -> Vec<&'a Memory> {
    let m_terms: HashSet<String> = fts::terms(&m.text).into_iter().collect();
    let mut scored: Vec<(usize, &'a Memory)> = neighbors
        .iter()
        .filter_map(|n| {
            let shared_subject = m.subject_rid.is_some() && m.subject_rid == n.subject_rid;
            let overlap = fts::terms(&n.text).into_iter().filter(|t| m_terms.contains(t)).count();
            if shared_subject || overlap >= 2 {
                Some((overlap + usize::from(shared_subject) * 4, n))
            } else {
                None
            }
        })
        .collect();
    scored.sort_by_key(|a| std::cmp::Reverse(a.0));
    scored.into_iter().take(MAX_CURATOR_NEIGHBORS).map(|(_, n)| n).collect()
}

fn gather_neighbors(txn: &dyn ReadTxn, m: &Memory, filter: &MemoryFilter) -> Result<Vec<Memory>, StoreError> {
    let mut seen = HashSet::new();
    seen.insert(m.rid);
    let mut cand_rids = Vec::new();

    // 1. Entity-mention neighbors (fast indexed graph lookup).
    let mentions = txn.mentions_in(&[m.rid])?;
    for mention in mentions.into_iter().take(4) {
        let page = txn.mentions_of(mention.node, MentionOrder::Recent, filter, MAX_NEIGHBORS as u32)?;
        for other in page.items {
            if seen.insert(other.memory) {
                cand_rids.push(other.memory);
            }
            if cand_rids.len() >= MAX_NEIGHBORS {
                break;
            }
        }
        if cand_rids.len() >= MAX_NEIGHBORS {
            break;
        }
    }

    // 2. Lexical fallback when entity links are sparse.
    if cand_rids.len() < MAX_NEIGHBORS {
        let terms: Vec<String> = fts::terms(&m.text).into_iter().take(8).collect();
        if !terms.is_empty() {
            let hits = txn.lexical(
                filter,
                &LexQuery {
                    index: LexIndex::Memories,
                    terms,
                    shape: LexShape::Ranked,
                    exclude_rules: true,
                },
                (MAX_NEIGHBORS * 2) as u32,
            )?;
            for hit in hits {
                if seen.insert(hit.rid) {
                    cand_rids.push(hit.rid);
                }
                if cand_rids.len() >= MAX_NEIGHBORS {
                    break;
                }
            }
        }
    }

    if cand_rids.is_empty() {
        return Ok(Vec::new());
    }
    let rows = txn.memories(&cand_rids)?;
    Ok(rows
        .into_iter()
        .filter(|n| !n.is_rule() && n.status == Status::Active && n.trust != Trust::External)
        .collect())
}

/// Gives a memory its first activation (the creation event at `recorded_at`), tier, next check and
/// archive time. Returns whether anything was written (a memory with events is left alone).
pub fn init_activation(txn: &mut dyn WriteTxn, m: &Memory, now: Millis) -> Result<bool, ApiError> {
    let have = txn.activations(&[m.rid])?;
    if have.first().is_some_and(|a| !a.1.events.is_empty()) {
        return Ok(false);
    }
    let mut act = Activation::default();
    act.record(m.recorded_at, Use::Creation);
    let protection = decay::protections(txn, std::slice::from_ref(m), now)?
        .get(&m.rid)
        .copied()
        .unwrap_or_default();
    decay::settle(txn, m, act, protection != decay::Protection::None, now)?;
    if m.has_detail {
        let at = decay::archive_check_at(m, protection, now);
        txn.set_archive(m.rid, at, false)?;
    }
    Ok(true)
}

/// Applies activation setup, any pre-computed async semantic edges/curator actions, and advances
/// the memory to `Stage::Consolidated`. Returns `(conflicts_flagged, supersessions)`.
pub fn apply(txn: &mut dyn WriteTxn, lease: &Lease, plan: Option<&ConsolidatePlan>, ctx: &StageCtx) -> Result<(u64, u64), ApiError> {
    let Some(m) = jobs::target_memory(txn, lease)? else {
        return Ok((0, 0));
    };
    if m.stage >= Stage::Consolidated {
        return Ok((0, 0));
    }
    let mut conflicts_flagged = 0u64;
    let mut supersessions = 0u64;
    if let Some(p) = plan {
        // A curator's action that links from `m` comes after the links, so `m` must still be there for it.
        let acts = |a: &CuratorAction| matches!(a, CuratorAction::Supersede { .. } | CuratorAction::FlagConflict { .. });
        let applying = (!p.actions.iter().any(acts)).then_some(m.rid);
        (conflicts_flagged, supersessions) = apply_links(txn, p, applying, ctx.now)?;
        if !p.actions.is_empty() {
            let by = crate::write::reconcile::Author {
                name: "pipeline:consolidate",
                session: m.session.as_deref(),
            };
            let report = crate::write::reconcile::apply_actions_for_source(txn, &p.actions, &ctx.ids, ctx.now, by, Some(&m))?;
            conflicts_flagged += u64::from(report.conflicts_flagged);
            supersessions += u64::from(report.superseded);
        }
    }
    // The links above may have retired it.
    let m = txn.memories(&[m.rid])?.pop().unwrap_or(m);
    init_activation(txn, &m, ctx.now)?;
    jobs::advance(txn, &m, Stage::Consolidated, ctx.now)?;
    Ok((conflicts_flagged, supersessions))
}

/// Writes the edges and invalidations of a plan, each checked against the rows as they are now.
/// `applying` is the memory whose own job this is: see [`restate::retire`].
/// Returns `(conflicts_flagged, supersessions)`.
pub(super) fn apply_links(
    txn: &mut dyn WriteTxn,
    p: &ConsolidatePlan,
    applying: Option<MemRid>,
    now: Millis,
) -> Result<(u64, u64), ApiError> {
    let link = |from, kind, to, weight| Link {
        from,
        kind,
        to,
        weight,
        created_at: now,
    };
    let mut links = Vec::with_capacity(p.contradicts.len() * 2 + p.supports.len() + p.supersedes.len() + p.partial_supersedes.len());
    let mut conflicts = 0u64;
    for &(a, b, weight) in &p.contradicts {
        // One of the two may have been replaced since the plan was made; then they do not disagree.
        if txn.memories(&[a, b])?.iter().filter(|m| eligible(m) && m.valid_at(now)).count() < 2 {
            continue;
        }
        conflicts += 1;
        links.push(link(a, LinkType::Contradicts, b, weight));
        links.push(link(b, LinkType::Contradicts, a, weight));
    }
    // Close `valid_to` (never `Status::Retired`), so `as_of` reads still see the old memory.
    let mut supersessions = 0u64;
    let mut seen_partial: HashSet<(MemRid, MemRid)> = HashSet::new();
    for &(newer, older, close_at, weight) in &p.supersedes {
        let rows = txn.memories(&[newer, older])?;
        let row = |rid| rows.iter().find(|m| m.rid == rid);
        let (Some(new), Some(old)) = (row(newer), row(older)) else {
            continue;
        };
        if !eligible(new) || !eligible(old) || !may_replace(new, old) {
            continue;
        }
        let mut changes = vec![MemoryChange {
            rid: older,
            valid_to: Some(Some(close_at)),
            ..Default::default()
        }];
        if new.supersedes.is_none() {
            changes.push(MemoryChange {
                rid: newer,
                supersedes: Some(Some(older)),
                ..Default::default()
            });
        }
        txn.update_memories(&changes)?;
        links.push(link(newer, LinkType::Supersedes, older, weight));
        supersessions += 1;

        // Carry forward any outgoing partial-update edges from `older` to still-open targets
        // so chained updates keep winning on Recall without transitive read-time walks.
        let forwarded: Vec<MemRid> = txn
            .links(&[older], Direction::Out, Some(&[LinkType::Supersedes]), 32)?
            .into_iter()
            .filter(|l| l.from == older && l.to != newer && l.to != older)
            .map(|l| l.to)
            .collect();
        if !forwarded.is_empty() {
            for target in txn.memories(&forwarded)? {
                if eligible(&target) && target.valid_to.is_none() && may_replace(new, &target) && seen_partial.insert((newer, target.rid)) {
                    links.push(link(newer, LinkType::Supersedes, target.rid, weight));
                }
            }
        }
    }
    for &(newer, older, weight) in &p.partial_supersedes {
        let rows = txn.memories(&[newer, older])?;
        let row = |rid| rows.iter().find(|m| m.rid == rid);
        let (Some(new), Some(old)) = (row(newer), row(older)) else {
            continue;
        };
        if !eligible(new) || !eligible(old) || !may_replace(new, old) {
            continue;
        }
        if seen_partial.insert((newer, older)) {
            links.push(link(newer, LinkType::Supersedes, older, weight));
            supersessions += 1;
        }
    }
    // Retiring reads these: what disputes a memory or ends a part of one stays.
    txn.put_links(&links)?;
    links.clear();
    // After the closing above: a memory that ended another one stays.
    let mut retired = HashSet::new();
    for &(a, b, weight) in &p.supports {
        if retired.contains(&a) {
            continue;
        }
        let gone = match p.merges.contains(&(a, b)) {
            true => restate::retire(txn, a, b, weight, applying, now)?,
            false => None,
        };
        match gone {
            Some(rid) => drop(retired.insert(rid)),
            None => links.push(link(a, LinkType::Supports, b, weight)),
        }
    }
    // What is merged into one memory is no second witness for another.
    links.retain(|l| !retired.contains(&l.from));
    if !links.is_empty() {
        txn.put_links(&links)?;
    }
    Ok((conflicts, supersessions))
}
