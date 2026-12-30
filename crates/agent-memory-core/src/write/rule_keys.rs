//! Rules by key across agents (interfaces §8.9, storage §12.3, P1b B5): `rule apply` upserts the
//! same rule by its key into each listed agent's store, each through that store's own lane;
//! `rule retract --key` retracts the key's current rule in the listed agents or in every store
//! `rule_index` says holds it. Results are per agent: one agent's failure never stops the others.
//!
//! The registry's `rule_index` is written before a store write (it may over-approximate and
//! never misses a store that holds the key) and cleaned after a retraction or a failed first write.

use agent_memory_proto::v1::{AgentResult, EventKind, RuleApplyInput, RuleApplyOutput, RuleRetractInput, RuleRetractOutput};
use prost::Message;

use super::rules::{draft, place, Draft};
use crate::dispatch::idempotency::{self, Done};
use crate::dispatch::{check_id_grammar, decode_input, Ctx, Output};
use crate::error::ApiError;
use crate::model::enums::{RetiredReason, Status};
use crate::model::rule_ends;
use crate::runtime::lanes::Priority;
use crate::storage::*;
use crate::text::name_key;

/// The most agents one call lists.
pub const MAX_AGENTS: usize = 1000;

fn index(ctx: &Ctx, agent: &AgentId, key: &str, held: bool) {
    if ctx.meta.dry_run {
        return;
    }
    // The index is rebuildable: a failed update only costs a later wasted lookup.
    let _ = ctx.engine.stores.backend().registry().apply(RegistryChange::RuleKey {
        agent: agent.clone(),
        key: key.to_string(),
        held,
    });
}

/// Drops the index row when the agent's store no longer holds a current rule with the key.
pub fn unindex_if_gone(ctx: &Ctx, agent: &AgentId, key: &str) {
    let held = ctx
        .engine
        .stores
        .active(agent)
        .ok()
        .flatten()
        .and_then(|(_, s)| s.read().ok().and_then(|r| r.rule_by_key(key).ok().flatten()))
        .is_some();
    if !held {
        index(ctx, agent, key, false);
    }
}

fn agent_list(field: &str, agents: &[String]) -> Result<Vec<AgentId>, ApiError> {
    if agents.is_empty() || agents.len() > MAX_AGENTS {
        return Err(ApiError::invalid(field, "1 to 1,000 agents"));
    }
    let mut out: Vec<AgentId> = Vec::with_capacity(agents.len());
    for (i, a) in agents.iter().enumerate() {
        check_id_grammar(&format!("{field}[{i}]"), a)?;
        if !out.contains(a) {
            out.push(a.clone());
        }
    }
    Ok(out)
}

fn failed(agent: &AgentId, e: ApiError) -> AgentResult {
    AgentResult {
        agent_id: agent.clone(),
        r#ref: None,
        error: Some(e.to_wire()),
        effect: String::new(),
    }
}

/// Whether the current rule already says what the draft says (so `apply` leaves it untouched).
fn same(txn: &dyn ReadTxn, old: &Memory, d: &Draft) -> Result<bool, StoreError> {
    let (target, applies) = rule_ends(txn, old)?;
    Ok(old.text == d.rule.text
        && old.polarity == Some(d.polarity)
        && old.rule_scope == Some(d.scope)
        && name_key(&target) == d.target.name_key
        && applies.as_deref().map(name_key) == d.applies.as_ref().map(|a| a.name_key.clone()))
}

pub fn apply(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: RuleApplyInput = decode_input(input)?;
    ctx.set_input(&input);
    let spec = input.rule.ok_or_else(|| ApiError::invalid("rule", "rule apply needs a rule"))?;
    let key = spec
        .key
        .clone()
        .filter(|k| !k.is_empty())
        .ok_or_else(|| ApiError::invalid("rule.key", "rule apply needs the rule's key"))?;
    let agents = agent_list("agents", &input.agents)?;
    // Validate once, before any store is touched.
    if spec.source.is_some() {
        return Err(ApiError::unsupported("rule apply takes no source: use rule add --source").field("rule.source"));
    }
    let preflight = draft(ctx, &spec)?;
    let redactions = preflight.redactions;
    let budget = ctx.engine.cfg.rules_always_max_tokens;
    let now = ctx.now;
    let mut results = Vec::with_capacity(agents.len());
    let mut revision = 0;
    for agent in &agents {
        let store = match ctx.engine.stores.active(agent) {
            Ok(Some((_, s))) => s,
            Ok(None) => {
                results.push(failed(agent, ApiError::not_found("no such agent").field("agents")));
                continue;
            }
            Err(e) => {
                results.push(failed(agent, e));
                continue;
            }
        };
        let d = draft(ctx, &spec)?;
        index(ctx, agent, &key, true);
        let k = key.clone();
        let a = agent.clone();
        let r = idempotency::write_in(ctx, agent, store, Priority::Ack, move |txn| {
            let (effect, written, id) = match txn.rule_by_key(&k)? {
                Some(old) if same(txn, &old, &d)? => ("unchanged", old.r#ref.clone(), old.id),
                Some(old) => {
                    let (id, w) = place(txn, d, budget, now, Some(&old))?;
                    ("superseded", w.r#ref, id)
                }
                None => {
                    let (id, w) = place(txn, d, budget, now, None)?;
                    ("created", w.r#ref, id)
                }
            };
            let out = AgentResult {
                agent_id: a,
                r#ref: Some(written),
                error: None,
                effect: effect.into(),
            };
            Ok(Done {
                data: out.encode_to_vec(),
                affected: vec![id.hyphenated()],
            })
        });
        match r {
            Ok((applied, rev)) => {
                revision = revision.max(rev.0);
                results.push(AgentResult::decode(applied.data()).unwrap_or_default());
            }
            Err(e) => {
                unindex_if_gone(ctx, agent, &key);
                results.push(failed(agent, e));
            }
        }
    }
    let text = results
        .iter()
        .map(|r| {
            let what = r.error.as_ref().map_or(r.effect.clone(), |e| format!("error {}", e.message));
            format!("{} {what}\n", r.agent_id)
        })
        .collect::<String>();
    let mut out = Output::new(&RuleApplyOutput { results });
    out.text = Some(text);
    if revision > 0 && agents.len() == 1 {
        out.revision = Some(revision);
    }
    if revision > 0 {
        out.note_redactions(redactions);
    }
    Ok(out)
}

/// `rule retract --key` with `agents` or `all_holding` (the single-store forms stay in `rules`).
pub fn retract_by_key(ctx: &mut Ctx, input: RuleRetractInput) -> Result<Output, ApiError> {
    let key = match (&input.r#ref, &input.key) {
        (None, Some(k)) if !k.is_empty() => k.clone(),
        _ => {
            return Err(ApiError::invalid(
                "key",
                "a retraction across agents gives the rule's key, not a ref",
            ))
        }
    };
    if input.all_holding && !input.agents.is_empty() {
        return Err(ApiError::invalid("agents", "give agents or all_holding, not both"));
    }
    let agents: Vec<AgentId> = if input.all_holding {
        ctx.engine.stores.backend().registry().stores_with_rule(&key)?
    } else {
        agent_list("agents", &input.agents)?
    };
    let now = ctx.now;
    let mut results = Vec::with_capacity(agents.len());
    for agent in &agents {
        let store = match ctx.engine.stores.active(agent) {
            Ok(Some((_, s))) => s,
            Ok(None) => {
                // A listed store that is gone no longer holds the key.
                index(ctx, agent, &key, false);
                results.push(failed(agent, ApiError::not_found("no such agent").field("agents")));
                continue;
            }
            Err(e) => {
                results.push(failed(agent, e));
                continue;
            }
        };
        let (k, a) = (key.clone(), agent.clone());
        let r = idempotency::write_in(ctx, agent, store, Priority::Ack, move |txn| {
            let (effect, r#ref, affected) = match txn.rule_by_key(&k)? {
                None => ("unchanged", None, vec![]),
                Some(rule) => {
                    txn.update_memories(&[MemoryChange {
                        rid: rule.rid,
                        status: Some((Status::Retired, Some(RetiredReason::Retracted), Some(now))),
                        ..Default::default()
                    }])?;
                    txn.append_events(&[NewEvent {
                        at: now,
                        kind: EventKind::RuleChanged as i32,
                        subject: format!("m:{}", rule.id.hyphenated()),
                        session: None,
                        data: vec![("change".into(), "retracted".into())],
                    }])?;
                    ("retracted", Some(rule.r#ref.clone()), vec![rule.id.hyphenated()])
                }
            };
            let out = AgentResult {
                agent_id: a,
                r#ref,
                error: None,
                effect: effect.into(),
            };
            Ok(Done {
                data: out.encode_to_vec(),
                affected,
            })
        });
        match r {
            Ok((applied, _)) => {
                index(ctx, agent, &key, false);
                results.push(AgentResult::decode(applied.data()).unwrap_or_default());
            }
            Err(e) => results.push(failed(agent, e)),
        }
    }
    let text = results
        .iter()
        .map(|r| format!("{} {}\n", r.agent_id, r.error.as_ref().map_or(r.effect.as_str(), |_| "error")))
        .collect::<String>();
    let mut out = Output::new(&RuleRetractOutput { results });
    out.text = Some(text);
    Ok(out)
}
