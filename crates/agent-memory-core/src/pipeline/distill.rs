//! Subconscious episode distillation (`Capture` episodes → `ports::MemoryCurator`).
//!
//! Claims queued `JobKind::Extract` jobs whose targets are episodes (`e:<rid>`), reads only
//! eligible non-injected, privacy-allowed conversation messages from a short read-only snapshot,
//! invokes the configured [`MemoryCurator`] **outside** any write transaction (storage §5 rule 4):
//! one that reads sentence by sentence gets its choice quoted ([`super::listen`]), any other writes
//! the actions itself. Commits all validated curator actions (`Add`, `Supersede`, `FlagConflict`,
//! `UpsertProcedure`, `UpdateRelationship`, `ProposeIdentity`) atomically alongside completing the
//! `Extract` job.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::engine::Engine;
use crate::error::ApiError;
use crate::model::enums::Kind;
use crate::pipeline::jobs;
use crate::pipeline::listen::{self, Quote, Sentence};
use crate::ports::{CuratorAction, IdSource, MemoryCurator};
use crate::read::curator_context;
use crate::read::privacy::Privacy;
use crate::redact::redact;
use crate::runtime::lanes::Priority;
use crate::sanitize::sanitize;
use crate::storage::*;
use crate::write::reconcile::{self, Author, ReconcileReport};
use agent_memory_proto::v1::ErrorCode;

/// `created_by` of what a conversation taught.
pub(super) const ACTOR: &str = "curator:episode";
pub(crate) const WORKER_ID: &str = "curator-distill";
const LEASE_MS: i64 = 120_000;
const MAX_TRANSCRIPT_CHARS: usize = 4_096;
const MAX_EXISTING_CONTEXT: usize = 24;

/// Loading a curator takes longer than reading a short talk, so while it is not in memory, a few words such as
/// "ok, thanks" don't start it. They are looked at again every [`LOOK_AGAIN_MS`], and read as soon as something
/// else has loaded it, or after this long.
const FEW_WORDS_WAIT_MS: i64 = 3_600_000;
/// Shorter than a loaded curator stays in memory by default, so that what waits is read before it goes.
const LOOK_AGAIN_MS: i64 = 300_000;
/// "I'm diabetic" is worth keeping, so no number of words is few enough to drop a sentence unread. Only ASCII
/// counts as few words, since not every script puts spaces between them.
const FEW_WORDS: usize = 3;

/// When to look at the conversation again, if it is not worth starting the curator for now.
fn wait_until(said: &[Sentence], recorded_at: Millis, now: Millis) -> Option<Millis> {
    let few = |s: &Sentence| s.text.split_whitespace().count() <= FEW_WORDS && s.text.is_ascii();
    let end = recorded_at + FEW_WORDS_WAIT_MS;
    (now < end && said.iter().all(few)).then(|| end.min(now + LOOK_AGAIN_MS))
}

fn parse_episode_target(target: &str) -> Option<EpisodeRid> {
    target.strip_prefix("e:")?.parse().ok().map(EpisodeRid)
}

/// A turn the curator read: its number and its words.
type Turn = (u32, BTreeSet<String>);

/// What the curator reads, whole and in sentences, and the turns it holds.
fn format_transcript(messages: &[EpisodeMessage]) -> (String, Vec<Turn>, Vec<Sentence>) {
    let mut out = String::new();
    let (mut turns, mut said) = (vec![], vec![]);
    for m in messages {
        if m.injected || m.role == "tool" || m.source == crate::model::enums::Trust::External {
            continue;
        }
        let clean = sanitize(&redact(&m.text).text);
        let text = clean.trim();
        if text.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        let speaker = m
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(m.role.as_str());
        out.push('[');
        out.push_str(speaker);
        out.push_str("] ");
        let room = MAX_TRANSCRIPT_CHARS.saturating_sub(out.chars().count());
        out.push_str(text);
        turns.push((m.seq, words(text)));
        match text.char_indices().nth(room) {
            None => said.extend(listen::sentences(m.seq, speaker, text)),
            Some((end, _)) => {
                // The limit cuts through the last one.
                let mut heard = listen::sentences(m.seq, speaker, &text[..end]);
                heard.pop();
                said.extend(heard);
            }
        }
        if out.chars().count() >= MAX_TRANSCRIPT_CHARS {
            break;
        }
    }
    if out.chars().count() > MAX_TRANSCRIPT_CHARS {
        out = out.chars().take(MAX_TRANSCRIPT_CHARS).collect();
    }
    (out, turns, said)
}

fn words(text: &str) -> BTreeSet<String> {
    crate::text::fts::terms(text).into_iter().collect()
}

/// The turns a learned memory rests on: those that share the most words with it, if that is at
/// least half of its words. Citing every turn instead would tie the memory to people it says
/// nothing about, and forgetting one of them would hide it.
fn sources(memory: &str, turns: &[Turn]) -> Vec<u32> {
    let said = words(memory);
    let shared = |t: &Turn| t.1.intersection(&said).count();
    let most = turns.iter().map(shared).max().unwrap_or(0);
    if most == 0 || most * 2 < said.len() {
        return vec![];
    }
    turns.iter().filter(|t| shared(t) == most).map(|t| t.0).collect()
}

/// The memory a quote becomes. It holds since it was said: a conversation that is read late says nothing about
/// what came after it.
fn remember(q: &Quote, said_at: Millis) -> CuratorAction {
    CuratorAction::Add {
        kind: Kind::Fact,
        text: q.text.clone(),
        about: vec![],
        triple: None,
        valid_from_ms: Some(said_at),
        salience: None,
    }
}

/// What one round did for one agent.
#[derive(Debug, Clone, Default)]
pub struct Round {
    /// The jobs it took, also those with nothing to read and those it put off.
    pub jobs: u64,
    /// The conversations the curator read, and how many of them failed.
    pub conversations: u64,
    pub failed: u64,
    pub memories: u64,
    pub took: Duration,
    /// Why work broke off, if it did. A conversation whose result could not be saved is read again when its lease ends.
    pub broken: Option<ApiError>,
}

/// Distills up to `max_jobs` queued episode `Extract` jobs for one agent.
pub fn run_round(engine: &Engine, agent: &AgentId, max_jobs: usize) -> Result<Round, ApiError> {
    let started = Instant::now();
    let mut round = Round::default();
    let Some(curator) = engine.curator().filter(|c| c.ready()) else {
        return Ok(round);
    };
    let Some((_, store)) = engine.stores.active(agent)? else {
        return Ok(round);
    };
    let now = engine.now();
    if !store.read()?.has_claimable_jobs(&[JobKind::Extract], now)? {
        return Ok(round);
    }
    let limit = max_jobs.clamp(1, 8) as u32;
    let (leases, _) = engine.lanes.submit(agent, store.clone(), Priority::Pipeline, move |txn| {
        Ok(txn.claim(WORKER_ID, &[JobKind::Extract], now, LEASE_MS, limit)?)
    })?;
    for lease in leases {
        round.jobs += 1;
        // One that breaks off does not take the others with it.
        if let Err(e) = distill(engine, curator, agent, &store, lease, now, &mut round) {
            round.broken = Some(e);
        }
    }
    round.took = started.elapsed();
    Ok(round)
}

/// Reads the conversation of one leased job and saves what it teaches.
fn distill(
    engine: &Engine,
    curator: &Arc<dyn MemoryCurator>,
    agent: &AgentId,
    store: &Arc<dyn Store>,
    lease: Lease,
    now: Millis,
    round: &mut Round,
) -> Result<(), ApiError> {
    let Some(ep_rid) = parse_episode_target(&lease.target) else {
        let l = lease.clone();
        engine.lanes.submit(agent, store.clone(), Priority::Pipeline, move |txn| {
            Ok(txn.finish(l.job, &l.token, &JobOutcome::Done)?)
        })?;
        return Ok(());
    };

    // 1. Read episode messages from a short read snapshot (dropped before any CPU ML).
    let read = {
        let txn = store.read()?;
        match txn.episode(ep_rid)? {
            None => None,
            Some((ep, mut msgs)) => {
                let privacy = Privacy::load(&*txn)?;
                msgs.retain(|m| !m.injected);
                let hidden = privacy.hidden_episode_messages(&*txn, ep_rid, &msgs)?;
                msgs.retain(|m| !hidden.contains(&m.seq));
                let (transcript, turns, said) = format_transcript(&msgs);
                (!transcript.is_empty()).then_some((transcript, turns, said, ep, privacy))
            }
        }
    };

    let Some((transcript, turns, said, episode, privacy)) = read else {
        let l = lease.clone();
        engine.lanes.submit(agent, store.clone(), Priority::Pipeline, move |txn| {
            Ok(txn.finish(l.job, &l.token, &JobOutcome::Done)?)
        })?;
        return Ok(());
    };

    let wait = if curator.state() == "unloaded" {
        wait_until(&said, episode.recorded_at, now)
    } else {
        None
    };
    if let Some(at) = wait {
        engine.lanes.submit(agent, store.clone(), Priority::Pipeline, move |txn| {
            Ok(txn.finish(lease.job, &lease.token, &JobOutcome::Later(at))?)
        })?;
        return Ok(());
    }

    // 2. Run the curator off-transaction on CPU. One that writes gets relevant existing memories
    //    via hybrid retrieval (vector + entity + IDF-FTS + recency); what one that reads keeps
    //    meets the bank in stage consolidate, like any new memory.
    round.conversations += 1;
    let distill_started = Instant::now();
    let mut quotes = vec![];
    let outcome = match curator.read(&listen::said(&said)) {
        Ok(Some(readings)) => {
            quotes = listen::quotes(&said, &readings);
            Ok(quotes.iter().map(|q| remember(q, episode.occurred_at.min(now))).collect())
        }
        Ok(None) => {
            let existing = curator_context::gather(engine, agent, store.as_ref(), now, &transcript, MAX_EXISTING_CONTEXT)?;
            curator.reconcile(&transcript, &existing)
        }
        Err(e) => Err(e),
    };

    let heard = Arc::new(Heard {
        ep_rid,
        episode,
        privacy,
        transcript,
        turns,
        quotes,
        outcome,
        repeats: curator.repeats_itself(),
    });
    let finish_now = engine.now();
    // Reading took long, so its result is not given up because the store is busy at the moment.
    let applied = patiently(|| {
        let (heard, lease, ids) = (heard.clone(), lease.clone(), engine.ids().clone());
        let save = move |txn: &mut dyn WriteTxn| heard.save(txn, &lease, &ids, finish_now);
        Ok(engine.lanes.submit(agent, store.clone(), Priority::Pipeline, save)?.0)
    });
    if applied.is_err() {
        round.failed += 1;
    }
    match applied? {
        Some((lessons, conflicts, superseded)) => {
            let ms = distill_started.elapsed().as_secs_f64() * 1e3;
            engine.telemetry().record_distill(agent, lessons, conflicts, superseded, ms);
            round.memories += lessons;
        }
        None => round.failed += 1,
    }
    Ok(())
}

/// Tries again for some seconds while the store is busy.
fn patiently<T>(mut save: impl FnMut() -> Result<T, ApiError>) -> Result<T, ApiError> {
    for seconds in [1, 2, 4] {
        match save() {
            Err(e) if e.code == ErrorCode::Busy => std::thread::sleep(Duration::from_secs(seconds)),
            done => return done,
        }
    }
    save()
}

/// A conversation that was read, and what the curator made of it.
struct Heard {
    ep_rid: EpisodeRid,
    episode: Episode,
    privacy: Privacy,
    transcript: String,
    turns: Vec<Turn>,
    quotes: Vec<Quote>,
    outcome: Result<Vec<CuratorAction>, String>,
    /// The curator would answer the same if it were asked again.
    repeats: bool,
}

impl Heard {
    /// Applies the validated actions and finishes the lease in one short transaction. The number of memories,
    /// conflicts and replaced memories, or `None` when it failed.
    fn save(
        &self,
        txn: &mut dyn WriteTxn,
        lease: &Lease,
        ids: &Arc<dyn IdSource>,
        now: Millis,
    ) -> Result<Option<(u64, u64, u64)>, ApiError> {
        // Somebody was forgotten while the curator read: what it learned may name them.
        if !self.privacy.is_current(txn)? {
            let fail = jobs::failure(lease, now, "a forget request arrived while the curator read the episode");
            txn.finish(lease.job, &lease.token, &fail)?;
            return Ok(None);
        }
        let actions = match &self.outcome {
            Ok(actions) => actions,
            Err(err) => {
                let fail = if self.repeats {
                    jobs::refusal(err)
                } else {
                    jobs::failure(lease, now, err)
                };
                txn.finish(lease.job, &lease.token, &fail)?;
                return Ok(None);
            }
        };
        if actions.is_empty() {
            txn.finish(lease.job, &lease.token, &JobOutcome::Done)?;
            return Ok(Some((0, 0, 0)));
        }
        let sp = txn.savepoint()?;
        match self.apply(txn, actions, ids, now) {
            // The job was handed on meanwhile, so whoever has it now saves what it learns.
            Ok(_) if !txn.finish(lease.job, &lease.token, &JobOutcome::Done)? => txn.rollback_to(sp)?,
            Ok(report) => {
                let lessons = u64::from(report.added + report.procedures_upserted);
                return Ok(Some((lessons, u64::from(report.conflicts_flagged), u64::from(report.superseded))));
            }
            Err(e) => {
                txn.rollback_to(sp)?;
                txn.finish(lease.job, &lease.token, &jobs::unsaved(lease, now, &e))?;
            }
        }
        Ok(None)
    }

    fn apply(
        &self,
        txn: &mut dyn WriteTxn,
        actions: &[CuratorAction],
        ids: &Arc<dyn IdSource>,
        now: Millis,
    ) -> Result<ReconcileReport, ApiError> {
        let by = Author {
            name: ACTOR,
            session: self.episode.session.as_deref(),
        };
        let report = reconcile::apply_observation_actions(txn, &self.transcript, actions, ids, now, by)?;
        for m in txn.memories(&report.created)? {
            let quoted = self.quotes.iter().find(|q| q.text == m.text);
            let cited = quoted.map_or_else(|| sources(&m.text, &self.turns), |q| q.turns.clone());
            if !cited.is_empty() {
                txn.put_evidence(m.rid, self.ep_rid, &cited)?;
            }
        }
        Ok(report)
    }
}

/// Runs one round for every active agent and hands it to `done` when it took a job or broke off, so that the caller
/// can wake the stage pipeline. A bank that is in trouble does not keep the others waiting. Says whether there was
/// any job that did not break off.
pub fn run_all_agents(engine: &Engine, max_per_agent: usize, mut done: impl FnMut(&AgentId, &Round)) -> Result<bool, ApiError> {
    if engine.curator().filter(|c| c.ready()).is_none() {
        return Ok(false);
    }
    let mut any = false;
    for agent in crate::pipeline::control::all_agents(engine)? {
        let round = run_round(engine, &agent, max_per_agent).unwrap_or_else(|e| Round {
            broken: Some(e),
            ..Default::default()
        });
        any |= round.jobs > 0 && round.broken.is_none();
        if round.jobs > 0 || round.broken.is_some() {
            done(&agent, &round);
        }
    }
    Ok(any)
}

/// Drains all claimable episode distillation jobs for one agent (for tests & explicit flushes).
pub fn distill_pending(engine: &Engine, agent: &AgentId) -> Result<u64, ApiError> {
    let mut total = 0u64;
    for _ in 0..64 {
        let round = run_round(engine, agent, 4)?;
        if let Some(e) = round.broken {
            return Err(e);
        }
        if round.jobs == 0 {
            break;
        }
        total += round.jobs;
    }
    Ok(total)
}
