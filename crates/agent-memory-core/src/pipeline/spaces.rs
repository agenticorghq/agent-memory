//! One embedding space for a bank that programs with different code centres wrote to (AM-ADR-175).
//!
//! Up to `v2.2.0-alpha.5` a program finds a bank's space only by the name that its own centre gives. In a bank that a
//! newer program began it therefore began a second space, and each of the two holds what the other doesn't search.
//! The vectors of both are the same model's and only the codes differ, so no text is encoded again: a round copies the
//! next vectors of the space with this program's centre into the other one, which every program finds, with codes for
//! that centre. Recall searches the first space until all is copied. Then it goes, in one step with its aside space.
//!
//! The spaces say what is left to do, so a restart goes on where it was, and a bank with one space costs a look at them.

use std::sync::Arc;

use crate::engine::Engine;
use crate::error::ApiError;
use crate::model::vectors::{centred_code, ASIDE_SUFFIX};
use crate::runtime::lanes::Priority;
use crate::storage::*;

/// Vectors per round: one lane operation of about 5 ms, so that a save never waits longer.
const BATCH: u32 = 128;

/// Moves one batch; returns how many steps were done (0: the bank has one space).
pub(super) fn run_round(engine: &Engine, agent: &AgentId, store: &Arc<dyn Store>) -> Result<u64, ApiError> {
    let Some(spec) = engine.embedder().map(|e| e.space().clone()) else {
        return Ok(0);
    };
    let spaces = store.read()?.spaces()?;
    let same = |s: &&EmbeddingSpace| spec.matches_model(s);
    if let Some(gone) = spaces.iter().filter(same).find(|s| s.state == SpaceState::Retiring) {
        let id = gone.id;
        engine.lanes.submit(agent, store.clone(), Priority::Maintenance, move |txn| {
            Ok(txn.drop_space(id, BATCH)?)
        })?;
        return Ok(1);
    }
    let own = spec.space_name();
    let mut active = spaces.iter().filter(same).filter(|s| s.state == SpaceState::Active);
    let named = |name: &str| spaces.iter().find(|s| s.state == SpaceState::Active && s.name == name).cloned();
    let (Some(from), Some(to)) = (
        named(&own),
        active.find(|s| s.name != own && !s.name.ends_with(ASIDE_SUFFIX)).cloned(),
    ) else {
        return Ok(0);
    };
    let mut pairs = vec![];
    if let Some(aside) = named(&format!("{own}{ASIDE_SUFFIX}")) {
        let name = format!("{}{ASIDE_SUFFIX}", to.name);
        pairs.push((aside, EmbeddingSpace { name, ..to.clone() }));
    }
    pairs.push((from, to));
    let copied = engine.pipeline.copied(agent);
    let after = move |space: SpaceId| VecRid(copied.get(&space).copied().unwrap_or(0));
    let (step, _) = engine.lanes.submit(agent, store.clone(), Priority::Maintenance, move |txn| {
        for (from, to) in &pairs {
            let rows = txn.vector_rows(from.id, after(from.id), BATCH)?;
            if let Some(last) = rows.last().map(|r| r.rid.0) {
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
    if step.is_none() {
        engine.codes.forget(agent);
    }
    engine.pipeline.set_copied(agent, step);
    Ok(1)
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
