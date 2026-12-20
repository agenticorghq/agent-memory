//! Side effects of reads (ingestion §3.8): exposures, use events (`get`) and the `recalled` event.
//!
//! A read hands its effects here after its answer is rendered and never waits: [`SideEffects::push`]
//! only appends to an in-memory buffer. [`apply`] writes an agent's buffer through its lane at the
//! lowest priority, below maintenance, coalesced per memory and kind (a hundred exposures of one
//! memory are one row, a memory opened twice in a batch is two events at the same instant). Past
//! 1,024 buffered effects, or while the agent's lane queue is past 1,024 operations, effects are
//! dropped first and counted. They are durable like any background commit, are never in `ops_log`
//! and never part of an idempotent replay, and never change a read's `revision`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use agent_memory_proto::v1::EventKind;

use crate::engine::Engine;
use crate::error::ApiError;
use crate::model::activation::Use;
use crate::pipeline::decay;
use crate::runtime::lanes::Priority;
use crate::storage::*;

/// Buffered effects (all agents) and queued lane operations past which effects are dropped.
pub const DROP_AT: usize = 1_024;

/// One thing a read leaves behind.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    /// The memory was shown at `rank` (1-based) in `scope` (`t:<trajectory>` or `s:<session>`).
    Exposure { scope: String, rid: MemRid, rank: u32 },
    /// The memory was used or opened.
    Use { rid: MemRid, kind: Use, at: Millis },
    /// A `recall` or `about` answered with these refs (at most 20).
    Recalled {
        refs: Vec<String>,
        query_hash: String,
        session: Option<String>,
        at: Millis,
    },
}

/// The buffer and its counters.
#[derive(Default)]
pub struct SideEffects {
    buf: Mutex<HashMap<AgentId, Vec<Effect>>>,
    dropped: AtomicU64,
    /// Dropped effects by agent (`status` of an agent reports its own).
    dropped_by: Mutex<HashMap<AgentId, u64>>,
    applied: AtomicU64,
}

impl SideEffects {
    /// Queues effects; past [`DROP_AT`] buffered effects they are dropped and counted.
    pub fn push(&self, agent: &AgentId, effects: Vec<Effect>) {
        if effects.is_empty() {
            return;
        }
        let Ok(mut b) = self.buf.lock() else { return };
        let held: usize = b.values().map(Vec::len).sum();
        if held + effects.len() > DROP_AT {
            drop(b);
            self.count_dropped(agent, effects.len());
            return;
        }
        b.entry(agent.clone()).or_default().extend(effects);
    }

    /// Effects dropped under back-pressure since the engine started (`status`).
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// Effects of one agent dropped under back-pressure since the engine started.
    pub fn dropped_of(&self, agent: &AgentId) -> u64 {
        self.dropped_by.lock().ok().and_then(|m| m.get(agent).copied()).unwrap_or(0)
    }

    /// Effects written since the engine started.
    pub fn applied(&self) -> u64 {
        self.applied.load(Ordering::Relaxed)
    }

    /// Agents with buffered effects.
    pub fn agents(&self) -> Vec<AgentId> {
        self.buf.lock().map(|b| b.keys().cloned().collect()).unwrap_or_default()
    }

    /// Clears work belonging to a handle being removed or replaced.
    pub(crate) fn discard(&self, agent: &AgentId) {
        self.take(agent);
        if let Ok(mut dropped) = self.dropped_by.lock() {
            dropped.remove(agent);
        }
    }

    fn take(&self, agent: &AgentId) -> Vec<Effect> {
        self.buf.lock().ok().and_then(|mut b| b.remove(agent)).unwrap_or_default()
    }

    fn count_dropped(&self, agent: &AgentId, n: usize) {
        self.dropped.fetch_add(n as u64, Ordering::Relaxed);
        if let Ok(mut m) = self.dropped_by.lock() {
            *m.entry(agent.clone()).or_default() += n as u64;
        }
    }
}

/// Per-memory and per-kind coalescing: the first exposure of a scope keeps its rank, uses stay in
/// order, one `recalled` event per call.
type Coalesced = (Vec<(String, MemRid, u32)>, Vec<(MemRid, Use, Millis)>, Vec<Effect>);

fn coalesce(effects: Vec<Effect>) -> Coalesced {
    let mut exposures: Vec<(String, MemRid, u32)> = Vec::new();
    let mut uses = Vec::new();
    let mut events = Vec::new();
    for e in effects {
        match e {
            Effect::Exposure { scope, rid, rank } => {
                if !exposures.iter().any(|x| x.0 == scope && x.1 == rid) {
                    exposures.push((scope, rid, rank));
                }
            }
            Effect::Use { rid, kind, at } => uses.push((rid, kind, at)),
            e @ Effect::Recalled { .. } => events.push(e),
        }
    }
    (exposures, uses, events)
}

/// Chunk size for sliced side-effect application so foreground writes wait at most one short slice.
const SLICE_CHUNK: usize = 16;

enum Chunk {
    Exposures(String, Vec<(MemRid, u32)>),
    Uses(Vec<(MemRid, Use, Millis)>),
    Events(Vec<Effect>),
}

/// Writes one agent's buffered effects through its lane at the lowest priority, sliced into short
/// chunks so foreground writes never wait behind a large side-effect flush. Returns how many
/// effects were written (0: nothing buffered, or dropped under back-pressure).
pub fn apply(engine: &Engine, agent: &AgentId) -> Result<usize, ApiError> {
    let effects = engine.side_effects.take(agent);
    if effects.is_empty() {
        return Ok(0);
    }
    let Some((_, store)) = engine.stores.active(agent)? else {
        return Ok(0);
    };
    if engine.lanes.queued(agent) > DROP_AT {
        engine.side_effects.count_dropped(agent, effects.len());
        return Ok(0);
    }
    let n = effects.len();
    let (exposures, uses, events) = coalesce(effects);
    let mut chunks = Vec::new();
    let mut by_scope: HashMap<String, Vec<(MemRid, u32)>> = HashMap::new();
    for (scope, rid, rank) in exposures {
        by_scope.entry(scope).or_default().push((rid, rank));
    }
    for (scope, rows) in by_scope {
        for part in rows.chunks(SLICE_CHUNK) {
            chunks.push(Chunk::Exposures(scope.clone(), part.to_vec()));
        }
    }
    for part in uses.chunks(SLICE_CHUNK) {
        chunks.push(Chunk::Uses(part.to_vec()));
    }
    for part in events.chunks(SLICE_CHUNK) {
        chunks.push(Chunk::Events(part.to_vec()));
    }
    let now = engine.now();
    let result = engine
        .lanes
        .submit_sliced(agent, store, Priority::SideEffect, chunks, move |txn, chunk| {
            let mut moved = Vec::new();
            match chunk {
                Chunk::Exposures(scope, rows) => {
                    txn.log_exposures(&ExposureScope(scope), &rows, now)?;
                }
                Chunk::Uses(rows) => {
                    for (rid, kind, at) in rows {
                        let Some(m) = txn.memories(&[rid])?.into_iter().next() else {
                            continue;
                        };
                        let mut act = txn.activations(&[rid])?.into_iter().next().map(|a| a.1).unwrap_or_default();
                        if act.events.is_empty() {
                            act.record(m.recorded_at, Use::Creation);
                        }
                        let pinned = txn.pinned(&[rid], now)?.contains(&rid);
                        if decay::record_use(txn, &m, act, kind, at.max(m.recorded_at), pinned)? {
                            moved.push(rid);
                        }
                    }
                }
                Chunk::Events(rows) => {
                    for e in rows {
                        if let Effect::Recalled {
                            refs,
                            query_hash,
                            session,
                            at,
                        } = e
                        {
                            txn.append_events(&[NewEvent {
                                at,
                                kind: EventKind::Recalled as i32,
                                subject: format!("s:{}", session.clone().unwrap_or_default()),
                                session,
                                data: vec![("refs".into(), refs.join(" ")), ("query".into(), query_hash)],
                            }])?;
                        }
                    }
                }
            }
            Ok(moved)
        });
    match result {
        Ok((chunks_moved, _)) => {
            let moved: Vec<MemRid> = chunks_moved.into_iter().flatten().collect();
            engine.codes.changed(agent, &moved);
            engine.side_effects.applied.fetch_add(n as u64, Ordering::Relaxed);
            Ok(n)
        }
        // A full lane: the effects are dropped, never retried (they cost a little utility only).
        Err(e) if e.code == agent_memory_proto::v1::ErrorCode::Busy => {
            engine.side_effects.count_dropped(agent, n);
            Ok(0)
        }
        Err(e) => Err(e),
    }
}

/// Applies every agent's buffer; returns how many effects were written.
pub fn apply_all(engine: &Engine) -> usize {
    engine.side_effects.agents().iter().map(|a| apply(engine, a).unwrap_or(0)).sum()
}
