//! `get` (interfaces §8.11): memories and nodes by ref or id, with provenance; retired memories
//! too, with `status` and `retired_reason`. Sources, episodes, core memories and watchpoints
//! arrive with the operations that create them.

use agent_memory_proto::v1::{ErrorCode, GetInput, GetOutput};

use crate::dispatch::{decode_input, Ctx, Output};
use crate::error::ApiError;
use crate::model::enums::Kind;
use crate::model::{memory_to_wire, node_to_wire, parse_ref, rule_ends, RefInput, RefKind};
use crate::render::{memory_line, rule_line, Text};
use crate::storage::{Memory, Node, ReadTxn};

/// The most refs one call reads.
pub const MAX_REFS: usize = 100;

enum Found {
    Memory(Box<Memory>),
    Node(Box<Node>),
}

fn lookup(txn: &dyn ReadTxn, r: &str, field: &str) -> Result<Found, ApiError> {
    let not_found = || ApiError::not_found("no object with this ref").field(field);
    match parse_ref(r) {
        None => Err(ApiError::invalid(field, "not a ref or id")),
        Some(RefInput::Id(id)) => {
            let rid = txn.by_id(&id)?.ok_or_else(not_found)?;
            txn.memories(&[rid])?
                .into_iter()
                .next()
                .map(|m| Found::Memory(Box::new(m)))
                .ok_or_else(not_found)
        }
        Some(RefInput::Short(RefKind::Memory, s)) => {
            let mut found = txn.memories(&txn.by_ref(&s)?)?;
            match found.len() {
                0 => Err(not_found()),
                1 => Ok(Found::Memory(Box::new(found.remove(0)))),
                n => Err(ambiguous(
                    n,
                    field,
                    found.iter().map(|m| (m.id.hyphenated(), m.kind().word().to_string())).collect(),
                )),
            }
        }
        Some(RefInput::Short(RefKind::Node, s)) => {
            let mut found = txn.node_by_ref(&s)?;
            match found.len() {
                0 => Err(not_found()),
                1 => Ok(Found::Node(Box::new(found.remove(0)))),
                n => Err(ambiguous(
                    n,
                    field,
                    found.iter().map(|x| (x.id.hyphenated(), x.kind.clone())).collect(),
                )),
            }
        }
        Some(RefInput::Short(..)) => Err(not_found()),
    }
}

fn ambiguous(n: usize, field: &str, ids: Vec<(String, String)>) -> ApiError {
    let mut e = ApiError::new(ErrorCode::Ambiguous, format!("{n} objects match this ref"))
        .field(field)
        .hint("get it by its id");
    e.candidates = ids
        .into_iter()
        .map(|(id, kind)| agent_memory_proto::v1::Candidate {
            r#ref: id.clone(),
            name: id,
            kind,
            summary: String::new(),
        })
        .collect();
    e
}

pub fn handle(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: GetInput = decode_input(input)?;
    if input.refs.is_empty() || input.refs.len() > MAX_REFS {
        return Err(ApiError::invalid("refs", "1 to 100 refs"));
    }
    let txn = ctx.store()?.read()?;
    let mut out = GetOutput::default();
    let mut text = Text::new();
    let mut opened = Vec::new();
    for (i, r) in input.refs.iter().enumerate() {
        match lookup(&*txn, r, &format!("refs[{i}]"))? {
            Found::Memory(m) => {
                let detail = if input.detail {
                    txn.details(&[m.rid])?.into_iter().next().map(|(_, d)| d)
                } else {
                    None
                };
                if m.kind() == Kind::Rule {
                    let (t, a) = rule_ends(&*txn, &m)?;
                    text.rule(rule_line(&m.r#ref, m.polarity, &t, a.as_deref(), &m.text));
                } else {
                    let date = agent_memory_proto::time::format_day(m.valid_from);
                    text.line("LIST", memory_line(&m.r#ref, Some(&date), &m.text, m.trust));
                }
                let mut wm = memory_to_wire(&m, &*txn, detail)?;
                if let Some((_, a)) = txn.activations(&[m.rid])?.into_iter().next() {
                    if !a.events.is_empty() {
                        wm.activation = a.base_level(ctx.now, crate::model::activation::decay_for(m.appraisal.salience)) as f32;
                    }
                }
                out.memories.push(wm);
                if m.kind() != Kind::Rule {
                    opened.push(crate::runtime::side_effects::Effect::Use {
                        rid: m.rid,
                        kind: crate::model::activation::Use::Opened,
                        at: ctx.now,
                    });
                }
            }
            Found::Node(n) => {
                text.line(
                    "LIST",
                    format!("- {} {} ({})", n.r#ref, crate::sanitize::for_render(&n.name), n.kind),
                );
                out.nodes.push(node_to_wire(&n));
            }
        }
    }
    // A deliberate access: a use event of weight 0.5, written in the lane later (ingestion §3.8).
    ctx.engine.side_effects.push(ctx.agent()?, opened);
    let mut o = Output::new(&out);
    o.text = Some(text.render());
    Ok(o)
}
