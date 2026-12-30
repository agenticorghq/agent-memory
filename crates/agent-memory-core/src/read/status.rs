//! `status` (interfaces §8.18): for an agent, its store, the pipeline's depth and the server's
//! degraded capabilities; for an admin, the whole server (open stores, the model, warnings such
//! as `pipeline_backlog`).

use agent_memory_proto::v1::{Role, StatusInput, StatusOutput};

use crate::dispatch::{decode_input, Ctx, Output};
use crate::error::ApiError;
use crate::ports::EmbedderState;
use crate::runtime::backpressure;

pub fn handle(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let _: StatusInput = decode_input(input)?;
    let mut out = StatusOutput {
        server: ctx.engine.cfg.server_id.clone(),
        role: if ctx.is_admin() { Role::Admin } else { Role::Agent } as i32,
        ..Default::default()
    };
    let mut warnings = Vec::new();
    let mut text = String::new();
    let mut queue_depth = 0u32;
    let mut scope_agent: Option<String> = None;
    match &ctx.store {
        Some((rec, store)) => {
            let depth = store.read()?.pipeline_depth()?;
            scope_agent = Some(rec.agent.clone());
            out.agent = rec.agent.clone();
            out.store_state = rec.state.word().to_string();
            out.pending = depth.pending_memories.min(u64::from(u32::MAX)) as u32;
            out.dead_jobs = depth.dead_jobs.min(u64::from(u32::MAX)) as u32;
            queue_depth = (depth.ready_jobs + depth.leased_jobs).min(u64::from(u32::MAX)) as u32;
            // The read side effects this agent lost to back-pressure since the engine started.
            out.side_effects_dropped = ctx.engine.side_effects().dropped_of(&rec.agent);
            if backpressure::backlog(&depth, &ctx.engine.cfg.backpressure) {
                warnings.push("pipeline_backlog".to_string());
            }
            if depth.dead_jobs > 0 {
                warnings.push("dead_jobs".to_string());
            }
            text.push_str(&format!(
                "agent {} ({}), {} pending, {} ready jobs, {} running, {} dead\n",
                rec.agent, out.store_state, out.pending, depth.ready_jobs, depth.leased_jobs, depth.dead_jobs
            ));
            if depth.dead_jobs > 0 {
                text.push_str(&format!(
                    "warning: {} jobs failed and are not tried again. After an update or a repair: agent-memoryd maintain requeue --agent-id {}\n",
                    depth.dead_jobs, rec.agent
                ));
            }
        }
        None => text.push_str(&format!("server {}\n", out.server)),
    }
    if out.side_effects_dropped > 0 {
        text.push_str(&format!("{} read side effects dropped\n", out.side_effects_dropped));
    }
    // The server's degraded capabilities.
    match ctx.engine.embedder() {
        None => {
            out.embedder = "none".into();
            out.degraded.push("vector_unavailable".into());
        }
        Some(e) => match e.state() {
            EmbedderState::Ready => out.embedder = "ready".into(),
            EmbedderState::Loading => {
                out.embedder = "loading".into();
                out.degraded.push("vector_loading".into());
            }
            EmbedderState::Unloaded => out.embedder = "unloaded".into(),
            EmbedderState::Missing => {
                out.embedder = "missing".into();
                out.degraded.push("vector_unavailable".into());
            }
            EmbedderState::Downloading { .. } => {
                out.embedder = "downloading".into();
                out.degraded.push("vector_downloading".into());
            }
            EmbedderState::Failed(_) => {
                out.embedder = "failed".into();
                out.degraded.push("vector_unavailable".into());
            }
        },
    }
    if ctx.is_admin() {
        out.open_stores = ctx.engine.open_stores().min(u32::MAX as usize) as u32;
        text.push_str(&format!("{} stores open\n", out.open_stores));
    }
    let missing = ctx.engine.missing_models();
    for m in missing {
        if !out.degraded.iter().any(|d| d == m.degraded) {
            out.degraded.push(m.degraded.to_string());
        }
    }
    let verifier_state = match ctx.engine.verifier() {
        Some(v) => v.state(),
        None if missing.iter().any(|m| m.role == "verifier") => "missing",
        None => "disabled",
    };
    let curator_state = match ctx.engine.curator() {
        Some(c) => c.state(),
        None if missing.iter().any(|m| m.role == "curator") => "missing",
        None => "disabled",
    };
    // Strict tenant scoping: agent callers only ever receive their own agent's metrics (never RSS
    // or server-wide cross-agent aggregates); admin callers receive either the named agent or the
    // full server aggregate including process RSS.
    out.metrics = Some(ctx.engine.telemetry().snapshot(
        scope_agent.as_deref(),
        queue_depth,
        out.dead_jobs,
        verifier_state,
        curator_state,
        ctx.is_admin(),
    ));
    text.push_str(&format!("embedder {}\n", out.embedder));
    if !out.degraded.is_empty() {
        text.push_str(&format!("degraded: {}\n", out.degraded.join(", ")));
    }
    for m in missing {
        text.push_str(&format!("{}\n", m.message));
    }
    let mut o = Output::new(&out);
    o.text = Some(text);
    o.warnings = warnings;
    Ok(o)
}
