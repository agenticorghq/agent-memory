//! What a new memory may replace. The comparison in the background ends an old memory only when it is sure, and a new
//! rule often doesn't say which one it is about. Whoever saves it knows. So the answer to `remember` names the similar
//! memories that still hold, and the same text sent again with `replaces` ends one of them ([`link_saved`]).

use std::time::{Duration, Instant};

use crate::dispatch::Ctx;
use crate::error::ApiError;
use crate::model::enums::{Sensitivity, Status};
use crate::model::memory::WISH_TAG;
use crate::pipeline::neighbors::Finder;
use crate::ports::{EmbedError, EmbedderState, Purpose};
use crate::proto::v1::EventKind;
use crate::read::said_by::SaidBy;
use crate::sanitize::{for_render, FENCE_CLOSE, FENCE_OPEN};
use crate::storage::*;

use super::intake::{resolve, supersede_change, Prepared};

/// The most memories that are named.
const MOST: usize = 3;
/// How alike two memories must be to be compared, and how likely it must then be that they have to do with each other. That is
/// far too little to end one, and enough to ask. The most alike one is named even if that seems unlikely: news told in passing
/// ("Callum got his first pay from the boatyard" and "Callum is looking for a job") looks unrelated to the verifier, and agents
/// end most of the outdated ones that they see and seldom one that still holds (`docs/plans/v2.2-ask-when-saving.md`).
const ALIKE: f32 = 0.80;
const RELATED: f32 = 0.01;
/// How long the answer to a save waits for all of this, for instance if other work keeps the models busy.
const WAIT: Duration = Duration::from_millis(500);
/// Recall embeds its questions in the same queue. When more than this wait in it, a save doesn't ask.
const QUEUE: usize = 2;
/// The longest text that is shown of each, in characters.
const SHOWN: usize = 200;

/// The current memories that the one just saved may replace, the most alike first, each with who said it. Empty when the
/// models can't tell, or not in time.
pub(super) fn find(ctx: &Ctx, saved: &str) -> Result<Vec<(Memory, Option<String>)>, ApiError> {
    let engine = ctx.engine;
    let (Some(embedder), Some(verifier)) = (engine.embedder.clone(), engine.verifier.clone()) else {
        return Ok(vec![]);
    };
    if embedder.state() != EmbedderState::Ready || !verifier.ready() || engine.query_pool.waiting() > QUEUE {
        return Ok(vec![]);
    }
    let store = ctx.store()?;
    let new = resolve(&*store.read()?, saved, "text")?;
    // What a task in progress learned waits for its end, and may then be dropped.
    if new.status != Status::Active {
        return Ok(vec![]);
    }
    let asked = ctx.meta.deadline_ms.map(|ms| ctx.started + Duration::from_millis(ms.into()));
    let until = asked.map_or(Instant::now() + WAIT, |asked| asked.min(Instant::now() + WAIT));
    let text = new.text.clone();
    let handle = engine.query_pool.submit(move || {
        let mut vectors = embedder.embed(Purpose::Document, &[text.as_str()])?;
        vectors.pop().ok_or_else(|| EmbedError("the embedder returned no vector".into()))
    });
    let Some(Ok(vector)) = handle.wait_until(until) else {
        handle.abandon();
        return Ok(vec![]);
    };
    let near = {
        let txn = store.read()?;
        let Some(finder) = Finder::open(engine, ctx.agent()?, &*txn, ctx.now)? else {
            return Ok(vec![]);
        };
        let near = finder.around(&new, &vector, ALIKE)?;
        let said_by = SaidBy::load(&*txn, &near.iter().map(|m| m.rid).collect::<Vec<_>>())?;
        let ends = |old: &Memory| supersede_change(old, new.trust, new.valid_from, "").is_ok() && !said_by.repeats(&new, old);
        let near = near.into_iter().filter(ends).take(MOST);
        near.map(|m| {
            let by = said_by.note(m.rid);
            (m, by)
        })
        .collect::<Vec<_>>()
    };
    let left = until.saturating_duration_since(Instant::now());
    if near.is_empty() || left.is_zero() {
        return Ok(vec![]);
    }
    let pairs: Vec<(&str, &str)> = near.iter().map(|(old, _)| (new.text.as_str(), old.text.as_str())).collect();
    let Ok(Some(relations)) = verifier.relate_within(&pairs, left) else {
        return Ok(vec![]);
    };
    let named = near.into_iter().zip(relations).enumerate();
    let named = named.filter(|(i, (_, r))| *i == 0 || r.related() >= RELATED);
    Ok(named.map(|(_, (old, _))| old).collect())
}

/// What the answer says about them.
pub(super) fn tell(similar: &[(Memory, Option<String>)]) -> String {
    if similar.is_empty() {
        return String::new();
    }
    let line = |(m, said_by): &(Memory, Option<String>)| {
        let mut text = for_render(&m.text);
        if let Some((end, _)) = text.char_indices().nth(SHOWN) {
            text = format!("{}...", text[..end].trim_end());
        }
        let by = said_by.as_ref().map(|by| format!(" {by}")).unwrap_or_default();
        format!("- {}: {text}{by}\n", m.r#ref)
    };
    let lines: String = similar.iter().map(line).collect();
    format!(
        "similar, and still current:\n{FENCE_OPEN}\n{lines}{FENCE_CLOSE}\nIf what you saved makes one of them outdated, send the same text again with its ref in `replaces`: the old one ends, and nothing is saved twice. If both hold, do nothing.\n"
    )
}

/// When the same writer has saved this very text already, that memory replaces the one that `p` names, from the moment it
/// began, and nothing is saved again. Agents send only the text the second time, so a kind, a detail, a tag or a time counts
/// only if it is given. Returns both. `None`: there is no such memory.
pub(super) fn link_saved(txn: &mut dyn WriteTxn, p: &Prepared, now: Millis) -> Result<Option<(Memory, Memory)>, ApiError> {
    let Some((r, field)) = &p.replaces else { return Ok(None) };
    let old = resolve(txn, r, field)?;
    let new = &p.memory.memory;
    if p.source.is_some() {
        return Ok(None);
    }
    let details = |txn: &dyn WriteTxn, m: &Memory| -> Result<Option<String>, ApiError> {
        Ok(txn.details(&[m.rid])?.into_iter().next().map(|(_, d)| d))
    };
    let mut there = None;
    for m in txn.memories(&txn.by_text_hash(new.text_hash)?)? {
        let same = m.text == new.text && m.created_by == new.created_by && m.trust == new.trust;
        let adds = p.kind_given && m.kind() != new.kind()
            || p.detail.is_some() && details(txn, &m)? != p.detail
            || new.triple.is_some() && m.triple != new.triple
            || new.sensitivity == Sensitivity::Personal && m.sensitivity != new.sensitivity
            || new.tags.iter().any(|t| t != WISH_TAG && !m.tags.contains(t));
        let holds =
            m.status == Status::Active && m.valid_to.is_none_or(|t| t > now) && (new.valid_to.is_none() || new.valid_to == m.valid_to);
        let since = m.valid_from >= old.valid_from && (new.valid_from == now || new.valid_from == m.valid_from);
        if same && !adds && holds && since && m.rid != old.rid {
            there = Some(m);
        }
    }
    let Some(mut m) = there else { return Ok(None) };
    let mut changes = vec![supersede_change(&old, m.trust, m.valid_from, field)?];
    // The old one holds again after a change for a time, but not after one that has been replaced itself.
    let mut next = MemoryQuery::new(MemoryFilter {
        at: TimeSel::Any,
        ..MemoryFilter::current(now)
    });
    next.standing = Some(Standing::Replaces(m.rid));
    next.limit = 1;
    if txn.query(&next)?.items.is_empty() {
        super::interval::preserve_tail(txn, &old, m.valid_to, now)?;
    }
    // An agent may add that it is a wish when it hears of the older one.
    if let Some(tag) = new.tags.iter().find(|t| *t == WISH_TAG && !m.tags.contains(t)) {
        m.tags.push(tag.clone());
        changes.push(MemoryChange {
            rid: m.rid,
            tags: Some(m.tags.clone()),
            ..Default::default()
        });
    }
    if m.supersedes.is_none() {
        m.supersedes = Some(old.rid);
        changes.push(MemoryChange {
            rid: m.rid,
            supersedes: Some(m.supersedes),
            ..Default::default()
        });
    }
    txn.update_memories(&changes)?;
    txn.put_links(&[Link {
        from: m.rid,
        kind: LinkType::Supersedes,
        to: old.rid,
        weight: 1.0,
        created_at: now,
    }])?;
    txn.append_events(&[NewEvent {
        at: now,
        kind: EventKind::Superseded as i32,
        subject: format!("m:{}", old.id.hyphenated()),
        session: new.session.clone(),
        data: vec![("by".into(), m.r#ref.clone())],
    }])?;
    Ok(Some((m, old)))
}
