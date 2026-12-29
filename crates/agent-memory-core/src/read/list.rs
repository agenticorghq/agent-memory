//! `list` (interfaces §8.11): structured listing, counts and timelines over one store.
//!
//! | Mode | Sees |
//! | --- | --- |
//! | `items` (default), `count` | memories current at now, or at `as_of` |
//! | `timeline` | every non-retired version, whatever its validity, oldest first |
//!
//! Graph filters (`subject`, `predicate`, `object`, `about`) see a memory from its link stage; in
//! E0 they match the names the memory was written with (E1 resolves them to nodes). `source`
//! (a URI, `s-` ref or document name), `anchor` and `group_by source` read the anchors (C4a);
//! `min_salience`, `emotion`, `order: salience` and `group_by: emotion` read the appraisal (P1b).

use agent_memory_proto::time::{format_day, parse_duration_ms, timestamp_ms};
use agent_memory_proto::v1::{CountGroup, ListInput, ListMode, ListOutput};

use crate::dispatch::{decode_input, Ctx, Output};
use crate::error::ApiError;
use crate::model::enums::{Kind, Status};
use crate::model::query::*;
use crate::model::{memory_to_wire, rule_ends};
use crate::read::said_by::SaidBy;
use crate::render::{memory_line, rule_line, Text};
use crate::sanitize::for_render;
use crate::text::name_key;
use crate::write::intake::{resolve, valid_predicate};

/// `limit` 1-1,000, default 50, opaque offset cursor (`o:<n>`); `timeline` with `as_of` answers
/// `invalid_input` (interfaces §8.11, round 13).
pub const DEFAULT_LIMIT: u32 = 50;
pub const MAX_LIMIT: u32 = 1000;

fn group_by(word: &str) -> Result<GroupBy, ApiError> {
    Ok(match word {
        "kind" => GroupBy::Kind,
        "predicate" => GroupBy::Predicate,
        "subject" => GroupBy::Subject,
        "day" => GroupBy::Day,
        "month" => GroupBy::Month,
        "emotion" => GroupBy::Emotion,
        "session" => GroupBy::Session,
        "source" => GroupBy::Source,
        _ => {
            return Err(ApiError::invalid(
                "group_by",
                "kind, predicate, subject, emotion, day, month, source or session",
            ))
        }
    })
}

/// Builds the store query of a `list` input.
fn build(ctx: &Ctx, input: &ListInput, mode: ListMode) -> Result<MemoryQuery, ApiError> {
    if input.min_salience.is_some_and(|s| !(0.0..=1.0).contains(&s)) {
        return Err(ApiError::invalid("min_salience", "min_salience is between 0 and 1"));
    }
    if input.emotion.is_some_and(|e| !(1..=7).contains(&e)) {
        return Err(ApiError::invalid(
            "emotion",
            "neutral, joy, sadness, fear, anger, disgust or surprise",
        ));
    }
    let mut filter = MemoryFilter::current(ctx.now);
    filter.own_trajectory = ctx.meta.trajectory.clone();
    if !input.statuses.is_empty() {
        filter.statuses = input
            .statuses
            .iter()
            .enumerate()
            .map(|(i, s)| Status::from_wire(*s).ok_or_else(|| ApiError::invalid(format!("statuses[{i}]"), "unknown status")))
            .collect::<Result<_, _>>()?;
    }
    filter.at = match (mode, &input.as_of) {
        (ListMode::Timeline, Some(_)) => {
            return Err(ApiError::invalid(
                "as_of",
                "a timeline shows every version; use valid_between to bound it",
            ))
        }
        (ListMode::Timeline, None) => TimeSel::Any,
        (_, Some(t)) => TimeSel::AsOf(timestamp_ms(t)),
        (_, None) => TimeSel::Current(ctx.now),
    };
    let mut q = MemoryQuery::new(filter);
    for (i, k) in input.kinds.iter().enumerate() {
        q.kinds
            .push(Kind::from_wire(*k).ok_or_else(|| ApiError::invalid(format!("kinds[{i}]"), "unknown kind"))?);
    }
    q.subject = input.subject.as_deref().map(name_key);
    q.object = input.object.as_deref().map(name_key);
    q.about = input.about.as_deref().map(name_key);
    if let Some(p) = &input.predicate {
        if !valid_predicate(p) {
            return Err(ApiError::invalid(
                "predicate",
                "a predicate is upper snake case, 2 to 48 characters",
            ));
        }
        q.predicate = Some(p.clone());
    }
    q.tags = input.tags.clone();
    q.text = input.text.clone().filter(|t| !t.trim().is_empty());
    if let Some(w) = &input.valid_between {
        let (Some(from), Some(to)) = (&w.from, &w.to) else {
            return Err(ApiError::invalid("valid_between", "valid_between needs from and to"));
        };
        let (from, to) = (timestamp_ms(from), timestamp_ms(to));
        if from >= to {
            return Err(ApiError::invalid("valid_between", "from must be before to"));
        }
        q.valid_from_in = Some((from, to));
    }
    q.session = input.session.clone().filter(|s| !s.is_empty());
    // C4a: `--source X [--anchor '#a']` (X a URI, `s-` ref or the document's name).
    match (input.source.as_deref().filter(|s| !s.trim().is_empty()), &input.anchor) {
        (Some(s), anchor) => {
            let txn = ctx.store()?.read()?;
            q.source = Some(crate::write::sources::resolve(txn.as_ref(), s, "source")?.rid);
            q.anchor = anchor
                .as_deref()
                .filter(|a| !a.trim().is_empty())
                .map(|a| crate::write::sources::normalize_anchor(Some(a)));
        }
        (None, Some(_)) => return Err(ApiError::invalid("anchor", "anchor needs source")),
        (None, None) => {}
    }
    q.stale = input.stale;
    q.min_salience = input.min_salience;
    q.emotion = input.emotion;
    q.order = match input.order.as_deref() {
        None if mode == ListMode::Timeline => Order::Oldest,
        None | Some("newest") => Order::Newest,
        Some("oldest") => Order::Oldest,
        Some("salience") => Order::Salience,
        Some(_) => return Err(ApiError::invalid("order", "newest, oldest or salience")),
    };
    q.limit = input.limit.unwrap_or(DEFAULT_LIMIT);
    if q.limit == 0 || q.limit > MAX_LIMIT {
        return Err(ApiError::invalid("limit", "limit is 1 to 1,000"));
    }
    if let Some(c) = &input.cursor {
        q.offset = c
            .strip_prefix("o:")
            .and_then(|n| n.parse().ok())
            .ok_or_else(|| ApiError::invalid("cursor", "not a cursor of this listing"))?;
    }
    Ok(q)
}

/// The windows of `around` (FX-12): `after: d` → `(anchor, anchor + d]`, `before: d` →
/// `[anchor − d, anchor)`, both when both are given; the anchor itself excluded.
fn around(ctx: &Ctx, input: &ListInput, q: &mut MemoryQuery) -> Result<(), ApiError> {
    let Some(a) = &input.around else { return Ok(()) };
    let edge_end = match a.edge.as_deref() {
        None | Some("start") => false,
        Some("end") => true,
        Some(_) => return Err(ApiError::invalid("around.edge", "start or end")),
    };
    let dur = |v: &Option<String>, field: &str| -> Result<Option<i64>, ApiError> {
        v.as_deref()
            .map(|d| parse_duration_ms(d).ok_or_else(|| ApiError::invalid(field, "a duration such as 30m, 36h or 7d")))
            .transpose()
    };
    let (before, after) = (dur(&a.before, "around.before")?, dur(&a.after, "around.after")?);
    if before.is_none() && after.is_none() {
        return Err(ApiError::invalid("around", "around needs before, after or both"));
    }
    let anchor = resolve(&*ctx.store()?.read()?, &a.r#ref, "around.ref")?;
    let t = if edge_end {
        anchor.valid_to.unwrap_or(anchor.valid_from)
    } else {
        anchor.valid_from
    };
    if let Some(d) = after {
        q.around.push(AroundWindow {
            lo: t,
            hi: t + d,
            lo_inclusive: false,
            hi_inclusive: true,
        });
    }
    if let Some(d) = before {
        q.around.push(AroundWindow {
            lo: t - d,
            hi: t,
            lo_inclusive: true,
            hi_inclusive: false,
        });
    }
    q.exclude = Some(anchor.rid);
    Ok(())
}

pub fn handle(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: ListInput = decode_input(input)?;
    let mode = match input.mode {
        None => ListMode::Items,
        Some(m) => ListMode::try_from(m)
            .ok()
            .filter(|m| *m != ListMode::Unspecified)
            .ok_or_else(|| ApiError::invalid("mode", "items, count or timeline"))?,
    };
    let groups_by = input.group_by.as_deref().map(group_by).transpose()?;
    let mut q = build(ctx, &input, mode)?;
    around(ctx, &input, &mut q)?;
    let txn = ctx.store()?.read()?;
    let mut text = Text::new();
    let mut out = ListOutput::default();
    let mut next_cursor = None;
    if mode == ListMode::Count {
        let groups = txn.count(&q, groups_by.unwrap_or(GroupBy::None))?;
        out.total = groups.iter().map(|(_, n)| n).sum();
        text.line("COUNT", format!("total {}", out.total));
        if groups_by.is_some() {
            for (key, count) in &groups {
                text.line("COUNT", format!("- {}: {count}", for_render(key)));
            }
            out.groups = groups.into_iter().map(|(key, count)| CountGroup { key, count }).collect();
        }
    } else {
        let page = txn.query(&q)?;
        out.total = page.total;
        next_cursor = page.next_offset.map(|o| format!("o:{o}"));
        // List is explicit inspection. Preserve paging and counts while marking
        // unsupported background insights as unsuitable for automatic reuse.
        let unsupported = super::insight::unsupported_insights(&*txn, &page.items, ctx.now)?;
        let said_by = SaidBy::load(&*txn, &page.items.iter().map(|m| m.rid).collect::<Vec<_>>())?;
        for m in &page.items {
            if unsupported.contains(&m.rid) {
                let mut row = memory_to_wire(m, &*txn, None)?;
                row.stale = true;
                out.memories.push(row);
                text.line("LIST", memory_line(&m.r#ref, Some("stale insight"), &m.text, m.trust));
                continue;
            }
            if m.kind() == Kind::Rule {
                let (t, a) = rule_ends(&*txn, m)?;
                text.rule(rule_line(&m.r#ref, m.polarity, &t, a.as_deref(), &m.text));
            } else {
                let line = memory_line(&m.r#ref, Some(&format_day(m.valid_from)), &m.text, m.trust);
                text.line("LIST", said_by.sign(m.rid, line));
            }
            out.memories.push(memory_to_wire(m, &*txn, None)?);
        }
        if let Some(by) = groups_by {
            out.groups = txn
                .count(&q, by)?
                .into_iter()
                .map(|(key, count)| CountGroup { key, count })
                .collect();
        }
    }
    let rendered = text.render();
    if ctx.render_text() {
        out.text = rendered.clone();
    }
    let mut o = Output::new(&out);
    o.total = Some(out.total);
    o.next_cursor = next_cursor;
    o.text = Some(rendered);
    Ok(o)
}
