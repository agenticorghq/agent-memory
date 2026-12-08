//! `capture` of outcome, feedback and observation events (interfaces §8.12, ingestion §4): each
//! becomes an `event` (or observation) memory written through the intake path, and the objective
//! ones also become appraisal signals (model §4.2).
//!
//! Trust and source: the memory and its signals carry the connection's content trust. A host
//! (admin connection) says which trust it asserts (`system` for deterministic events, `person` for
//! a verified author) and the signal's source kind is the event's (`ci`, `test`, ...). An agent
//! connection can only be a harness hook: its signals have source kind `hook` and trust `agent`
//! (`τ` 0.7), whatever the payload claims. This module writes the evidence; how it combines is
//! the appraise stage's (B2).
//!
//! F1 (owner direction): a hook's **outcome** is recorded, not judged. It writes the `event`
//! memory with its `outcome:` and `source:` tags and no signals (none on the event, its refs or
//! its trajectory): how much it mattered is the agent's call, through `reflect {outcome, from}` or
//! `remember`'s self-report. A host's outcome on an admin connection keeps its objective signals.

use agent_memory_proto::time::timestamp_ms;
use agent_memory_proto::v1::capture_event::Event;
use agent_memory_proto::v1::{self as wire, FeedbackEvent, MemoryKind, ObservationEvent, OutcomeEvent};

use crate::dispatch::Ctx;
use crate::error::ApiError;
use crate::model::enums::{Status, Trust};
use crate::model::memory::Origin;
use crate::storage::*;
use crate::write::authors::{self, AuthorRef};
use crate::write::entities::Asserter;
use crate::write::intake::{self, Prepared};
use crate::write::outcomes::{default_feedback, default_outcome, SOURCE_KINDS};

/// An event ready to write: its memory and the signals of the memories it refers to.
pub struct Planned {
    pub prepared: Prepared,
    /// Signals for `refs` (re-appraisal evidence on earlier memories): `(field, ref, signal)`.
    pub ref_signals: Vec<(String, String, SignalWrite)>,
    /// An outcome captured with `meta.trajectory`: the evidence the trajectory's other memories
    /// get (model §4.4, half the outcome's intensity), or nothing.
    pub trajectory_signal: Option<SignalWrite>,
    /// A feedback's author. A node that holds its identity (an admin connection creates one when
    /// none does) is linked to the memory with the mention role `author`, not `mention`; an author
    /// no node resolves to stays a name for the link stage.
    pub author: Option<AuthorRef>,
    /// A feedback's polarity: `Some(true)` praise, `Some(false)` correction or rebuke; counted in
    /// the author's `entity_stats` with an interaction.
    pub positive: Option<bool>,
}

/// The share of an outcome's intensity that reaches the other memories of its trajectory.
pub const TRAJECTORY_SHARE: f32 = 0.5;

/// The most memories of a trajectory one outcome re-appraises.
const TRAJECTORY_LIMIT: u32 = 200;

/// Whether the event is one of the always-accepted kinds (back-pressure, ingestion §3.5).
pub fn is_priority(e: &Event) -> bool {
    matches!(e, Event::Outcome(_) | Event::Feedback(_))
}

fn trust_word(t: Trust) -> &'static str {
    match t {
        Trust::Admin => "admin",
        Trust::System => "system",
        Trust::Person => "person",
        Trust::Agent => "agent",
        Trust::External => "external",
    }
}

fn unit(field: &str, v: Option<f32>) -> Result<Option<f32>, ApiError> {
    match v {
        Some(x) if !(0.0..=1.0).contains(&x) => Err(ApiError::invalid(field, "a value between 0 and 1")),
        other => Ok(other),
    }
}

/// The error of `prepare` names the `RememberInput` field; this names the event's.
fn rename(e: ApiError, from: &str, to: &str) -> ApiError {
    let field = e.field.as_ref().map(|f| f.replace(from, to));
    ApiError { field, ..e }
}

fn base_input(text: &str, detail: Option<String>, about: &[String], kind: MemoryKind) -> wire::RememberInput {
    wire::RememberInput {
        text: text.to_string(),
        detail,
        kind: Some(kind as i32),
        about: about.to_vec(),
        ..Default::default()
    }
}

/// Validates and prepares one non-episode event.
pub fn plan(ctx: &Ctx, i: usize, at: i64, event: &Event) -> Result<Planned, ApiError> {
    match event {
        Event::Outcome(e) => outcome(ctx, i, at, e),
        Event::Feedback(e) => feedback(ctx, i, at, e),
        Event::Observation(e) => observation(ctx, i, at, e),
        Event::Episode(_) => Err(ApiError::internal("an episode is not an event memory")),
    }
}

fn signal(ctx: &Ctx, channel: &str, value: f32, valence: Option<f32>, tags: Vec<String>, kind: &str, at: i64) -> SignalWrite {
    SignalWrite {
        memory: MemRid(0),
        channel: channel.into(),
        value,
        valence,
        tags,
        source_kind: kind.into(),
        source_trust: ctx.grant.trust,
        at,
    }
}

fn outcome(ctx: &Ctx, i: usize, at: i64, e: &OutcomeEvent) -> Result<Planned, ApiError> {
    let p = format!("events[{i}].outcome.");
    let kind = e.source_kind.as_str();
    if !SOURCE_KINDS.contains(&kind) {
        return Err(ApiError::invalid(
            format!("{p}source_kind"),
            "one of ci, test, review, merge, revert, incident, cost, task",
        ));
    }
    let outcome = wire::Outcome::try_from(e.outcome)
        .ok()
        .filter(|o| *o != wire::Outcome::Unspecified)
        .ok_or_else(|| ApiError::invalid(format!("{p}outcome"), "an outcome is required"))?;
    let default = default_outcome(kind, outcome).ok_or_else(|| ApiError::invalid(format!("{p}outcome"), "an outcome is required"))?;
    let intensity = unit(&format!("{p}intensity"), e.intensity)?;
    let stakes = unit(&format!("{p}stakes"), e.stakes)?;
    // Evidence is a reference the host can follow; it travels in the detail, never as a field of a signal.
    let detail = match (&e.detail, &e.evidence) {
        (Some(d), Some(ev)) => Some(format!("{d}\nevidence: {ev}")),
        (Some(d), None) => Some(d.clone()),
        (None, Some(ev)) => Some(format!("evidence: {ev}")),
        (None, None) => None,
    };
    let input = base_input(&e.summary, detail, &e.about, MemoryKind::Event);
    let mut prepared =
        intake::prepare(ctx, &input, Origin::Capture, Some(at), &p).map_err(|x| rename(x, &format!("{p}text"), &format!("{p}summary")))?;
    // A hook is an agent connection: its source kind is `hook`, whatever the payload says it observed.
    let source = if ctx.grant.trust == Trust::Agent { "hook" } else { kind };
    let mut tags: Vec<String> = default.tags.iter().map(|t| t.to_string()).collect();
    if outcome == wire::Outcome::Success && !tags.iter().any(|t| t == "success") {
        tags.push("success".into());
    }
    let x = intensity.unwrap_or(default.x);
    let mut signals = vec![signal(ctx, "outcome", x, Some(default.valence), tags.clone(), source, at)];
    if let Some(s) = stakes {
        signals.push(signal(ctx, "stakes", s, None, vec![], source, at));
    }
    // F1: a hook records; the agent judges.
    let judged = ctx.grant.trust != Trust::Agent;
    prepared.signals = if judged { signals } else { vec![] };
    prepared.memory.memory.tags.push(format!(
        "outcome:{}",
        outcome.as_str_name().trim_start_matches("OUTCOME_").to_ascii_lowercase()
    ));
    prepared.memory.memory.tags.push(format!("source:{kind}"));
    let ref_signals = e
        .refs
        .iter()
        .filter(|_| judged)
        .enumerate()
        .map(|(j, r)| {
            (
                format!("{p}refs[{j}]"),
                r.clone(),
                signal(ctx, "outcome", x, Some(default.valence), tags.clone(), source, at),
            )
        })
        .collect();
    // SPEC: model §4.4 says an outcome re-appraises its trajectory's memories without saying which
    // signal each gets; each gets the outcome's valence at half its intensity, with no tags (so the
    // "first success after two failures" rule and the emotion labels read only the event's own).
    let trajectory_signal = (prepared.memory.memory.trajectory.is_some() && judged)
        .then(|| signal(ctx, "outcome", x * TRAJECTORY_SHARE, Some(default.valence), vec![], source, at));
    Ok(Planned {
        prepared,
        ref_signals,
        trajectory_signal,
        author: None,
        positive: None,
    })
}

fn feedback(ctx: &Ctx, i: usize, at: i64, e: &FeedbackEvent) -> Result<Planned, ApiError> {
    let p = format!("events[{i}].feedback.");
    let polarity = wire::FeedbackPolarity::try_from(e.polarity).unwrap_or(wire::FeedbackPolarity::Unspecified);
    let (default_strength, valence, tag) =
        default_feedback(polarity).ok_or_else(|| ApiError::invalid(format!("{p}polarity"), "praise, correction or rebuke"))?;
    let strength = unit(&format!("{p}strength"), e.strength)?.unwrap_or(default_strength);
    let author = e
        .author
        .as_ref()
        .filter(|a| !a.name.trim().is_empty() || a.identity.as_deref().is_some_and(|x| !x.is_empty()))
        .ok_or_else(|| ApiError::invalid(format!("{p}author"), "a feedback names its author"))?;
    let author = AuthorRef::new(ctx, author, &format!("{p}author"))?;
    let (name, kind) = (author.name.clone(), author.kind);
    // The author is mentioned by name here; the lane replaces that with the author's node and the
    // mention role `author` when a node resolves.
    let mut input = base_input(&e.text, None, std::slice::from_ref(&name), MemoryKind::Event);
    input.entity_kinds.insert(name.clone(), kind.to_string());
    let mut prepared = intake::prepare(ctx, &input, Origin::Capture, Some(at), &p)?;
    // `about` of the prepared memory was checked as a name; an identity-shaped name is resolved in the lane.
    prepared.about_refs.clear();
    let source = trust_word(ctx.grant.trust);
    let tags = vec![tag.to_string()];
    prepared.signals = vec![signal(ctx, "feedback", strength, Some(valence), tags.clone(), source, at)];
    prepared.memory.memory.tags.push(format!(
        "feedback:{}",
        polarity.as_str_name().trim_start_matches("FEEDBACK_POLARITY_").to_ascii_lowercase()
    ));
    let ref_signals = e
        .refs
        .iter()
        .enumerate()
        .map(|(j, r)| {
            (
                format!("{p}refs[{j}]"),
                r.clone(),
                signal(ctx, "feedback", strength, Some(valence), tags.clone(), source, at),
            )
        })
        .collect();
    Ok(Planned {
        prepared,
        ref_signals,
        trajectory_signal: None,
        author: Some(author),
        positive: Some(polarity == wire::FeedbackPolarity::Praise),
    })
}

fn observation(ctx: &Ctx, i: usize, at: i64, e: &ObservationEvent) -> Result<Planned, ApiError> {
    let p = format!("events[{i}].observation.");
    let input = base_input(&e.text, e.detail.clone(), &e.about, MemoryKind::Observation);
    let prepared = intake::prepare(ctx, &input, Origin::Capture, Some(at), &p)?;
    Ok(Planned {
        prepared,
        ref_signals: vec![],
        trajectory_signal: None,
        author: None,
        positive: None,
    })
}

/// Writes a planned event in the lane: the memory (a feedback's author linked with the role
/// `author`), then the signals on the memories it refers to. `by` is the connection's asserter;
/// only an admin connection (`may_create`) creates the author's node. Returns the new memory's ref
/// and id.
pub fn apply(
    txn: &mut dyn WriteTxn,
    mut plan: Planned,
    may_create: bool,
    by: Asserter<'_>,
    now: Millis,
) -> Result<(String, String), ApiError> {
    let mut author_node = None;
    if let Some(a) = &plan.author {
        if let Some(node) = authors::ensure(txn, a, may_create, by, now)? {
            // The author is the memory's `author`, not also a `mention`: the link stage never sees the name.
            let key = crate::text::name_key(&a.name);
            let hints = &mut plan.prepared.memory.link_hints;
            hints.about.retain(|x| crate::text::name_key(x) != key);
            hints.entity_kinds.retain(|(n, _)| crate::text::name_key(n) != key);
            // The person interacted with the agent, and said something good or bad about its work.
            if let Some(p) = plan.positive {
                let delta = crate::model::identity::EntityStats {
                    interactions: 1,
                    feedback_pos: u32::from(p),
                    feedback_neg: u32::from(!p),
                    ..Default::default()
                };
                txn.put_entity_stats(&[crate::model::identity::EntityStatsDelta { node, delta }])?;
            }
            author_node = Some(node);
        }
    }
    let mut targets = Vec::new();
    for (field, r, s) in &plan.ref_signals {
        let m = intake::resolve(txn, r, field)?;
        targets.push(SignalWrite {
            memory: m.rid,
            ..s.clone()
        });
    }
    let id = plan.prepared.memory.memory.id.hyphenated();
    let trajectory = plan.prepared.memory.memory.trajectory.clone();
    let (written, _, rid) = intake::apply(txn, plan.prepared, now)?;
    if let Some(node) = author_node {
        if let Some(m) = txn.memories(&[rid])?.into_iter().next() {
            txn.put_mentions(&[MentionWrite {
                node,
                memory: rid,
                role: wire::MentionRole::Author as i32,
                at: crate::pipeline::link::mention_at(&m),
            }])?;
        }
    }
    // The trajectory's other live memories, earlier than the event, that no ref named already.
    if let (Some(t), Some(s)) = (&trajectory, &plan.trajectory_signal) {
        let named: Vec<MemRid> = targets.iter().map(|x| x.memory).collect();
        let window = txn.trajectory_window(t, 0, now, TRAJECTORY_LIMIT)?;
        for m in txn.memories(&window)? {
            if m.rid != rid
                && !named.contains(&m.rid)
                && !m.is_rule()
                && matches!(m.status, Status::Active | Status::Probation | Status::Suspect)
            {
                targets.push(SignalWrite {
                    memory: m.rid,
                    ..s.clone()
                });
            }
        }
    }
    if !targets.is_empty() {
        txn.put_signals(&targets)?;
        let rids: Vec<MemRid> = targets.iter().map(|x| x.memory).collect();
        crate::pipeline::appraise::request(txn, &rids, now)?;
    }
    Ok((written.r#ref, id))
}

/// The event time of a capture event: its own `at`, else the call's.
pub fn event_time(ev: &wire::CaptureEvent, now: Millis) -> Millis {
    ev.at.as_ref().map_or(now, timestamp_ms)
}
