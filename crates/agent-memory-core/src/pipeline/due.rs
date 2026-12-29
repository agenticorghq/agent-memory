//! Which agents have a job whose time has come, without opening the store of one that has nothing to do.
//!
//! A background thread that asks every store once a second keeps all of them open and busy, however quiet
//! they are. Every write goes through the agent's lane ([`Lanes::written`]), so a store that nobody has written
//! to since it was last asked still gives the same answer: the time its next job is ready. Only when agents
//! come, go or come back with another store, which the registry's epoch tells, all are asked again.
//!
//! [`Lanes::written`]: crate::runtime::lanes::Lanes::written

use std::collections::HashMap;
use std::time::Instant;

use crate::engine::Engine;
use crate::error::ApiError;
use crate::runtime::store_manager::RECORD_TTL;
use crate::storage::*;

/// What a store answered, and how often its agent's lane had written before that.
struct Known {
    written: u64,
    next: Option<Millis>,
}

/// One background thread's memory of when each agent next has work for it.
#[derive(Default)]
pub struct Due {
    /// The kinds that `known` is about, and the registry's epoch that it is from.
    of: (Vec<JobKind>, u64),
    known: HashMap<AgentId, Known>,
    /// Every active agent, by id, and when that was read at which epoch.
    agents: Vec<AgentId>,
    read: Option<(u64, Instant)>,
}

impl Due {
    /// Whether the agent has a job of these kinds that can be claimed now. Asking for other kinds than the last
    /// time starts over.
    pub fn is_due(&mut self, engine: &Engine, agent: &AgentId, kinds: &[JobKind]) -> Result<bool, ApiError> {
        let epoch = engine.stores.epoch.get();
        if self.of.0 != kinds || self.of.1 != epoch {
            self.of = (kinds.to_vec(), epoch);
            self.known.clear();
        }
        let now = engine.now();
        // Read first: a write that comes after it is seen the next time.
        let written = engine.lanes.written(agent);
        if let Some(k) = self.known.get(agent).filter(|k| k.written == written) {
            // One that was due may have been taken since, or not: only the store can tell.
            if k.next.is_none_or(|at| at > now) {
                return Ok(false);
            }
        }
        let next = match engine.stores.active(agent)? {
            Some((_, store)) => store.read()?.next_job_at(kinds)?,
            None => None,
        };
        self.known.insert(agent.clone(), Known { written, next });
        Ok(next.is_some_and(|at| at <= now))
    }

    /// Of all active agents, those with a job of these kinds that can be claimed now. A store that cannot be
    /// asked counts as one of them, so that whoever does the work meets the error.
    pub fn agents(&mut self, engine: &Engine, kinds: &[JobKind]) -> Result<Vec<AgentId>, ApiError> {
        let epoch = engine.stores.epoch.get();
        if self.read.is_none_or(|(at, when)| at != epoch || when.elapsed() >= RECORD_TTL) {
            self.agents = super::control::all_agents(engine)?;
            self.read = Some((epoch, Instant::now()));
        }
        let agents = std::mem::take(&mut self.agents);
        let due = agents
            .iter()
            .filter(|a| self.is_due(engine, a, kinds).unwrap_or(true))
            .cloned()
            .collect();
        self.agents = agents;
        Ok(due)
    }
}
