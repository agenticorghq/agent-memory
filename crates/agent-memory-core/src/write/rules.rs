//! `rule add` and `rule retract` (interfaces §8.9, ingestion §14): rules come only from the admin;
//! target and `applies_to` nodes are resolved or created in the rule's own transaction, so a rule
//! is delivered and checked at once (FX-24); the always-rules budget is checked at write time.

use agent_memory_proto::v1::{
    AgentResult, EventKind, MentionRole, RuleAddInput, RuleAddOutput, RuleRetractInput, RuleRetractOutput, RuleSpec, Written,
};
use prost::Message;

use crate::dispatch::idempotency::{self, Done};
use crate::dispatch::{check_len, decode_input, Ctx, Output};
use crate::error::ApiError;
use crate::model::enums::*;
use crate::model::memory::Origin;
use crate::model::{rule_ends, short_ref, RefKind};
use crate::pipeline::jobs;
use crate::ports::Uuid;
use crate::redact::redact;
use crate::render::{rule_line, RULES_HEADER};
use crate::runtime::lanes::Priority;
use crate::sanitize::sanitize;
use crate::storage::*;
use crate::text::{estimate_tokens, name_key, text_hash};

pub const RULE_TEXT_MAX: usize = 500;
pub const RULE_KEY_MAX: usize = 128;

pub(crate) fn node(id: Uuid, name: &str, now: Millis) -> NewNode {
    Node {
        rid: NodeRid(0),
        id,
        r#ref: short_ref(RefKind::Node, &id),
        name: name.to_string(),
        name_key: name_key(name),
        disambig: String::new(),
        kind: "concept".into(),
        is_self: false,
        aliases: vec![],
        identities: vec![],
        summary: None,
        trust: Trust::Admin,
        created_at: now,
        updated_at: now,
    }
}

/// The estimated tokens of the rendered RULES block of the given always-rules (recall §8, FX-10).
fn always_tokens(lines: &[String]) -> u32 {
    let mut block = format!("{RULES_HEADER}\n");
    for l in lines {
        block.push_str(l);
        block.push('\n');
    }
    estimate_tokens(&block)
}

/// A validated rule, ready to be placed in one store.
pub struct Draft {
    pub rule: Memory,
    pub target: NewNode,
    pub applies: Option<NewNode>,
    pub polarity: Polarity,
    pub scope: RuleScope,
    pub redactions: u32,
}

/// Validates a `RuleSpec` and builds the rule and its nodes (no store access).
pub fn draft(ctx: &Ctx, spec: &RuleSpec) -> Result<Draft, ApiError> {
    check_len("rule.text", &spec.text, 1, RULE_TEXT_MAX)?;
    check_len("rule.target", spec.target.trim(), 1, 128)?;
    if let Some(a) = &spec.applies_to {
        check_len("rule.applies_to", a.trim(), 1, 128)?;
    }
    if let Some(k) = &spec.key {
        check_len("rule.key", k, 1, RULE_KEY_MAX)?;
    }
    let polarity = Polarity::from_wire(spec.polarity).ok_or_else(|| ApiError::invalid("rule.polarity", "forbid or require"))?;
    let scope = match spec.scope {
        None => RuleScope::OnMatch,
        Some(s) => RuleScope::from_wire(s).ok_or_else(|| ApiError::invalid("rule.scope", "always or on_match"))?,
    };
    let now = ctx.now;
    let red = redact(&spec.text);
    let text = sanitize(&red.text);
    let redactions = red.redactions;
    let id = ctx.engine.ids.uuid_v7(now);
    let target = node(ctx.engine.ids.uuid_v7(now), spec.target.trim(), now);
    let applies = spec.applies_to.as_ref().map(|a| node(ctx.engine.ids.uuid_v7(now), a.trim(), now));
    let rule = Memory {
        rid: MemRid(0),
        id,
        r#ref: short_ref(RefKind::Memory, &id),
        authority: Authority::Rule,
        stored_kind: StoredKind::World,
        origin: Origin::Admin,
        trust: Trust::Admin,
        status: Status::Active,
        retired_reason: None,
        stage: Stage::Received,
        tier: Tier::Hot,
        sensitivity: Sensitivity::Normal,
        polarity: Some(polarity),
        rule_scope: Some(scope),
        rule_key: spec.key.clone(),
        text_hash: text_hash(&text),
        search_extra: [Some(target.name.clone()), applies.as_ref().map(|a| a.name.clone())]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" "),
        text,
        triple: None,
        subject_rid: None,
        object_rid: None,
        confidence: 1.0,
        stack: None,
        epoch: 1,
        session: ctx.session_id(),
        trajectory: None,
        supersedes: None,
        valid_from: now,
        valid_to: None,
        recorded_at: now,
        retired_at: None,
        appraisal: Appraisal::default(),
        tags: vec![],
        created_by: ctx.caller.credential.clone(),
        has_detail: false,
        source: None,
        stale: false,
        row_version: 0,
    };
    Ok(Draft {
        rule,
        target,
        applies,
        polarity,
        scope,
        redactions,
    })
}

/// Writes a drafted rule in the store's transaction: the always-rules budget is checked (without
/// `replacing`, the rule it supersedes), the nodes, the rule, its mention edges, its encode job
/// and its event are written. Returns the new rule's id and `Written`.
pub fn place(txn: &mut dyn WriteTxn, d: Draft, budget: u32, now: Millis, replacing: Option<&Memory>) -> Result<(Uuid, Written), ApiError> {
    let Draft {
        mut rule,
        target,
        applies,
        polarity,
        scope,
        redactions: _,
    } = d;
    if scope == RuleScope::Always {
        let mut lines = Vec::new();
        for r in txn.rules(Some(RuleScope::Always))? {
            if r.status == Status::Active && r.valid_at(now) && replacing.is_none_or(|o| o.rid != r.rid) {
                let (t, a) = rule_ends(txn, &r)?;
                lines.push(rule_line(&r.r#ref, r.polarity, &t, a.as_deref(), &r.text));
            }
        }
        lines.push(rule_line(
            &rule.r#ref,
            Some(polarity),
            &target.name,
            applies.as_ref().map(|a| a.name.as_str()),
            &rule.text,
        ));
        let tokens = always_tokens(&lines);
        if tokens > budget {
            return Err(ApiError::too_large(format!(
                "the always-rules would take {tokens} estimated tokens, over the budget of {budget}"
            ))
            .field("rule.text"));
        }
    }
    if let Some(old) = replacing {
        rule.supersedes = Some(old.rid);
        txn.update_memories(&[MemoryChange {
            rid: old.rid,
            valid_to: Some(Some(old.valid_to.map_or(now, |t| t.min(now)))),
            ..Default::default()
        }])?;
    }
    let mut nodes = vec![target];
    nodes.extend(applies);
    let rids = txn.put_nodes(&nodes)?;
    let (r#ref, rule_id) = (rule.r#ref.clone(), rule.id);
    let rid = txn.insert_memories(&[NewMemory {
        memory: rule,
        link_hints: LinkHints::default(),
    }])?[0];
    let mut mentions = vec![Mention {
        node: rids[0],
        memory: rid,
        role: MentionRole::Object as i32,
        at: now,
    }];
    if let Some(a) = rids.get(1) {
        mentions.push(Mention {
            node: *a,
            memory: rid,
            role: MentionRole::Subject as i32,
            at: now,
        });
    }
    txn.put_mentions(&mentions)?;
    txn.enqueue(&[jobs::new_job(JobKind::Encode, rid, now)])?;
    txn.append_events(&[NewEvent {
        at: now,
        kind: EventKind::RuleChanged as i32,
        subject: format!("m:{}", rule_id.hyphenated()),
        session: None,
        data: vec![("change".into(), if replacing.is_some() { "superseded" } else { "added" }.into())],
    }])?;
    Ok((
        rule_id,
        Written {
            r#ref,
            stage: Stage::Received.to_wire(),
            status: Status::Active.to_wire(),
        },
    ))
}

pub fn add(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: RuleAddInput = decode_input(input)?;
    ctx.set_input(&input);
    let spec = input.rule.ok_or_else(|| ApiError::invalid("rule", "rule add needs a rule"))?;
    let mut d = draft(ctx, &spec)?;
    let redactions = d.redactions;
    let now = ctx.now;
    // C4b: `rule add --source` anchors the rule to the document it states (the source registered
    // like a conscious read, its authority untouched).
    let anchor = match &spec.source {
        Some(a) => Some(super::sources::check(
            a,
            "rule.source",
            ctx.engine.ids.uuid_v7(now),
            ctx.engine.ids.uuid_v7(now),
        )?),
        None => None,
    };
    let by = ctx.caller.credential.clone();
    let budget = ctx.engine.cfg.rules_always_max_tokens;
    let key = spec.key.clone();
    let agent = ctx.agent()?.clone();
    if let Some(k) = &key {
        // Indexed before the write: the index may over-approximate, never miss (storage §12.3).
        ctx.engine.stores.backend().registry().apply(RegistryChange::RuleKey {
            agent: agent.clone(),
            key: k.clone(),
            held: true,
        })?;
    }
    let applied = idempotency::write(ctx, Priority::Ack, move |txn| {
        if let Some(k) = &d.rule.rule_key {
            if txn.rule_by_key(k)?.is_some() {
                return Err(ApiError::conflict("a current rule already has this key (rule apply updates by key)").field("rule.key"));
            }
        }
        if let Some(a) = &anchor {
            let who = super::entities::Asserter {
                by: by.as_str(),
                trust: Trust::Admin,
            };
            d.rule.source = Some(super::sources::register(txn, a, who, now)?.0);
        }
        let (rule_id, written) = place(txn, d, budget, now, None)?;
        Ok(Done {
            data: RuleAddOutput { rule: Some(written) }.encode_to_vec(),
            affected: vec![rule_id.hyphenated()],
        })
    });
    let (applied, revision) = match applied {
        Ok(x) => x,
        Err(e) => {
            if let Some(k) = &key {
                super::rule_keys::unindex_if_gone(ctx, &agent, k);
            }
            return Err(e);
        }
    };
    let mut out = applied.output(revision);
    let o = RuleAddOutput::decode(out.data.as_slice()).unwrap_or_default();
    out.text = Some(format!("ok {}\n", o.rule.map(|w| w.r#ref).unwrap_or_default()));
    out.note_redactions(redactions);
    Ok(out)
}

pub fn retract(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: RuleRetractInput = decode_input(input)?;
    ctx.set_input(&input);
    check_len("reason", &input.reason, 0, 200)?;
    if !input.agents.is_empty() || input.all_holding {
        return super::rule_keys::retract_by_key(ctx, input);
    }
    let target = match (&input.r#ref, &input.key) {
        (Some(r), None) => Ok(r.clone()),
        (None, Some(k)) => Err(k.clone()),
        _ => return Err(ApiError::invalid("ref", "give the rule's ref, or its key")),
    };
    let agent = ctx.agent()?.clone();
    let agent_name = agent.clone();
    let now = ctx.now;
    // The key the retracted rule held, for the registry's index (a retracted rule still resolves).
    let key_after = match &target {
        Err(k) => Some(k.clone()),
        Ok(r) => {
            let read = ctx.store()?.read()?;
            super::intake::resolve(read.as_ref(), r, "ref").ok().and_then(|m| m.rule_key)
        }
    };
    let (applied, revision) = idempotency::write(ctx, Priority::Ack, move |txn| {
        let rule = match &target {
            Ok(r) => {
                let m = super::intake::resolve(txn, r, "ref")?;
                if !m.is_rule() {
                    return Err(ApiError::invalid("ref", "not a rule: forget or revise retract a memory"));
                }
                m
            }
            Err(k) => txn
                .rule_by_key(k)?
                .ok_or_else(|| ApiError::not_found("no current rule has this key").field("key"))?,
        };
        let effect = if rule.status == Status::Retired {
            "unchanged"
        } else {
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
            "retracted"
        };
        let out = RuleRetractOutput {
            results: vec![AgentResult {
                agent_id: agent,
                r#ref: Some(rule.r#ref.clone()),
                error: None,
                effect: effect.into(),
            }],
        };
        Ok(Done {
            data: out.encode_to_vec(),
            affected: vec![rule.id.hyphenated()],
        })
    })?;
    // The registry no longer lists the store under the key it held.
    if let Some(k) = &key_after {
        super::rule_keys::unindex_if_gone(ctx, &agent_name, k);
    }
    let mut out = applied.output(revision);
    out.text = Some("ok\n".into());
    Ok(out)
}

/// `rule confirm` (C4b): the admin turns a rule suggestion from a document (`proposed`) into an
/// active rule.
pub fn confirm(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: agent_memory_proto::v1::RuleConfirmInput = decode_input(input)?;
    ctx.set_input(&input);
    let now = ctx.now;
    let r = input.r#ref.clone();
    let (applied, revision) = idempotency::write(ctx, Priority::Ack, move |txn| {
        let m = super::intake::resolve(txn, &r, "ref")?;
        if !m.is_rule() || m.status != Status::Proposed || m.valid_to.is_some() {
            return Err(ApiError::conflict("not a rule suggestion: only a proposed rule is confirmed").field("ref"));
        }
        txn.update_memories(&[MemoryChange {
            rid: m.rid,
            status: Some((Status::Active, None, None)),
            ..Default::default()
        }])?;
        txn.append_events(&[NewEvent {
            at: now,
            kind: EventKind::RuleChanged as i32,
            subject: format!("m:{}", m.id.hyphenated()),
            session: None,
            data: vec![("change".into(), "confirmed".into())],
        }])?;
        let out = agent_memory_proto::v1::RuleConfirmOutput {
            rule: Some(Written {
                r#ref: m.r#ref.clone(),
                stage: m.stage.to_wire(),
                status: Status::Active.to_wire(),
            }),
        };
        Ok(Done {
            data: out.encode_to_vec(),
            affected: vec![m.id.hyphenated()],
        })
    })?;
    let mut out = applied.output(revision);
    out.text = Some(format!("ok {}\n", input.r#ref));
    Ok(out)
}
