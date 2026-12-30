//! One embedding space for a bank that programs with different code centres wrote to (AM-ADR-178).
//!
//! Up to `v2.2.0-alpha.5` a program finds a bank's space only by the name that its own centre gives. In a bank that a
//! newer program began it therefore began a second space, and each of the two holds what the other doesn't search.
//! The vectors of both are the same model's and only the codes differ, so no text is encoded again: a round copies the
//! next vectors of the space that Recall searches into the other one, with codes for that one's centre, which every
//! program finds. Recall searches the first space until all is copied. Then it goes, in one step with its aside space.
//!
//! The spaces say what is left to do, so a restart goes on (what is copied already is passed quickly), and a bank with
//! one space costs a look at them. A worker pauses after each step for 19 times as long as it took, so that others
//! hardly notice.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::engine::Engine;
use crate::error::ApiError;
use crate::model::vectors::{centred_code, ASIDE_SUFFIX};
use crate::runtime::lanes::Priority;
use crate::storage::*;

/// Vectors per step: one lane operation of a few milliseconds, so that a save never waits longer.
const BATCH: u32 = 128;
/// Batches that a step passes if all of their vectors were copied before a restart.
const PASS: u32 = 8;
/// How many times as long as a step the pause after it takes, and its shortest and longest length.
const PAUSE: u32 = 19;
const MIN_PAUSE: Duration = Duration::from_millis(20);
const MAX_PAUSE: Duration = Duration::from_secs(5);

/// What this process knows of the moves that are under way.
#[derive(Debug, Default)]
pub(crate) struct Moves {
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
        let next = after + (took * PAUSE).clamp(MIN_PAUSE, MAX_PAUSE);
        self.last = Some(next);
        self.turns.insert(agent.clone(), next);
        next
    }
}

/// A worker's step, if it is the agent's turn; returns when the next one is (`None`: the bank has one space).
pub(crate) fn turn(engine: &Engine, agent: &AgentId) -> Result<Option<Instant>, ApiError> {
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
    let gone = spaces.iter().find(|s| s.state == SpaceState::Retiring && spec.matches_model(s));
    if let Some(gone) = gone.map(|s| s.id) {
        engine.lanes.submit(agent, store.clone(), Priority::Maintenance, move |txn| {
            Ok(txn.drop_space(gone, BATCH)?)
        })?;
        return Ok(true);
    }
    let Some(from) = spec.find_space(&spaces, false).cloned() else {
        return Ok(false);
    };
    let mut others = spaces.iter().filter(|s| s.id != from.id && s.is_main() && spec.matches_model(s));
    let Some(to) = others.next().cloned() else {
        return Ok(false);
    };
    let aside = |s: &EmbeddingSpace| format!("{}{ASIDE_SUFFIX}", s.name);
    let mut pairs = vec![];
    if let Some(asides) = spaces.iter().find(|s| s.state == SpaceState::Active && s.name == aside(&from)) {
        let name = aside(&to);
        pairs.push((asides.clone(), EmbeddingSpace { name, ..to.clone() }));
    }
    pairs.push((from, to));
    let mut copied = engine.pipeline.moves().copied.get(&record.id).cloned().unwrap_or_default();
    let (copied, _) = engine.lanes.submit(agent, store.clone(), Priority::Maintenance, move |txn| {
        for (from, to) in &pairs {
            // The copies have the higher row ids. Without one the bank was emptied, and row ids started over.
            if let Some(after) = copied.get(&from.id).copied() {
                let space = txn.put_space(to)?;
                if txn.vector_rows(space, after, 1)?.is_empty() {
                    copied.remove(&from.id);
                }
            }
            for pass in 1.. {
                let after = copied.get(&from.id).copied().unwrap_or(VecRid(0));
                let rows = txn.vector_rows(from.id, after, BATCH)?;
                let Some(last) = rows.last().map(|r| r.rid) else {
                    break;
                };
                copied.insert(from.id, last);
                if copy(txn, to, rows)? || pass == PASS {
                    return Ok(Some(copied));
                }
            }
        }
        // Nothing came in since: from here on, this program finds the other space by its model.
        for (from, _) in &pairs {
            txn.drop_space(from.id, 0)?;
        }
        Ok(None)
    })?;
    let mut moves = engine.pipeline.moves();
    if let Some(copied) = copied {
        moves.copied.insert(record.id, copied);
    } else {
        moves.copied.remove(&record.id);
        drop(moves);
        engine.codes.forget(agent);
    }
    Ok(true)
}

/// Writes `rows` into `to`, except where it has a newer vector of the memory: a row id tells which one came later.
/// Returns whether any was written.
fn copy(txn: &mut dyn WriteTxn, to: &EmbeddingSpace, rows: Vec<VectorRow>) -> Result<bool, ApiError> {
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
    Ok(!writes.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_steps_of_all_agents_follow_each_other_with_pauses() {
        let (mut moves, now) = (Moves::default(), Instant::now());
        let ms = Duration::from_millis;
        let (a, b) = ("a".to_string(), "b".to_string());
        assert_eq!(moves.pause(&a, ms(10), now), now + ms(190));
        assert_eq!(moves.pause(&b, ms(1), now), now + ms(210), "after the other's turn");
        assert_eq!(moves.pause(&a, ms(10), now + ms(500)), now + ms(690));
        assert_eq!(
            moves.pause(&a, ms(60_000), now + ms(1_000)),
            now + ms(6_000),
            "it waited for the lane"
        );
    }
}
