//! Read-after-write control for tests and the bench (plan §2.2, AM-ADR-53): `pause` holds every
//! stage job after intake; `drain` runs an agent's jobs until every memory is consolidated (or the
//! deadline passes) and reports what is still pending. Never on the wire; the trait is compiled
//! only with the `testkit` feature.

use std::time::Instant;

use crate::engine::Engine;
use crate::error::ApiError;
use crate::storage::{AgentId, AgentState};

/// What a drain did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DrainReport {
    pub jobs_run: u64,
    /// Agents with memories still not consolidated, and how many.
    pub pending: Vec<(AgentId, u64)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum DrainError {
    /// The deadline passed; the report says what is still pending.
    Deadline(DrainReport),
    Failed(ApiError),
}

impl std::fmt::Display for DrainError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DrainError::Deadline(r) => write!(f, "drain deadline passed with {} agents pending", r.pending.len()),
            DrainError::Failed(e) => write!(f, "drain failed: {e}"),
        }
    }
}

/// The testkit's pipeline control.
#[cfg(feature = "testkit")]
pub trait PipelineControl {
    fn pause(&self, agent: Option<&AgentId>);
    fn resume(&self, agent: Option<&AgentId>);
    fn drain(&self, agent: Option<&AgentId>, deadline: Instant) -> Result<DrainReport, DrainError>;
    /// The sleep cycle on demand (the harness calls it after the virtual clock advances): the
    /// backfill of appraisal and the decay sweep, then the buffered side effects of reads.
    fn sleep(&self, agent: Option<&AgentId>) -> Result<(), DrainError>;
}

#[cfg(feature = "testkit")]
impl PipelineControl for Engine {
    fn pause(&self, agent: Option<&AgentId>) {
        self.pipeline.set(agent, true);
    }

    fn resume(&self, agent: Option<&AgentId>) {
        self.pipeline.set(agent, false);
    }

    fn drain(&self, agent: Option<&AgentId>, deadline: Instant) -> Result<DrainReport, DrainError> {
        drain(self, agent, deadline)
    }

    fn sleep(&self, agent: Option<&AgentId>) -> Result<(), DrainError> {
        let agents: Vec<AgentId> = match agent {
            Some(a) => vec![a.clone()],
            None => all_agents(self).map_err(DrainError::Failed)?,
        };
        for a in &agents {
            crate::runtime::side_effects::apply(self, a).map_err(DrainError::Failed)?;
            super::decay::sleep_cycle(self, a).map_err(DrainError::Failed)?;
        }
        Ok(())
    }
}

/// Drains one agent or every active agent; a drain is an explicit barrier and runs even while
/// the pipeline is paused (the pause stays in force for later writes).
pub fn drain(engine: &Engine, agent: Option<&AgentId>, deadline: Instant) -> Result<DrainReport, DrainError> {
    let agents: Vec<AgentId> = match agent {
        Some(a) => vec![a.clone()],
        None => all_agents(engine).map_err(DrainError::Failed)?,
    };
    let mut report = DrainReport::default();
    for a in &agents {
        loop {
            let ran = super::run_pending(engine, a, true).map_err(DrainError::Failed)?;
            report.jobs_run += ran;
            if ran == 0 || Instant::now() >= deadline {
                break;
            }
        }
        // The read side effects waiting for this agent are written with the barrier.
        crate::runtime::side_effects::apply(engine, a).map_err(DrainError::Failed)?;
        if let Some((_, store)) = engine.stores.active(a).map_err(DrainError::Failed)? {
            let depth = store
                .read()
                .and_then(|r| r.pipeline_depth())
                .map_err(|e| DrainError::Failed(e.into()))?;
            if depth.pending_memories > 0 {
                report.pending.push((a.clone(), depth.pending_memories));
            }
        }
    }
    if !report.pending.is_empty() && Instant::now() >= deadline {
        return Err(DrainError::Deadline(report));
    }
    Ok(report)
}

pub(crate) fn all_agents(engine: &Engine) -> Result<Vec<AgentId>, ApiError> {
    let registry = engine.stores.backend().registry();
    let mut out = Vec::new();
    let mut after: Option<AgentId> = None;
    loop {
        let page = registry.stores(after.as_ref(), 500)?;
        let Some(last) = page.last().map(|r| r.agent.clone()) else { break };
        out.extend(page.into_iter().filter(|r| r.state == AgentState::Active).map(|r| r.agent));
        after = Some(last);
    }
    Ok(out)
}
