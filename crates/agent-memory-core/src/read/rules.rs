//! `rule list` (interfaces §8.9): an agent for its own store, an admin for any.

use agent_memory_proto::v1::{RuleListInput, RuleListOutput};

use crate::dispatch::{decode_input, Ctx, Output};
use crate::error::ApiError;
use crate::model::enums::{RuleScope, Status};
use crate::model::{memory_to_wire, rule_ends};
use crate::render::{rule_line, Text};

pub fn list(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: RuleListInput = decode_input(input)?;
    let scope = match input.scope {
        None => None,
        Some(s) => Some(RuleScope::from_wire(s).ok_or_else(|| ApiError::invalid("scope", "always or on_match"))?),
    };
    let txn = ctx.store()?.read()?;
    let mut rules: Vec<_> = txn
        .rules(scope)?
        .into_iter()
        .filter(|r| r.status == Status::Active || (input.include_proposed && r.status == Status::Proposed))
        .filter(|r| r.valid_at(ctx.now))
        .filter(|r| input.key.as_ref().is_none_or(|k| r.rule_key.as_ref() == Some(k)))
        .collect();
    rules.sort_by(|a, b| a.recorded_at.cmp(&b.recorded_at).then_with(|| a.r#ref.cmp(&b.r#ref)));
    let mut text = Text::new();
    let mut out = Vec::new();
    for r in &rules {
        let (target, applies) = rule_ends(&*txn, r)?;
        text.rule(rule_line(&r.r#ref, r.polarity, &target, applies.as_deref(), &r.text));
        out.push(memory_to_wire(r, &*txn, None)?);
    }
    let mut o = Output::new(&RuleListOutput { rules: out });
    o.total = Some(rules.len() as u64);
    o.text = Some(text.render());
    Ok(o)
}
