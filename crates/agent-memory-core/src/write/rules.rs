//! `rule add` and `rule retract` (interfaces §8.9, ingestion §14): rules come only from the admin;
//! target and `applies_to` nodes are resolved or created in the rule's own transaction, so a rule
//! is delivered and checked at once (FX-24); the always-rules budget is checked at write time.

use agent_memory_proto::v1::{
    AgentResult, EventKind, MentionRole, RuleAddInput, RuleAddOutput, RuleRetractInput, RuleRetractOutput, Written,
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

fn node(id: Uuid, name: &str, now: Millis) -> NewNode {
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

pub fn add(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: RuleAddInput = decode_input(input)?;
    ctx.set_input(&input);
    let spec = input.rule.ok_or_else(|| ApiError::invalid("rule", "rule add needs a rule"))?;
    check_len("rule.text", &spec.text, 1, RULE_TEXT_MAX)?;
    check_len("rule.target", spec.target.trim(), 1, 128)?;
    if let Some(a) = &spec.applies_to {
        check_len("rule.applies_to", a.trim(), 1, 128)?;
    }
    if let Some(k) = &spec.key {
        check_len("rule.key", k, 1, RULE_KEY_MAX)?;
    }
    if spec.source.is_some() {
        return Err(ApiError::unsupported("rules adopted from a source arrive with document projections (P2)").field("rule.source"));
    }
    let polarity = Polarity::from_wire(spec.polarity).ok_or_else(|| ApiError::invalid("rule.polarity", "forbid or require"))?;
    let scope = match spec.scope {
        None => RuleScope::OnMatch,
        Some(s) => RuleScope::from_wire(s).ok_or_else(|| ApiError::invalid("rule.scope", "always or on_match"))?,
    };
    let now = ctx.now;
    let text = sanitize(&redact(&spec.text).text);
    let id = ctx.engine.ids.uuid_v7(now);
    let target = node(ctx.engine.ids.uuid_v7(now), spec.target.trim(), now);
    let applies = spec.applies_to.as_ref().map(|a| node(ctx.engine.ids.uuid_v7(now), a.trim(), now));
    let budget = ctx.engine.cfg.rules_always_max_tokens;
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
        stale: false,
        row_version: 0,
    };
    let (applied, revision) = idempotency::write(ctx, Priority::Ack, move |txn| {
        if let Some(k) = &rule.rule_key {
            if txn.rule_by_key(k)?.is_some() {
                return Err(ApiError::conflict("a current rule already has this key (rule apply updates by key)").field("rule.key"));
            }
        }
        if scope == RuleScope::Always {
            let mut lines = Vec::new();
            for r in txn.rules(Some(RuleScope::Always))? {
                if r.status == Status::Active && r.valid_at(now) {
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
            data: vec![("change".into(), "added".into())],
        }])?;
        let out = RuleAddOutput {
            rule: Some(Written {
                r#ref,
                stage: Stage::Received.to_wire(),
                status: Status::Active.to_wire(),
            }),
        };
        Ok(Done {
            data: out.encode_to_vec(),
            affected: vec![rule_id.hyphenated()],
        })
    })?;
    let mut out = applied.output(revision);
    let o = RuleAddOutput::decode(out.data.as_slice()).unwrap_or_default();
    out.text = Some(format!("ok {}\n", o.rule.map(|w| w.r#ref).unwrap_or_default()));
    Ok(out)
}

pub fn retract(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: RuleRetractInput = decode_input(input)?;
    ctx.set_input(&input);
    check_len("reason", &input.reason, 0, 200)?;
    if !input.agents.is_empty() || input.all_holding {
        return Err(ApiError::unsupported("rule retract --key across agents fans out through rule_index (P1b)").field("agents"));
    }
    let target = match (&input.r#ref, &input.key) {
        (Some(r), None) => Ok(r.clone()),
        (None, Some(k)) => Err(k.clone()),
        _ => return Err(ApiError::invalid("ref", "give the rule's ref, or its key")),
    };
    let agent = ctx.agent()?.clone();
    let now = ctx.now;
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
    let mut out = applied.output(revision);
    out.text = Some("ok\n".into());
    Ok(out)
}
