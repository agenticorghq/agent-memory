//! Turn-start Context. Resolve all dynamic content in one read transaction, then compare the
//! store generation on a new snapshot before exposing bytes or consuming the session primer.
mod cache;
mod pack;
mod profile;

pub(crate) use cache::Cache;

use agent_memory_proto::time::ms_timestamp;
use agent_memory_proto::v1::{BriefEntry, ContextInput, ContextOutput, MemoryBrief, PinnedBlock, RuleVia};

use crate::dispatch::{Ctx, Output};
use crate::error::ApiError;
use crate::model::enums::{RuleScope, Status};
use crate::read::entities::{resolve, Resolved};
use crate::read::privacy::Privacy;
use crate::read::{context, recall, reminders, walk, wishes};
use crate::storage::*;
use crate::text::estimate_tokens;

const DEFAULT_BUDGET: u32 = 512;

pub(super) fn handle(ctx: &Ctx, input: &ContextInput) -> Result<Output, ApiError> {
    let budget = input.max_tokens.unwrap_or(DEFAULT_BUDGET);
    if !(1..=recall::MAX_MAX_TOKENS).contains(&budget) {
        return Err(ApiError::invalid("max_tokens", "brief budget must be between 1 and 32,000"));
    }
    if input.task.as_ref().is_some_and(|q| q.len() > recall::MAX_QUERY) {
        return Err(ApiError::invalid("task", "task is at most 2,000 bytes"));
    }
    if input.bound_user.as_ref().is_some_and(|s| s.is_empty() || s.len() > 161) {
        return Err(ApiError::invalid("bound_user", "use a person ref, UUID or external identity"));
    }
    if input.touched.as_ref().is_some_and(|t| t.entities.len() > recall::MAX_ABOUT) {
        return Err(ApiError::invalid("touched.entities", "at most 32 entities"));
    }
    for attempt in 0..8 {
        if let Some(out) = read(ctx, input, budget)? {
            return Ok(out);
        }
        if attempt >= 1 {
            std::thread::sleep(std::time::Duration::from_millis(2));
        } else {
            std::thread::yield_now();
        }
    }
    Err(ApiError::busy_because("the store changed during hydration; retry", 100))
}

fn active_rules(
    txn: &dyn ReadTxn,
    now: Millis,
    privacy: &Privacy,
    rules: &[walk::RuleNodes],
    seeds: &[(NodeRid, String)],
) -> Result<Vec<walk::Delivery>, ApiError> {
    let mut result: Vec<_> = rules
        .iter()
        .filter(|r| r.rule.status == Status::Active && r.rule.rule_scope == Some(RuleScope::Always))
        .map(|r| walk::Delivery {
            rule: r.clone(),
            via: RuleVia::Always,
            path: Vec::new(),
        })
        .collect();
    result.sort_by(|x, y| {
        let a = &x.rule.rule;
        let b = &y.rule.rule;
        a.rule_key
            .as_ref()
            .unwrap_or(&a.r#ref)
            .cmp(b.rule_key.as_ref().unwrap_or(&b.r#ref))
            .then(a.r#ref.cmp(&b.r#ref))
    });
    if !seeds.is_empty() {
        let starts: Vec<_> = seeds.iter().map(|(id, name)| (walk::Key::Node(*id), name.clone())).collect();
        let ids: Vec<_> = seeds.iter().map(|(id, _)| *id).collect();
        let needs_walk = rules.iter().any(|r| {
            r.rule.status == Status::Active
                && r.rule.rule_scope != Some(RuleScope::Always)
                && !r.target.is_some_and(|id| ids.contains(&id))
                && !r.applies_to.is_some_and(|id| ids.contains(&id))
        });
        let paths = if needs_walk {
            walk::walk_scoped(txn, &MemoryFilter::current(now), &starts, &[], 3, privacy)?
        } else {
            walk::Walk::default()
        };
        if paths.truncated {
            return Err(ApiError::invalid(
                "touched.entities",
                "narrow the touched set to resolve all applicable rules",
            ));
        }
        result.extend(
            walk::deliver(rules, &ids, &paths)
                .into_iter()
                .filter(|r| r.rule.rule.status == Status::Active && r.rule.rule.rule_scope != Some(RuleScope::Always)),
        );
    }
    Ok(result)
}

fn staged(ctx: &Ctx, txn: &dyn ReadTxn, privacy: &Privacy, rows: &mut Vec<BriefEntry>) -> Result<(), StoreError> {
    let session = ctx.session_id().unwrap_or_else(|| format!("cred:{}", ctx.caller.credential));
    let Some(sr) = txn.session_rid(&session)? else { return Ok(()) };
    for (scope, label) in [(NoteScope::Agent, "agent"), (NoteScope::Session, "session")] {
        for note in txn.notes(scope, sr)? {
            if privacy.hides_text(&note.section) {
                continue;
            }
            let Some(text) = note.staged.filter(|s| !privacy.hides_text(s)) else {
                continue;
            };
            rows.push(BriefEntry {
                section: "staged".into(),
                r#ref: format!("staged-{label}-{}", context::etag(&note.section)),
                version: context::etag(&text),
                text: format!("{label} {} · {text}", note.section),
                support: "uncommitted".into(),
                ..Default::default()
            });
        }
    }
    Ok(())
}

fn read(ctx: &Ctx, input: &ContextInput, budget: u32) -> Result<Option<Output>, ApiError> {
    let store = ctx.store()?;
    let snapshot = store.read()?;
    let txn = snapshot.as_ref();
    let privacy = Privacy::load(txn)?;
    let scope = EpisodeEvidenceScope {
        effective_at: ctx.now,
        knowledge_revision: txn.knowledge_revision()?,
        include_untrusted: false,
    };
    let profile::Selection {
        status: user_status,
        entries: mut dynamic,
        node: bound,
        omitted: capped,
        window_limited,
    } = profile::select(ctx, txn, &privacy, input)?;
    let person = bound.as_ref().map(|n| n.rid);
    let mut seeds: Vec<_> = bound.into_iter().map(|n| (n.rid, n.name)).collect();
    let touched = input.touched.clone().unwrap_or_default();
    for name in &touched.entities {
        match resolve(txn, name)? {
            Resolved::One(n, _) if !privacy.hides_node(n.rid) => seeds.push((n.rid, n.name)),
            Resolved::Ambiguous(_) => return Err(ApiError::invalid("touched.entities", "use an unambiguous entity ref")),
            _ => {}
        }
    }
    seeds.sort_by_key(|s| s.0);
    seeds.dedup_by_key(|s| s.0);
    let entities: Vec<_> = seeds.iter().map(|s| s.0).collect();
    let rules = privacy.filter_rules(txn, walk::rules_at(txn, ctx.now)?)?;
    let delivered = active_rules(txn, ctx.now, &privacy, &rules, &seeds)?;
    let mut stable = Vec::new();
    for d in &delivered {
        let r = &d.rule.rule;
        stable.push(BriefEntry {
            section: "rule".into(),
            r#ref: r.r#ref.clone(),
            version: r.row_version.to_string(),
            text: recall::pack::delivered_line(d),
            pinned: true,
            support: "policy".into(),
            ..Default::default()
        });
    }
    // Whoever talks to one person must not follow, or show, what another one wants.
    let mut wanted = wishes::current(txn, &privacy, ctx.now)?;
    if input.bound_user.is_some() {
        wanted = profile::for_person(txn, wanted, person, &privacy, ctx.now)?;
    }
    let (listed, unlisted) = wishes::listed(txn, &wanted, ctx.now, pack::room_for_wishes(&stable, budget))?;
    for wish in listed {
        stable.push(BriefEntry {
            section: "wish".into(),
            version: context::etag(&wish.text),
            r#ref: wish.r#ref,
            text: wish.text,
            pinned: true,
            support: "asserted".into(),
            ..Default::default()
        });
    }
    let (projection, suppressed) = ctx.engine.brief_cache.project(ctx, input, txn, &privacy, scope, &rules)?;
    stable.extend(projection.iter().cloned());
    if input.include_notes.unwrap_or(true) {
        staged(ctx, txn, &privacy, &mut dynamic)?;
    }
    let watches = reminders::candidates(txn, &entities, &touched.files, &touched.tools, &privacy, ctx.now, person)?;
    for w in watches.due.iter().chain(&watches.touched) {
        dynamic.push(BriefEntry {
            section: "reminder".into(),
            r#ref: w.r#ref.clone(),
            text: w.text.clone(),
            version: w
                .schedule
                .as_ref()
                .map_or_else(|| w.created_at.to_string(), |s| s.revision.to_string()),
            support: if w.schedule.is_some() { "confirmed" } else { "touched" }.into(),
            delivery_key: reminders::delivery_key(w),
            due_at: w.schedule.as_ref().map(|s| ms_timestamp(s.due_at)),
            ..Default::default()
        });
    }
    let thread = context::thread_line(ctx, txn)?.filter(|s| !privacy.hides_text(s));
    let packed = pack::pack(stable, dynamic, budget, input.if_etag.as_deref());
    let missing = |rows: &[Watchpoint]| {
        rows.iter()
            .filter(|w| !packed.entries.iter().any(|entry| entry.r#ref == w.r#ref))
            .count() as u32
    };
    let remaining_due = watches.remaining_due.saturating_add(missing(&watches.due));
    let remaining_touched = watches.remaining_touched.saturating_add(missing(&watches.touched));
    let omitted = packed
        .omitted
        .saturating_add(capped)
        .saturating_add(unlisted)
        .saturating_add(watches.remaining_due)
        .saturating_add(watches.remaining_touched);
    let section = |name| {
        let text = pack::render_section(&packed.entries, name);
        (!text.is_empty()).then_some(text)
    };
    let deltas = section("staged");
    let reminders = section("reminder");
    drop(snapshot);
    let latest = store.read()?;
    if latest.knowledge_revision()? != scope.knowledge_revision || !privacy.is_current(latest.as_ref())? {
        ctx.engine.brief_cache.forget(ctx.agent()?);
        return Ok(None);
    }
    let revision = latest.revision()?.0;
    drop(latest);

    let session = ctx.session_id().unwrap_or_else(|| ctx.caller.credential.clone());
    let key = (ctx.agent()?.clone(), session);
    let first = ctx.engine.context_sessions.lock().map(|mut seen| seen.insert(key)).unwrap_or(true);
    let primer = input.include_primer.unwrap_or(first).then(|| context::PRIMER.to_owned());
    let mut rendered = primer.clone().unwrap_or_default();
    rendered.push_str(thread.as_deref().unwrap_or_default());
    if !packed.unchanged {
        rendered.push_str(&packed.pinned);
    }
    rendered.push_str(&packed.dynamic);
    let output = ContextOutput {
        pinned: Some(PinnedBlock {
            etag: packed.tag,
            unchanged: packed.unchanged,
            text: (!packed.unchanged).then_some(packed.pinned),
            rules: if packed.unchanged {
                vec![]
            } else {
                delivered.iter().map(walk::Delivery::to_wire).collect()
            },
        }),
        deltas,
        reminders,
        primer,
        thread,
        brief: Some(MemoryBrief {
            entries: packed.entries,
            omitted,
            over_budget: packed.over_budget,
            user_status,
            next_due: watches.next_due.map(ms_timestamp),
            remaining_due,
            remaining_touched,
            full_tokens: packed.full_tokens,
            sent_tokens: packed.sent_tokens,
            dynamic_text: packed.dynamic,
        }),
    };
    let mut out = Output::new(&output);
    out.revision = Some(revision);
    out.tokens = Some(estimate_tokens(&rendered));
    out.text = Some(rendered);
    out.truncated = omitted > 0;
    out.dropped = omitted;
    if packed.over_budget {
        out.warnings.push("rules_over_budget".into());
    }
    if window_limited {
        out.warnings.push("profile_window".into());
    }
    if suppressed {
        out.warnings.push("core_suppressed".into());
    }
    if walk::contradiction(&delivered) {
        out.warnings.push("rule_contradiction".into());
    }
    Ok(Some(out))
}
