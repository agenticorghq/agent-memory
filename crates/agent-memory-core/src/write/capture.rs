//! `capture` (ingestion §4): a conversation becomes one episode row with its messages (the unit
//! extraction reads); outcome, feedback and observation events become event memories with their
//! signals (`capture_events`). A hook payload is the server's: its adapters turn it into these
//! events before the engine sees the call, so a raw hook at the engine answers `unsupported`.
//!
//! Message trust: `user` and `system` take the connection's content trust, `assistant` is
//! `agent`, `tool` is `external`; a declared source above what the connection may assert is
//! lowered to it. A message that a host also wrote as a memory (same session, same text) is tied
//! to it, so extraction evidence reaches the raw turn.

use agent_memory_proto::time::timestamp_ms;
use agent_memory_proto::v1::capture_event::Event;
use agent_memory_proto::v1::{CaptureAccepted, CaptureInput, CaptureOutput};
use prost::Message;

use crate::dispatch::idempotency::{self, Done};
use crate::dispatch::{decode_input, Ctx, Output};
use crate::error::ApiError;
use crate::model::enums::{Stage, Trust};
use crate::model::{short_ref, RefKind};
use crate::redact::redact;
use crate::runtime::lanes::Priority;
use crate::sanitize::sanitize;
use crate::storage::*;
use crate::text::{normalize_gist, text_hash};
use crate::write::capture_events;

/// Events per call, messages per episode, bytes per episode (ingestion §4).
pub const MAX_EVENTS: usize = 50;
pub const MAX_MESSAGES: usize = 200;
pub const MAX_BYTES: usize = 256 * 1024;

fn cut(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// The trust of a message: by role, lowered to what the connection may assert.
fn message_trust(role: &str, declared: Option<i32>, connection: Trust) -> Result<Trust, ApiError> {
    let by_role = match role {
        "user" | "system" => connection,
        "assistant" => Trust::Agent,
        "tool" => Trust::External,
        _ => return Err(ApiError::invalid("role", "a role is user, assistant, tool or system")),
    };
    let t = match declared.and_then(Trust::from_wire) {
        Some(d) => d,
        None => by_role,
    };
    Ok(if t.rank() > connection.rank() { connection } else { t })
}

/// One prepared event of a call.
enum Item {
    Episode(NewEpisode),
    Event(Box<capture_events::Planned>),
}

pub fn handle(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: CaptureInput = decode_input(input)?;
    ctx.set_input(&input);
    if input.hook.is_some() {
        return Err(ApiError::unsupported("a hook payload is parsed by the server's adapters, not by the engine").field("hook"));
    }
    if input.events.is_empty() || input.events.len() > MAX_EVENTS {
        return Err(ApiError::invalid("events", "1 to 50 events"));
    }
    // Episodes and observations are low-priority captures, outcomes and feedback always accepted
    // (ingestion §3.5); host capture has its own bucket.
    let priority = input
        .events
        .iter()
        .all(|e| e.event.as_ref().is_some_and(capture_events::is_priority));
    let class = if priority {
        crate::runtime::backpressure::WriteClass::Always
    } else {
        crate::runtime::backpressure::WriteClass::LowCapture
    };
    crate::runtime::backpressure::admit(ctx, class)?;
    if let (Some(rates), false) = (ctx.engine.rates.as_ref(), ctx.meta.dry_run) {
        rates
            .admit_capture(&ctx.caller.credential, input.events.len() as u32, ctx.now)
            .map_err(|after| {
                let mut e = ApiError::new(
                    agent_memory_proto::v1::ErrorCode::Busy,
                    "the capture rate limit is reached; retry later",
                );
                e.retry_after_ms = Some(after.max(1));
                e
            })?;
    }
    let now = ctx.now;
    let connection = ctx.grant.trust;
    let session = ctx.session_id();
    let sess_write = ctx.meta.session.as_ref().map(|s| SessionWrite {
        id: s.id.clone(),
        parent: s.parent.clone(),
        label: s.label.clone(),
        model: s.model.clone(),
        now,
    });
    let extract = ctx.engine.cfg.extract_jobs;
    // Prepare every episode outside the lane: redaction and trust are pure.
    let mut prepared = Vec::new();
    for (i, ev) in input.events.iter().enumerate() {
        let at = ev.at.as_ref().map_or(now, timestamp_ms);
        let Some(event) = &ev.event else {
            return Err(ApiError::invalid(
                format!("events[{i}]"),
                "an event is an episode, outcome, feedback or observation",
            ));
        };
        let e = match event {
            Event::Episode(e) => e,
            other => {
                prepared.push(Item::Event(Box::new(capture_events::plan(ctx, i, at, other)?)));
                continue;
            }
        };
        if e.messages.is_empty() || e.messages.len() > MAX_MESSAGES {
            return Err(ApiError::invalid(format!("events[{i}].messages"), "1 to 200 messages"));
        }
        let mut budget = MAX_BYTES;
        let mut messages = Vec::with_capacity(e.messages.len());
        for (j, m) in e.messages.iter().enumerate() {
            let field = format!("events[{i}].messages[{j}]");
            let source = message_trust(&m.role, m.source, connection).map_err(|x| x.field(format!("{field}.role")))?;
            let text = sanitize(&redact(cut(&m.text, budget)).text);
            budget = budget.saturating_sub(text.len());
            messages.push(EpisodeMessage {
                seq: j as u32,
                role: m.role.clone(),
                source,
                name: m.name.clone(),
                text,
                memories: vec![],
            });
        }
        let id = ctx.engine.ids.uuid_v7(now);
        let min_trust = messages.iter().map(|m| m.source).min_by_key(|t| t.rank()).unwrap_or(connection);
        let bytes = messages.iter().map(|m| m.text.len() as u64).sum();
        prepared.push(Item::Episode(NewEpisode {
            episode: Episode {
                rid: EpisodeRid(0),
                id,
                r#ref: short_ref(RefKind::Episode, &id),
                session: session.clone(),
                trajectory: ctx.meta.trajectory.clone(),
                created_by: ctx.caller.credential.clone(),
                min_trust,
                bytes,
                occurred_at: at,
                recorded_at: now,
                state: if extract { EpisodeState::Queued } else { EpisodeState::Stored },
                extracted_at: None,
            },
            messages,
        }));
    }
    let (applied, revision) = idempotency::write(ctx, Priority::Foreground, move |txn| {
        if let Some(s) = &sess_write {
            txn.put_session(s)?;
        }
        let mut accepted = Vec::new();
        let mut affected = Vec::new();
        for (i, item) in prepared.into_iter().enumerate() {
            let mut ep = match item {
                Item::Event(plan) => {
                    let (r#ref, id) = capture_events::apply(txn, *plan, now)?;
                    affected.push(id);
                    accepted.push(CaptureAccepted {
                        event: i as u32,
                        r#ref: Some(r#ref),
                        episode: None,
                        stage: Stage::Received.to_wire(),
                    });
                    continue;
                }
                Item::Episode(ep) => ep,
            };
            tie_to_memories(txn, &mut ep);
            let r#ref = ep.episode.r#ref.clone();
            let rid = txn.put_episode(&ep)?;
            if extract {
                txn.enqueue(&[NewJob {
                    kind: JobKind::Extract,
                    target: format!("e:{}", rid.0),
                    priority: 100,
                    next_attempt_at: now,
                }])?;
            }
            affected.push(ep.episode.id.hyphenated());
            accepted.push(CaptureAccepted {
                event: i as u32,
                r#ref: None,
                episode: Some(r#ref),
                stage: Stage::Received.to_wire(),
            });
        }
        let out = CaptureOutput { accepted, need_file: None };
        Ok(Done {
            data: out.encode_to_vec(),
            affected,
        })
    })?;
    let mut out = applied.output(revision);
    let cap = CaptureOutput::decode(out.data.as_slice()).unwrap_or_default();
    out.text = Some(format!(
        "ok {}\n",
        cap.accepted
            .iter()
            .filter_map(|a| a.episode.as_deref().or(a.r#ref.as_deref()))
            .collect::<Vec<_>>()
            .join(" ")
    ));
    Ok(out)
}

/// Ties each message to the memories of the same session whose text is the message's.
fn tie_to_memories(txn: &mut dyn WriteTxn, ep: &mut NewEpisode) {
    let Some(session) = ep.episode.session.clone() else { return };
    for m in &mut ep.messages {
        let Ok(rids) = txn.by_text_hash(text_hash(&m.text)) else { continue };
        let Ok(found) = txn.memories(&rids) else { continue };
        let want = normalize_gist(&m.text);
        m.memories = found
            .into_iter()
            .filter(|x| {
                x.session.as_deref() == Some(session.as_str())
                    && x.origin == crate::model::memory::Origin::Remember
                    && normalize_gist(&x.text) == want
            })
            .map(|x| x.rid)
            .collect();
        m.memories.sort();
    }
}
