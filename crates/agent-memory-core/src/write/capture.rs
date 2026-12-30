//! `capture` (ingestion §4): a conversation becomes one episode row with its messages (the unit
//! extraction reads); outcome, feedback and observation events become event memories with their
//! signals (`capture_events`). A hook payload is the server's: its adapters turn it into these
//! events before the engine sees the call, so a raw hook at the engine answers `unsupported`.
//!
//! Message trust: `user` and `system` take the connection's content trust, `assistant` is
//! `agent`, `tool` is `external`; a declared source above what the connection may assert is
//! lowered to it. A message that a host also wrote as a memory (same session, same text) is tied
//! to it, so extraction evidence reaches the raw turn.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use agent_memory_proto::time::timestamp_ms;
use agent_memory_proto::v1::capture_event::Event;
use agent_memory_proto::v1::{CaptureAccepted, CaptureInput, CaptureOutput};
use prost::Message;

use crate::dispatch::idempotency::{self, Done};
use crate::dispatch::{decode_input, Ctx, Output};
use crate::error::ApiError;
use crate::model::enums::{Stage, Trust};
use crate::model::thread::message_hash;
use crate::model::{short_ref, RefKind};
use crate::pipeline::distill::{Voice, Voices};
use crate::redact::{elide_base64_data_uris, redact};
use crate::runtime::lanes::Priority;
use crate::sanitize::sanitize;
use crate::storage::*;
use crate::text::{normalize_gist, text_hash};
use crate::write::authors::{self, AuthorRef};
use crate::write::capture_events;
use crate::write::entities::Asserter;
use crate::write::forget_said::{self, Edit};
use crate::write::quoted::quoted_in_answer;
use crate::write::said::{words, Limits, Models, Passage, Statements, SURE};
use crate::write::speaker::{self, Speaker};

/// Events per call, messages per episode, bytes per episode (ingestion §4).
pub const MAX_EVENTS: usize = 50;
pub const MAX_MESSAGES: usize = 200;
pub const MAX_BYTES: usize = 256 * 1024;

fn episode_size_error(event: usize) -> ApiError {
    ApiError::invalid(format!("events[{event}].messages"), "episode exceeds the 262144-byte limit")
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
    /// An episode and the authors of its messages by `seq`.
    Episode(Box<(NewEpisode, Vec<(u32, AuthorRef)>)>),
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
    let sess_write = ctx.session_write()?;
    let extract = ctx.engine.cfg.extract_jobs;
    // Prepare every episode outside the lane: redaction and trust are pure.
    let mut prepared = Vec::new();
    let mut redactions = 0u32;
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
                let planned = capture_events::plan(ctx, i, at, other)?;
                redactions += planned.prepared.redactions;
                prepared.push(Item::Event(Box::new(planned)));
                continue;
            }
        };
        if e.messages.is_empty() || e.messages.len() > MAX_MESSAGES {
            return Err(ApiError::invalid(format!("events[{i}].messages"), "1 to 200 messages"));
        }
        // The size contract is over complete decoded message text, before metadata/framing.
        // Check before redaction so a secret-heavy input cannot evade the request ceiling.
        let mut raw_bytes = 0usize;
        for m in &e.messages {
            raw_bytes = raw_bytes.checked_add(m.text.len()).ok_or_else(|| episode_size_error(i))?;
            if raw_bytes > MAX_BYTES {
                return Err(episode_size_error(i));
            }
        }
        let mut messages = Vec::with_capacity(e.messages.len());
        let mut message_authors = Vec::new();
        let mut stored_bytes = 0usize;
        for (j, m) in e.messages.iter().enumerate() {
            let field = format!("events[{i}].messages[{j}]");
            if let Some(a) = &m.author {
                message_authors.push((j as u32, AuthorRef::new(ctx, a, &format!("{field}.author"))?));
            }
            let source = message_trust(&m.role, m.source, connection).map_err(|x| x.field(format!("{field}.role")))?;
            let elided = elide_base64_data_uris(&m.text);
            let red = redact(&elided);
            redactions += red.redactions;
            let text = sanitize(&red.text);
            stored_bytes = stored_bytes.checked_add(text.len()).ok_or_else(|| episode_size_error(i))?;
            if stored_bytes > MAX_BYTES {
                return Err(episode_size_error(i));
            }
            messages.push(EpisodeMessage {
                seq: j as u32,
                role: m.role.clone(),
                source,
                name: if m.role == "user" {
                    m.name.as_deref().and_then(authors::person_name)
                } else {
                    m.name.clone()
                },
                text,
                memories: vec![],
                injected: m.injected.unwrap_or(false),
            });
        }
        let id = ctx.engine.ids.uuid_v7(now);
        let min_trust = messages.iter().map(|m| m.source).min_by_key(|t| t.rank()).unwrap_or(connection);
        let bytes = messages.iter().map(|m| m.text.len() as u64).sum();
        prepared.push(Item::Episode(Box::new((
            NewEpisode {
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
            },
            message_authors,
        ))));
    }
    // The registry learns the identities an admin connection may create before any store does.
    let named: Vec<&AuthorRef> = prepared
        .iter()
        .flat_map(|i| match i {
            Item::Episode(e) => e.1.iter().map(|x| &x.1).collect::<Vec<_>>(),
            Item::Event(p) => p.author.iter().collect(),
        })
        .collect();
    authors::announce(ctx, &named)?;
    let mut deleted = said_again(ctx, &prepared)?;
    let said_again: usize = deleted.values().map(Vec::len).sum();
    let may_create = ctx.is_admin();
    let credential = ctx.caller.credential.clone();
    let trust = ctx.grant.trust;
    let (applied, revision) = idempotency::write(ctx, Priority::Foreground, move |txn| {
        if let Some(s) = &sess_write {
            crate::write::threads::upsert(txn, s)?;
        }
        // T1: a forked session's capture leaves out the prefix its lineage already holds.
        let lineage = match &sess_write {
            Some(s) => fork_lineage(txn, &s.id)?,
            None => vec![],
        };
        let mut accepted = Vec::new();
        let mut affected = Vec::new();
        for (i, item) in prepared.into_iter().enumerate() {
            let mut ep = match item {
                Item::Event(plan) => {
                    let by = Asserter { by: &credential, trust };
                    let (r#ref, id) = capture_events::apply(txn, *plan, may_create, by, now)?;
                    affected.push(id);
                    accepted.push(CaptureAccepted {
                        event: i as u32,
                        r#ref: Some(r#ref),
                        episode: None,
                        stage: Stage::Received.to_wire(),
                        inherited: 0,
                    });
                    continue;
                }
                Item::Episode(e) => *e,
            };
            let inherited = drop_inherited(txn, &lineage, &mut ep)?;
            if ep.0.messages.is_empty() {
                accepted.push(CaptureAccepted {
                    event: i as u32,
                    r#ref: None,
                    episode: None,
                    stage: Stage::Received.to_wire(),
                    inherited,
                });
                continue;
            }
            tie_to_memories(txn, &mut ep.0);
            let by = Asserter { by: &credential, trust };
            // Who said which message: the boost of the episode generator reads it (recall §3.1). A user message keeps
            // a name only of a person without a node.
            let mut said = Vec::new();
            for (seq, a) in &ep.1 {
                let node = authors::ensure(txn, a, may_create, by, now)?;
                said.extend(node.map(|n| (*seq, n)));
                if let Some(m) = ep.0.messages.iter_mut().find(|m| m.seq == *seq && m.role == "user") {
                    let unknown = node.is_none() && a.kind == "person";
                    m.name = authors::person_name(&a.name).filter(|_| unknown);
                }
            }
            let r#ref = ep.0.episode.r#ref.clone();
            let rid = txn.put_episode(&ep.0)?;
            // Stored as it came first, so that the same message is still known when it comes again.
            if let Some(edits) = deleted.remove(&i) {
                let kept = edits.into_iter().filter(|e| e.seq >= inherited).map(|e| Edit {
                    seq: e.seq - inherited,
                    ..e
                });
                forget_said::erase(txn, rid, &kept.collect::<Vec<_>>())?;
            }
            if !said.is_empty() {
                txn.set_message_authors(rid, &said)?;
                // An interaction per episode a person or agent authored a message of (storage §7.4).
                let mut nodes: Vec<NodeRid> = said.iter().map(|x| x.1).collect();
                nodes.sort();
                nodes.dedup();
                let deltas: Vec<_> = nodes
                    .into_iter()
                    .map(|node| crate::model::identity::EntityStatsDelta {
                        node,
                        delta: crate::model::identity::EntityStats {
                            interactions: 1,
                            ..Default::default()
                        },
                    })
                    .collect();
                txn.put_entity_stats(&deltas)?;
            }
            let ep = ep.0;
            if extract && ep.messages.iter().any(|m| !m.injected) {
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
                inherited,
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
    if said_again > 0 {
        out.warnings.push(format!("deleted_said_again: {said_again} messages"));
    }
    out.note_redactions(redactions);
    Ok(out)
}

/// What the models may read of a capture that comes soon after a deletion, and for how long.
const SAID_AGAIN: usize = 32;
const SAID_AGAIN_TIME: Duration = Duration::from_secs(1);

/// By event, the messages that say what was deleted for good within the last hour, without those sentences, except what
/// was saved again since. The answer only counts them, so the models have to be sure.
fn said_again(ctx: &Ctx, prepared: &[Item]) -> Result<HashMap<usize, Vec<Edit>>, ApiError> {
    let mut out: HashMap<usize, Vec<Edit>> = HashMap::new();
    let (deleted, saved) = ctx.engine.recently_deleted.of(ctx.agent()?, ctx.now);
    if deleted.is_empty() || idempotency::answered(ctx)? {
        return Ok(out);
    }
    let quotes = ctx.engine.recently_deleted.quotes(ctx.agent()?, ctx.now);
    let limits = Limits {
        sentences: SAID_AGAIN,
        until: Instant::now() + SAID_AGAIN_TIME,
    };
    for (i, item) in prepared.iter().enumerate() {
        let Item::Episode(e) = item else { continue };
        let messages = &e.0.messages;
        let speakers = match deleted.spoken() {
            true => speakers(&*ctx.store()?.read()?, e, &deleted)?,
            false => HashMap::new(),
        };
        let passages = messages.iter().map(|m| Passage {
            text: &m.text,
            talk: i,
            cited: false,
            by: speakers.get(&m.seq),
        });
        let found = deleted.find(Models::of(ctx.engine), &passages.collect::<Vec<_>>(), limits);
        for (m, hits) in messages.iter().zip(found.hits) {
            let mut gone: Vec<_> = hits
                .into_iter()
                .filter(|h| h.odds >= SURE && !saved.has(&m.text[h.part.clone()]))
                .map(|h| h.part)
                .collect();
            // An answer to the delete quotes sentences, those that went and those that stay. What stays is stored already.
            let quoted = quoted_in_answer(&m.text).into_iter();
            gone.extend(quoted.filter(|part| {
                let said = &m.text[part.clone()];
                quotes.contains(&words(said)) && !saved.has(said)
            }));
            if !gone.is_empty() {
                out.entry(i).or_default().push(Edit::new(m.seq, &m.text, gone));
            }
        }
    }
    Ok(out)
}

/// Whose words the messages of a new episode have.
fn speakers(txn: &dyn ReadTxn, e: &(NewEpisode, Vec<(u32, AuthorRef)>), deleted: &Statements) -> Result<HashMap<u32, Speaker>, ApiError> {
    let mut voices = Voices::new();
    for m in &e.0.messages {
        let voice = match e.1.iter().find(|a| a.0 == m.seq).map(|a| &a.1) {
            Some(a) => {
                let (node, name) = (authors::known(txn, a)?, a.name.clone());
                (node.is_some() || a.kind == "person").then_some(Voice { node, name })
            }
            None => authors::told_name(m).map(|name| Voice { node: None, name }),
        };
        voices.extend(voice.map(|v| (m.seq, v)));
    }
    speaker::of_messages(txn, &voices, &e.0.messages, Some(deleted))
}

/// The most fork levels a lineage follows.
const MAX_LINEAGE: usize = 32;

/// A forked session and the sessions it was forked from, nearest first; empty when the session
/// is not a fork (only forks copy a parent's conversation).
fn fork_lineage(txn: &dyn WriteTxn, id: &str) -> Result<Vec<SessionRid>, StoreError> {
    let mut out = Vec::new();
    let mut next = Some(id.to_string());
    while let Some(cur) = next.take() {
        if out.len() >= MAX_LINEAGE {
            break;
        }
        let Some(rid) = txn.session_rid(&cur)? else { break };
        if out.contains(&rid) {
            break;
        }
        out.push(rid);
        next = txn
            .session_infos(std::slice::from_ref(&cur))?
            .into_iter()
            .next()
            .and_then(|s| s.thread.fork_of)
            .map(|f| f.session);
    }
    if out.len() < 2 {
        out.clear();
    }
    Ok(out)
}

/// Drops the leading messages of the episode that the lineage already holds (a fork's copied
/// context, or a transcript sent again from its start), renumbers the rest and their authors, and
/// returns how many were dropped. Only a prefix is dropped, so a later message that happens to
/// repeat an earlier one is kept.
fn drop_inherited(txn: &dyn WriteTxn, lineage: &[SessionRid], ep: &mut (NewEpisode, Vec<(u32, AuthorRef)>)) -> Result<u32, StoreError> {
    if lineage.is_empty() {
        return Ok(0);
    }
    let hashes: Vec<i64> = ep.0.messages.iter().map(|m| message_hash(&m.role, &m.text)).collect();
    let seen: std::collections::HashSet<i64> = txn.seen_messages(lineage, &hashes)?.into_iter().collect();
    let k = hashes.iter().take_while(|h| seen.contains(h)).count();
    if k == 0 {
        return Ok(0);
    }
    let (episode, authors) = ep;
    episode.messages.drain(..k);
    for m in &mut episode.messages {
        m.seq -= k as u32;
    }
    authors.retain(|(seq, _)| *seq >= k as u32);
    for a in authors.iter_mut() {
        a.0 -= k as u32;
    }
    episode.episode.bytes = episode.messages.iter().map(|m| m.text.len() as u64).sum();
    if let Some(t) = episode.messages.iter().map(|m| m.source).min_by_key(|t| t.rank()) {
        episode.episode.min_trust = t;
    }
    Ok(k as u32)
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
