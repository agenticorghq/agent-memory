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
    match &ctx.store {
        Some((rec, store)) => {
            let depth = store.read()?.pipeline_depth()?;
            out.agent = rec.agent.clone();
            out.store_state = rec.state.word().to_string();
            out.pending = depth.pending_memories.min(u64::from(u32::MAX)) as u32;
            out.dead_jobs = depth.dead_jobs.min(u64::from(u32::MAX)) as u32;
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
    text.push_str(&format!("embedder {}\n", out.embedder));
    if !out.degraded.is_empty() {
        text.push_str(&format!("degraded: {}\n", out.degraded.join(", ")));
    }
    let mut o = Output::new(&out);
    o.text = Some(text);
    o.warnings = warnings;
    Ok(o)
}
