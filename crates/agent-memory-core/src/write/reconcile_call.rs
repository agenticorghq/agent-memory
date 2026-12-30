//! The `Reconcile` call: an agent hands over an observation, and the curator settles what it means for the bank. One
//! that writes well says what to change. For any other the words are kept as they came, and stage consolidate
//! compares them with the bank.

use std::sync::Arc;

use agent_memory_proto::v1::{ReconcileInput, ReconcileOutput, RememberInput};
use prost::Message;

use crate::dispatch::idempotency::{self, Done};
use crate::dispatch::{Ctx, Output};
use crate::error::ApiError;
use crate::model::memory::Origin;
use crate::ports::CuratorAction;
use crate::runtime::backpressure::{self, WriteClass};
use crate::runtime::lanes::Priority;

use super::intake;
use super::reconcile::{apply_observation_actions, Author};

/// Asks the curator outside any write transaction, then commits all validated actions atomically with full
/// idempotency support.
pub fn handle(ctx: &mut Ctx, raw: &[u8]) -> Result<Output, ApiError> {
    let inp: ReconcileInput = crate::dispatch::decode_input(raw)?;
    ctx.set_input(&inp);
    let text = inp.text.trim();
    if text.is_empty() || text.len() > 32 * 1024 {
        return Err(ApiError::invalid("text", "text must be 1 to 32768 bytes"));
    }
    let Some(curator) = ctx.engine.curator().filter(|c| c.ready()) else {
        return Err(ApiError::unsupported(
            "no memory curator is configured on this server (set [curator] mode = \"local\" or \"command\")",
        ));
    };
    if !curator.writes() {
        return keep(ctx, text);
    }
    let red = crate::redact::redact(text);
    let redactions = red.redactions;
    let redacted = red.text;
    let text = redacted.as_str();
    let max_existing = inp.max_neighbors.unwrap_or(24).clamp(1, 64) as usize;
    let agent = ctx.agent()?.clone();
    let store = ctx.store()?.clone();
    let now = ctx.now;
    // A caller that stopped waiting asks again with the same key.
    let actions = if idempotency::answered(ctx)? {
        vec![]
    } else {
        let existing = crate::read::curator_context::gather(ctx.engine, &agent, store.as_ref(), now, text, max_existing)?;
        curator
            .reconcile(text, &existing)
            .map_err(|e| ApiError::internal(format!("curator: {e}")))?
    };

    if ctx.meta.dry_run {
        let mut preview = ReconcileOutput::default();
        for a in &actions {
            match a {
                CuratorAction::Add { .. } => preview.added += 1,
                CuratorAction::Supersede { .. } => preview.superseded += 1,
                CuratorAction::FlagConflict { .. } => preview.conflicts_flagged += 1,
                CuratorAction::UpdateRelationship { .. } => preview.relationships_updated += 1,
                CuratorAction::ProposeIdentity { .. } => preview.identity_proposed += 1,
                CuratorAction::UpsertProcedure { .. } => preview.procedures_upserted += 1,
            }
        }
        preview.text = format_reconcile_text(&preview, true, redactions);
        let mut out = Output::new(&preview);
        out.text = Some(preview.text);
        if redactions > 0 {
            out.warnings.push(crate::redact::notice(redactions));
        }
        return Ok(out);
    }

    let ids = ctx.engine.ids().clone();
    let obs_owned = text.to_string();
    let actor = format!("curator:{}", ctx.caller.credential);
    let session = ctx.session_write()?;
    let recorded = Arc::new(std::sync::Mutex::new((0u64, 0u64)));
    let recorded_inner = recorded.clone();
    let (applied, revision) = idempotency::write(ctx, Priority::Foreground, move |txn| {
        if let Some(s) = &session {
            crate::write::threads::upsert(txn, s)?;
        }
        let by = Author {
            name: &actor,
            session: session.as_ref().map(|s| s.id.as_str()),
        };
        let rep = apply_observation_actions(txn, &obs_owned, &actions, &ids, now, by)?;
        if let Ok(mut g) = recorded_inner.lock() {
            *g = (u64::from(rep.conflicts_flagged), u64::from(rep.superseded));
        }
        let mut out = ReconcileOutput {
            added: rep.added,
            superseded: rep.superseded,
            conflicts_flagged: rep.conflicts_flagged,
            relationships_updated: rep.relationships_updated,
            identity_proposed: rep.identity_proposed,
            procedures_upserted: rep.procedures_upserted,
            rejected: rep.rejected,
            refs: rep.refs.clone(),
            text: String::new(),
        };
        out.text = format_reconcile_text(&out, false, redactions);
        Ok(Done {
            data: out.encode_to_vec(),
            affected: rep.refs,
        })
    })?;
    if let Ok(g) = recorded.lock() {
        if g.0 > 0 || g.1 > 0 {
            ctx.engine.telemetry().record_curation(&agent, g.0, g.1);
        }
    }
    let mut out = applied.output(revision);
    if let Ok(decoded) = ReconcileOutput::decode(out.data.as_slice()) {
        out.text = Some(decoded.text);
    }
    if redactions > 0 {
        out.warnings.push(crate::redact::notice(redactions));
    }
    Ok(out)
}

/// Saves what a curator was told that is not fit to write: the caller's own words, as `Remember` does. Stage
/// consolidate finds out what they mean for older memories.
fn keep(ctx: &mut Ctx, text: &str) -> Result<Output, ApiError> {
    backpressure::admit(ctx, WriteClass::Remember)?;
    let input = RememberInput {
        text: text.into(),
        ..Default::default()
    };
    let mut told = intake::prepare(ctx, &input, Origin::Remember, None, "")?;
    let redactions = told.redactions;
    told.memory.memory.created_by = format!("curator:{}", ctx.caller.credential);
    let (now, dry_run) = (ctx.now, ctx.meta.dry_run);
    let (applied, revision) = idempotency::write(ctx, Priority::Foreground, move |txn| {
        let (written, ..) = intake::apply(txn, told, now)?;
        let mut out = ReconcileOutput {
            added: 1,
            refs: vec![written.r#ref],
            ..Default::default()
        };
        out.text = format_reconcile_text(&out, dry_run, redactions);
        Ok(Done {
            data: out.encode_to_vec(),
            affected: out.refs,
        })
    })?;
    let mut out = applied.output(revision);
    out.text = ReconcileOutput::decode(out.data.as_slice()).ok().map(|o| o.text);
    if redactions > 0 {
        out.warnings.push(crate::redact::notice(redactions));
    }
    Ok(out)
}

fn format_reconcile_text(o: &ReconcileOutput, dry_run: bool, redactions: u32) -> String {
    let prefix = if dry_run { "dry-run" } else { "ok" };
    let refs = if o.refs.is_empty() {
        String::new()
    } else {
        format!(" refs=[{}]", o.refs.join(", "))
    };
    let mut text = format!(
        "{prefix} added={} superseded={} conflicts={} procedures={} relationships={} identity={} rejected={}{refs}\n",
        o.added, o.superseded, o.conflicts_flagged, o.procedures_upserted, o.relationships_updated, o.identity_proposed, o.rejected,
    );
    if redactions > 0 {
        text.push_str(&crate::redact::notice(redactions));
        text.push('\n');
    }
    text
}
