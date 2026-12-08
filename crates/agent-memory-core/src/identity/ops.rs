//! `identity show`, `identity explain` and `identity changes` (interfaces §8.15, model §8.5). An
//! agent reads its own identity; the admin reads any store's, and the change feed across stores.

use std::sync::Arc;

use agent_memory_proto::time::ms_timestamp;
use agent_memory_proto::v1::{
    IdentityChangeEntry, IdentityChangesInput, IdentityChangesOutput, IdentityExplainInput, IdentityExplainOutput, IdentityShowInput,
    IdentityShowOutput,
};

use super::self_model::build;
use super::wire::{core_to_wire, lineage_to_wire};
use crate::dispatch::{check_id_grammar, check_len, decode_input, Ctx, Output};
use crate::error::ApiError;
use crate::model::identity::*;
use crate::model::{parse_ref, RefInput, RefKind};
use crate::render::Text;
use crate::storage::*;
use crate::text::estimate_tokens;

/// Changes per page of the feed.
pub const CHANGES_PAGE: u32 = 50;

pub fn show(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: IdentityShowInput = decode_input(input)?;
    let store = ctx.store()?.clone();
    let txn = store.read()?;
    let txn = txn.as_ref();
    let model = build(txn, ctx.now)?;
    let mut statuses = vec![CoreStatus::Active, CoreStatus::Probation];
    if input.include_candidates {
        statuses.push(CoreStatus::Candidate);
    }
    let mut core = Vec::new();
    for c in txn.core_memories(&statuses)? {
        core.push(core_to_wire(txn, &c)?);
    }
    let out = IdentityShowOutput {
        self_model: model.text.clone(),
        etag: model.etag.clone(),
        core,
    };
    let mut o = Output::new(&out);
    let mut t = Text::new();
    for l in &model.lines {
        t.line("SELF", l.clone());
    }
    let mut rendered = t.render();
    rendered.push_str(&format!("etag {}\n", model.etag));
    o.tokens = Some(estimate_tokens(&rendered));
    o.text = Some(rendered);
    if !model.suppressed.is_empty() {
        o.warnings.push("core_suppressed".into());
    }
    Ok(o)
}

/// The gates a change passed, in words (model §8.4).
fn gates(row: Option<&IdentityLogRow>, suppressed: Option<&str>) -> Vec<String> {
    let mut g = Vec::new();
    match row.map(|r| r.change) {
        Some(IdentityChangeKind::Edit) => {
            g.push("evidence: an admin edit satisfies the gate by itself".to_string());
            g.push("rate: admin edits are exempt".to_string());
        }
        Some(IdentityChangeKind::Revert) => g.push("revert: restores the earlier self-model exactly".to_string()),
        Some(k) => g.push(format!("{}: gates of an emergent change", k.word())),
        None => {}
    }
    g.push("lineage: no external-trust content".to_string());
    g.push(match suppressed {
        Some(rule) => format!("rules: suppressed, conflicts with rule {rule}"),
        None => "rules: no conflict with an active rule".to_string(),
    });
    g
}

pub fn explain(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: IdentityExplainInput = decode_input(input)?;
    check_len("ref", input.r#ref.trim(), 1, 64)?;
    let store = ctx.store()?.clone();
    let txn = store.read()?;
    let txn = txn.as_ref();
    let core = match parse_ref(&input.r#ref) {
        Some(RefInput::Short(RefKind::Core, s)) => txn.core_by_ref(&s)?,
        _ => vec![],
    }
    .into_iter()
    .next()
    .ok_or_else(|| ApiError::not_found("no core memory with this ref").field("ref"))?;
    let (seq, row) = match input.change.or(core.last_change) {
        Some(n) => {
            let row = txn.identity_change(n)?;
            match &row {
                Some(r) if r.core == Some(core.rid) => {}
                _ if input.change.is_some() => {
                    return Err(ApiError::not_found("this change is not of this core memory").field("change"));
                }
                _ => {}
            }
            (Some(n), row)
        }
        None => (None, None),
    };
    let mut lineage = Vec::new();
    if let Some(n) = seq {
        for l in txn.identity_lineage(n)? {
            lineage.push(lineage_to_wire(txn, &l)?);
        }
    }
    let model = build(txn, ctx.now)?;
    let suppressed = model.suppressed.iter().find(|(c, _)| *c == core.r#ref).map(|(_, r)| r.clone());
    let out = IdentityExplainOutput {
        core: Some(core_to_wire(txn, &core)?),
        lineage,
        gates: gates(row.as_ref(), suppressed.as_deref()),
    };
    let mut o = Output::new(&out);
    let mut text = format!(
        "{} {} {}\n",
        core.r#ref,
        core.facet.word(),
        out.core.as_ref().map_or("", |c| c.text.as_str())
    );
    for l in &out.lineage {
        text.push_str(&format!(
            "- {} {} weight {:.2}{}\n",
            l.role,
            if l.r#ref.is_empty() { &l.memory } else { &l.r#ref },
            l.weight,
            if l.trigger { " (trigger)" } else { "" }
        ));
    }
    o.text = Some(crate::sanitize::for_render(&text));
    Ok(o)
}

/// A position in the feed: newest first, then agent id, then change number descending.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Pos {
    at: Millis,
    agent: String,
    seq: u64,
}

impl Pos {
    fn parse(s: &str) -> Option<Pos> {
        let mut it = s.splitn(3, ':');
        Some(Pos {
            at: it.next()?.parse().ok()?,
            seq: it.next()?.parse().ok()?,
            agent: it.next()?.to_string(),
        })
    }

    fn render(&self) -> String {
        format!("{}:{}:{}", self.at, self.seq, self.agent)
    }

    /// Whether a row comes after this position in the feed's order.
    fn before(&self, r: &Pos) -> bool {
        r.at < self.at || (r.at == self.at && (r.agent > self.agent || (r.agent == self.agent && r.seq < self.seq)))
    }
}

/// The rows of one store after a cursor, in the store's order, at most `need`.
fn store_rows(
    txn: &dyn ReadTxn,
    agent: &str,
    q: &IdentityQuery,
    cursor: Option<&Pos>,
    need: usize,
) -> Result<Vec<IdentityLogRow>, StoreError> {
    let mut q = q.clone();
    q.until = cursor.map(|c| c.at);
    q.limit = (need as u32).max(8);
    if let Some(c) = cursor.filter(|c| c.agent == agent) {
        q.before = Some(c.seq);
    }
    let mut out = Vec::new();
    loop {
        let page = txn.identity_log(&q)?;
        let last = page.last().map(|r| r.seq);
        let full = page.len() as u32 == q.limit;
        for r in page {
            let pos = Pos {
                at: r.at,
                agent: agent.to_string(),
                seq: r.seq,
            };
            if cursor.is_none_or(|c| c.before(&pos)) {
                out.push(r);
                if out.len() >= need {
                    return Ok(out);
                }
            }
        }
        match last {
            Some(l) if full => q.before = Some(l),
            _ => return Ok(out),
        }
    }
}

fn entry(txn: &dyn ReadTxn, agent: &str, r: &IdentityLogRow) -> Result<IdentityChangeEntry, StoreError> {
    let text = |rid: Option<MemRid>| -> Result<Option<String>, StoreError> {
        Ok(match rid {
            Some(x) => txn.memories(&[x])?.into_iter().next().map(|m| m.text),
            None => None,
        })
    };
    let core_ref = match r.core {
        Some(c) => txn.cores(&[c])?.into_iter().next().map(|c| c.r#ref).unwrap_or_default(),
        None => String::new(),
    };
    // The five heaviest memories and every trigger (model §8.5).
    let mut rows = txn.identity_lineage(r.seq)?;
    rows.sort_by(|a, b| b.weight.abs().total_cmp(&a.weight.abs()));
    let mut keep: Vec<LineageRow> = Vec::new();
    for (i, l) in rows.into_iter().enumerate() {
        if i < 5 || l.trigger {
            keep.push(l);
        }
    }
    let mut lineage = Vec::new();
    for l in &keep {
        lineage.push(lineage_to_wire(txn, l)?);
    }
    Ok(IdentityChangeEntry {
        agent_id: agent.to_string(),
        change: r.seq,
        at: Some(ms_timestamp(r.at)),
        kind: r.change.to_wire(),
        facet: r.facet.to_wire(),
        core_ref,
        text_before: text(r.text_before)?,
        text_after: text(r.text_after)?,
        lineage,
        actor: r.actor.clone(),
        reason: r.reason.clone(),
        etag_after: r.etag_after.clone(),
    })
}

/// The stores a feed call reads: the admin's `agents` or `all`, or the one the call is bound to.
type Target = (AgentId, Arc<dyn Store>);

fn targets(ctx: &Ctx, input: &IdentityChangesInput) -> Result<Vec<Target>, ApiError> {
    if !ctx.is_admin() {
        if input.all {
            return Err(ApiError::forbidden("only the admin reads the changes of every agent").field("all"));
        }
        let own = ctx.agent()?.clone();
        if input.agents.iter().any(|a| *a != own) {
            return Err(ApiError::not_found("no such agent").field("agents"));
        }
        return Ok(vec![(own, ctx.store()?.clone())]);
    }
    if input.all && !input.agents.is_empty() {
        return Err(ApiError::invalid("agents", "give agents or all, not both"));
    }
    let mut out = Vec::new();
    if input.all {
        let mut after: Option<AgentId> = None;
        loop {
            let page = ctx.engine.stores.backend().registry().stores(after.as_ref(), 200)?;
            let Some(last) = page.last().map(|r| r.agent.clone()) else { break };
            for rec in page {
                if rec.state == AgentState::Active {
                    if let Some((_, s)) = ctx.engine.stores.active(&rec.agent)? {
                        out.push((rec.agent, s));
                    }
                }
            }
            after = Some(last);
        }
    } else if !input.agents.is_empty() {
        for (i, a) in input.agents.iter().enumerate() {
            check_id_grammar(&format!("agents[{i}]"), a)?;
            if out.iter().any(|(x, _)| x == a) {
                continue;
            }
            let (_, s) = ctx
                .engine
                .stores
                .active(a)?
                .ok_or_else(|| ApiError::not_found("no such agent").field(format!("agents[{i}]")))?;
            out.push((a.clone(), s));
        }
    } else if let Some(a) = &ctx.grant.agent {
        out.push((a.clone(), ctx.store()?.clone()));
    } else {
        return Err(ApiError::invalid("agents", "give agents, all, or meta.agent"));
    }
    Ok(out)
}

pub fn changes(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: IdentityChangesInput = decode_input(input)?;
    let mut facets = Vec::new();
    for (i, f) in input.facets.iter().enumerate() {
        facets.push(Facet::from_wire(*f).ok_or_else(|| ApiError::invalid(format!("facets[{i}]"), "unknown facet"))?);
    }
    let mut kinds = Vec::new();
    for (i, k) in input.kinds.iter().enumerate() {
        kinds.push(IdentityChangeKind::from_wire(*k).ok_or_else(|| ApiError::invalid(format!("kinds[{i}]"), "unknown kind"))?);
    }
    let cursor = match &input.cursor {
        Some(c) => Some(Pos::parse(c).ok_or_else(|| ApiError::invalid("cursor", "not a cursor of this feed"))?),
        None => None,
    };
    let q = IdentityQuery {
        since: input.since.as_ref().map(agent_memory_proto::time::timestamp_ms),
        facets,
        kinds,
        ..Default::default()
    };
    let page = CHANGES_PAGE as usize;
    let mut rows: Vec<(Pos, IdentityChangeEntry)> = Vec::new();
    for (agent, store) in targets(ctx, &input)? {
        let txn = store.read()?;
        for r in store_rows(txn.as_ref(), &agent, &q, cursor.as_ref(), page + 1)? {
            let pos = Pos {
                at: r.at,
                agent: agent.clone(),
                seq: r.seq,
            };
            rows.push((pos, entry(txn.as_ref(), &agent, &r)?));
        }
    }
    // Newest first; at one instant by agent id, then the later change first.
    rows.sort_by(|a, b| {
        b.0.at
            .cmp(&a.0.at)
            .then_with(|| a.0.agent.cmp(&b.0.agent))
            .then_with(|| b.0.seq.cmp(&a.0.seq))
    });
    let next_cursor = (rows.len() > page).then(|| rows[page - 1].0.render());
    rows.truncate(page);
    let mut text = String::new();
    for (_, e) in &rows {
        text.push_str(&format!(
            "{} {} change {} {} {}\n",
            e.agent_id,
            agent_memory_proto::time::format_day(e.at.as_ref().map_or(0, agent_memory_proto::time::timestamp_ms)),
            e.change,
            crate::model::identity::IdentityChangeKind::from_wire(e.kind).map_or("", |k| k.word()),
            e.core_ref
        ));
    }
    let mut o = Output::new(&IdentityChangesOutput {
        changes: rows.into_iter().map(|r| r.1).collect(),
        next_cursor: next_cursor.clone(),
    });
    o.next_cursor = next_cursor;
    o.text = Some(crate::sanitize::for_render(&text));
    Ok(o)
}
