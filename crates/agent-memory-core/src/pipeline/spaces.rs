//! One embedding space for a bank that programs with different code centres wrote to (AM-ADR-176).
//!
//! Up to `v2.2.0-alpha.5` a program finds a bank's space only by the name that its own centre gives. In a bank that a
//! newer program began it therefore began a second space, and each of the two holds what the other doesn't search.
//! The vectors of both are the same model's and only the codes differ, so no text is encoded again: a round copies the
//! next vectors of the space with this program's centre into the other one, which every program finds, with codes for
//! that centre. Recall searches the first space until all is copied. Then it goes, in one step with its aside space.
//!
//! The spaces say what is left to do, so a restart goes on where it was, and a bank with one space costs a look at them.
//! A worker pauses after each step for nine times as long as it took, so that others hardly notice.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::engine::Engine;
use crate::error::ApiError;
use crate::model::vectors::{centred_code, ASIDE_SUFFIX};
use crate::runtime::lanes::Priority;
use crate::storage::*;

/// Vectors per step: one lane operation of a few milliseconds, so that a save never waits longer.
const BATCH: u32 = 128;
/// How many times as long as a step the pause after it takes, and its least length.
const PAUSE: u32 = 9;
const MIN_PAUSE: Duration = Duration::from_millis(20);

/// What this process knows of the moves that are under way.
#[derive(Debug, Default)]
pub(super) struct Moves {
    /// The last vector copied of each space. By store, since an agent can get another one.
    copied: HashMap<StoreId, HashMap<SpaceId, VecRid>>,
    /// When each agent takes its next step.
    turns: HashMap<AgentId, Instant>,
    /// The last of these turns.
    last: Option<Instant>,
}

impl Moves {
    /// The agent's next turn, after a step that took until `now`. The turns of all agents follow each other with a
    /// pause between them, so that many moves take no more of the machine than one.
    fn pause(&mut self, agent: &AgentId, took: Duration, now: Instant) -> Instant {
        let after = self.last.map_or(now, |last| last.max(now));
        let next = after + (took * PAUSE).max(MIN_PAUSE);
        self.last = Some(next);
        self.turns.insert(agent.clone(), next);
        next
    }
}

/// A worker's step, if it is the agent's turn; returns when the next one is (`None`: the bank has one space).
pub(super) fn turn(engine: &Engine, agent: &AgentId) -> Result<Option<Instant>, ApiError> {
    if engine.pipeline.is_paused(agent) {
        return Ok(None);
    }
    let start = Instant::now();
    let next = engine.pipeline.moves().turns.get(agent).copied();
    if next.is_some_and(|at| at > start) {
        return Ok(next);
    }
    let moved = step(engine, agent)?;
    let mut moves = engine.pipeline.moves();
    if moved {
        return Ok(Some(moves.pause(agent, start.elapsed(), Instant::now())));
    }
    moves.turns.remove(agent);
    Ok(None)
}

/// Copies or deletes one batch; `false`: the bank has one space.
pub(super) fn step(engine: &Engine, agent: &AgentId) -> Result<bool, ApiError> {
    let (Some(spec), Some((record, store))) = (engine.embedder().map(|e| e.space().clone()), engine.stores.active(agent)?) else {
        return Ok(false);
    };
    let spaces = store.read()?.spaces()?;
    let same = |s: &&EmbeddingSpace| spec.matches_model(s);
    if let Some(gone) = spaces.iter().filter(same).find(|s| s.state == SpaceState::Retiring) {
        let gone = gone.id;
        engine.lanes.submit(agent, store.clone(), Priority::Maintenance, move |txn| {
            Ok(txn.drop_space(gone, BATCH)?)
        })?;
        return Ok(true);
    }
    let own = spec.space_name();
    let mut active = spaces.iter().filter(same).filter(|s| s.state == SpaceState::Active);
    let named = |name: &str| spaces.iter().find(|s| s.state == SpaceState::Active && s.name == name).cloned();
    let (Some(from), Some(to)) = (
        named(&own),
        active.find(|s| s.name != own && !s.name.ends_with(ASIDE_SUFFIX)).cloned(),
    ) else {
        return Ok(false);
    };
    let mut pairs = vec![];
    if let Some(aside) = named(&format!("{own}{ASIDE_SUFFIX}")) {
        let name = format!("{}{ASIDE_SUFFIX}", to.name);
        pairs.push((aside, EmbeddingSpace { name, ..to.clone() }));
    }
    pairs.push((from, to));
    let copied = engine.pipeline.moves().copied.get(&record.id).cloned().unwrap_or_default();
    let (last, _) = engine.lanes.submit(agent, store.clone(), Priority::Maintenance, move |txn| {
        for (from, to) in &pairs {
            let mut after = copied.get(&from.id).copied().unwrap_or(VecRid(0));
            // The copies have the higher row ids. Without one the bank was emptied, and row ids started over.
            if after > VecRid(0) {
                let space = txn.put_space(to)?;
                if txn.vector_rows(space, after, 1)?.is_empty() {
                    after = VecRid(0);
                }
            }
            let rows = txn.vector_rows(from.id, after, BATCH)?;
            if let Some(last) = rows.last().map(|r| r.rid) {
                copy(txn, to, rows)?;
                return Ok(Some((from.id, last)));
            }
        }
        // Nothing came in since: from here on, this program finds the other space by its model.
        for (from, _) in &pairs {
            txn.drop_space(from.id, 0)?;
        }
        Ok(None)
    })?;
    let mut moves = engine.pipeline.moves();
    if let Some((space, last)) = last {
        moves.copied.entry(record.id).or_default().insert(space, last);
    } else {
        moves.copied.remove(&record.id);
        drop(moves);
        engine.codes.forget(agent);
    }
    Ok(true)
}

/// Writes `rows` into `to`, except where it has a newer vector of the memory: a row id tells which one came later.
fn copy(txn: &mut dyn WriteTxn, to: &EmbeddingSpace, rows: Vec<VectorRow>) -> Result<(), ApiError> {
    let space = txn.put_space(to)?;
    let memories: Vec<MemRid> = rows.iter().map(|r| r.memory).collect();
    let have = txn.codes_of(space, &memories)?;
    let older = rows
        .into_iter()
        .filter(|r| !have.iter().any(|(m, code)| *m == r.memory && code.rid > r.rid));
    let writes: Vec<VectorWrite> = older
        .map(|r| VectorWrite {
            memory: r.memory,
            code: centred_code(&r.vec, &to.code_center),
            vec: r.vec,
        })
        .collect();
    txn.put_vectors(space, &writes)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_steps_of_all_agents_follow_each_other_with_pauses() {
        let (mut moves, now) = (Moves::default(), Instant::now());
        let ms = Duration::from_millis;
        let (a, b) = ("a".to_string(), "b".to_string());
        assert_eq!(moves.pause(&a, ms(10), now), now + ms(90));
        assert_eq!(moves.pause(&b, ms(1), now), now + ms(110), "after the other's turn");
        assert_eq!(moves.pause(&a, ms(10), now + ms(500)), now + ms(590));
    }
}
