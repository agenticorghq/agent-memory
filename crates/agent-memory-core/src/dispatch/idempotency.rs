//! Idempotency (interfaces §3.1, ingestion §3.7): per caller (credential, agent store) and key,
//! a repeat within 24 h with the same input hash returns the stored response; another hash answers
//! `conflict`; refused and dry-run calls are not stored. The check and the store happen inside the
//! agent's writer lane, so two concurrent repeats cannot both write.

use agent_memory_proto::v1::{RequestMeta, ResponseStatus};
use prost::Message;

use super::{Ctx, Output};
use crate::error::ApiError;
use crate::runtime::lanes::Priority;
use crate::storage::{OpsEntry, Revision, WriteTxn};

/// The replay window.
pub const WINDOW_MS: i64 = 24 * 3600 * 1000;

/// blake3 of the operation, its canonical input and the metadata that shapes the write
/// (`session`, `trajectory`, `workspace`, `act_as`, `content_trust`, `attribution`; not `render`,
/// `deadline_ms` or `dry_run`).
pub fn input_hash(op: &str, input: &[u8], meta: &RequestMeta) -> String {
    let shaping = RequestMeta {
        session: meta.session.clone(),
        trajectory: meta.trajectory.clone(),
        workspace: meta.workspace.clone(),
        act_as: meta.act_as,
        content_trust: meta.content_trust,
        attribution: meta.attribution.clone(),
        ..Default::default()
    }
    .encode_to_vec();
    let mut h = blake3::Hasher::new();
    for part in [op.as_bytes(), input, &shaping] {
        h.update(&(part.len() as u64).to_be_bytes());
        h.update(part);
    }
    h.finalize().to_hex().to_string()
}

/// What a write operation did inside the lane.
pub struct Done {
    /// The encoded `XOutput`.
    pub data: Vec<u8>,
    /// Ids of the objects it changed (for `ops_log`; never content).
    pub affected: Vec<String>,
}

/// How the write ended.
pub enum Applied {
    Fresh(Vec<u8>),
    Replayed(Vec<u8>),
    DryRun(Vec<u8>),
}

impl Applied {
    pub fn data(&self) -> &[u8] {
        match self {
            Applied::Fresh(d) | Applied::Replayed(d) | Applied::DryRun(d) => d,
        }
    }

    /// The handler's output with the status this ending implies.
    pub fn output(self, revision: Revision) -> Output {
        let status = matches!(self, Applied::DryRun(_)).then_some(ResponseStatus::DryRun);
        let data = match self {
            Applied::Fresh(d) | Applied::Replayed(d) | Applied::DryRun(d) => d,
        };
        Output {
            data,
            status,
            revision: Some(revision.0),
            ..Default::default()
        }
    }
}

/// Whether this call was already answered, so that [`write`] only repeats the answer: worth asking before work that
/// takes long.
pub fn answered(ctx: &Ctx) -> Result<bool, ApiError> {
    let key = &ctx.meta.idempotency_key;
    if key.is_empty() || ctx.meta.dry_run {
        return Ok(false);
    }
    let stored = ctx.store()?.read()?.idempotent_response(&ctx.caller.credential, key)?;
    Ok(stored.is_some_and(|s| ctx.now - s.at < WINDOW_MS))
}

/// Runs a store write in the bound agent's lane with idempotency, dry-run and `ops_log`.
pub fn write<F>(ctx: &Ctx, priority: Priority, f: F) -> Result<(Applied, Revision), ApiError>
where
    F: FnOnce(&mut dyn WriteTxn) -> Result<Done, ApiError> + Send + 'static,
{
    let agent = ctx.agent()?.clone();
    let store = ctx.store()?.clone();
    write_in(ctx, &agent, store, priority, f)
}

/// [`write`] in a named agent's store (P1b B5: a fan-out call writes to each listed agent in its
/// own lane, with the call's idempotency key kept per store).
pub fn write_in<F>(
    ctx: &Ctx,
    agent: &crate::storage::AgentId,
    store: std::sync::Arc<dyn crate::storage::Store>,
    priority: Priority,
    f: F,
) -> Result<(Applied, Revision), ApiError>
where
    F: FnOnce(&mut dyn WriteTxn) -> Result<Done, ApiError> + Send + 'static,
{
    let agent = agent.clone();
    let dry_run = ctx.meta.dry_run;
    let key = Some(ctx.meta.idempotency_key.clone()).filter(|k| !k.is_empty() && !dry_run);
    let hash = ctx.input_hash.clone();
    if key.is_some() && hash.is_none() {
        return Err(ApiError::internal("a write without an input hash"));
    }
    let caller = ctx.caller.credential.clone();
    let now = ctx.now;
    let op = ctx.spec.cli.to_string();
    let session = ctx.session_id();
    let ((applied, affected), revision) = ctx.engine.lanes.submit(&agent, store, priority, move |txn| {
        if let (Some(key), Some(hash)) = (&key, &hash) {
            if let Some(stored) = txn.idempotent_response(&caller, key)? {
                if now - stored.at < WINDOW_MS {
                    if &stored.input_hash == hash {
                        return Ok((Applied::Replayed(stored.response), vec![]));
                    }
                    return Err(ApiError::conflict("the idempotency key was used with another input").field("meta.idempotency_key"));
                }
                // The replay window ended: free the key so it can be used again (ops_idem is unique).
                txn.clear_idempotency(&caller, key)?;
            }
        }
        let sp = if dry_run { Some(txn.savepoint()?) } else { None };
        let done = f(txn)?;
        if let Some(sp) = sp {
            txn.rollback_to(sp)?;
            return Ok((Applied::DryRun(done.data), vec![]));
        }
        txn.append_ops(&OpsEntry {
            at: now,
            op,
            caller,
            session,
            affected: done.affected.clone(),
            idempotency_key: key,
            input_hash: hash,
            result: "ok".into(),
            response: Some(done.data.clone()),
        })?;
        Ok((Applied::Fresh(done.data), done.affected))
    })?;
    // The resident code index refreshes the flags of what the write touched (storage §10.3).
    ctx.engine.codes.changed_ids(&agent, &affected);
    Ok((applied, revision))
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_memory_proto::v1::{Render, Session};

    #[test]
    fn hash_covers_input_and_shaping_meta_only() {
        let m = RequestMeta {
            session: Some(Session {
                id: "s".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let a = input_hash("Remember", b"x", &m);
        assert_eq!(
            a,
            input_hash(
                "Remember",
                b"x",
                &RequestMeta {
                    render: Some(Render::Text as i32),
                    deadline_ms: Some(5),
                    ..m.clone()
                }
            )
        );
        assert_ne!(a, input_hash("Remember", b"y", &m));
        assert_ne!(a, input_hash("Forget", b"x", &m));
        assert_ne!(a, input_hash("Remember", b"x", &RequestMeta::default()));
    }
}
