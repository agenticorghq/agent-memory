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

use agent_memory_proto::time::timestamp_ms;
use agent_memory_proto::v1::capture_event::Event;
use agent_memory_proto::v1::{self as wire, FeedbackEvent, MemoryKind, ObservationEvent, OutcomeEvent};

use crate::dispatch::Ctx;
use crate::error::ApiError;
use crate::model::enums::Trust;
use crate::model::memory::Origin;
use crate::storage::*;
use crate::write::intake::{self, Prepared};
use crate::write::outcomes::{default_feedback, default_outcome, SOURCE_KINDS};

/// An event ready to write: its memory and the signals of the memories it refers to.
pub struct Planned {
    pub prepared: Prepared,
    /// Signals for `refs` (re-appraisal evidence on earlier memories): `(field, ref, signal)`.
    pub ref_signals: Vec<(String, String, SignalWrite)>,
    /// A feedback's author: an identity that a node holds replaces the name as the mention.
    pub author: Option<(String, String)>,
}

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
    prepared.signals = signals;
    prepared.memory.memory.tags.push(format!(
        "outcome:{}",
        outcome.as_str_name().trim_start_matches("OUTCOME_").to_ascii_lowercase()
    ));
    prepared.memory.memory.tags.push(format!("source:{kind}"));
    let ref_signals = e
        .refs
        .iter()
        .enumerate()
        .map(|(j, r)| {
            (
                format!("{p}refs[{j}]"),
                r.clone(),
                signal(ctx, "outcome", x, Some(default.valence), tags.clone(), source, at),
            )
        })
        .collect();
    Ok(Planned {
        prepared,
        ref_signals,
        author: None,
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
    let name = if author.name.trim().is_empty() {
        author.identity.clone().unwrap_or_default()
    } else {
        author.name.trim().to_string()
    };
    let kind = match Some(author.kind.as_str()) {
        None | Some("") | Some("person") => "person",
        Some("agent") => "agent",
        Some(_) => return Err(ApiError::invalid(format!("{p}author.kind"), "person or agent")),
    };
    // The author is mentioned by name here; an identity a node holds replaces it in the lane.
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
        author: author.identity.clone().filter(|x| !x.is_empty()).map(|id| (name, id)),
    })
}

fn observation(ctx: &Ctx, i: usize, at: i64, e: &ObservationEvent) -> Result<Planned, ApiError> {
    let p = format!("events[{i}].observation.");
    let input = base_input(&e.text, e.detail.clone(), &e.about, MemoryKind::Observation);
    let prepared = intake::prepare(ctx, &input, Origin::Capture, Some(at), &p)?;
    Ok(Planned {
        prepared,
        ref_signals: vec![],
        author: None,
    })
}

/// Writes a planned event in the lane: the memory, then the signals on the memories it refers to.
/// Returns the new memory's ref and id.
pub fn apply(txn: &mut dyn WriteTxn, mut plan: Planned, now: Millis) -> Result<(String, String), ApiError> {
    if let Some((name, identity)) = &plan.author {
        // A node that holds the author's identity is the mention; otherwise the name stands.
        if txn.node_by_identity(identity)?.is_some() {
            for a in &mut plan.prepared.memory.link_hints.about {
                if a == name {
                    *a = identity.clone();
                }
            }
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
    let (written, _, _) = intake::apply(txn, plan.prepared, now)?;
    if !targets.is_empty() {
        txn.put_signals(&targets)?;
    }
    Ok((written.r#ref, id))
}

/// The event time of a capture event: its own `at`, else the call's.
pub fn event_time(ev: &wire::CaptureEvent, now: Millis) -> Millis {
    ev.at.as_ref().map_or(now, timestamp_ms)
}
