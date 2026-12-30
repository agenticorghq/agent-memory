//! `reflect` in record mode (interfaces §8.5, model §4.2 and §6.1; round 22). After a task the
//! agent records what it learned and which memories helped or misled it:
//!
//! - `lesson` becomes a `lesson` memory written through the intake path, as `remember --kind
//!   lesson` would (origin `remember`: the agent's own words, not the engine's inference);
//!   `outcome`, `felt` and `intensity` are its self-report, calibrated by the appraise stage;
//! - `from` is the lesson's evidence: the lesson is `DERIVED_FROM` each memory, each memory
//!   `EXEMPLIFIES` the lesson (storage §3.4), and a `reflected` event names them. Without a lesson
//!   the self-report is attached to the `from` memories as late evidence (they are re-appraised);
//!   With neither a lesson nor `from`, the ratings below still count and the reply's text says that
//!   the self-report was not kept;
//! - `helped` refs get a use event (weight 1.0, retrieval practice) and lose their feedback marks
//!   (F1); `misled` and `irrelevant` leave a mark for any question
//!   and add no activation; `helped` and `misled` rate the preferences and lessons among them at
//!   full weight (C2, recall §11).
//!
//! Prompt mode (nothing to record; C5) returns up to 8 salient memories of the session (or of the
//! trajectory, or of the last day) that no reflection cites yet, with two questions. `core`/`facet`
//! (a supporting memory for the identity job) wait for P3b's emergent formation: `unsupported`.

use agent_memory_proto::v1::{EventKind, MemoryKind, ReflectInput, ReflectOutput, RememberInput};
use prost::Message;

use crate::dispatch::idempotency::{self, Done};
use crate::dispatch::{check_len, decode_input, Ctx, Output};
use crate::error::ApiError;
use crate::model::feedback::MarkVerdict;
use crate::model::memory::Origin;
use crate::pipeline::appraise;
use crate::runtime::lanes::Priority;
use crate::storage::*;
use crate::write::feedback::{apply_verdict, Marking, MAX_REFS};
use crate::write::intake::{self, resolve};

/// The most bytes of a lesson (interfaces §8.5).
pub const LESSON_MAX: usize = 500;

fn refs(txn: &dyn ReadTxn, field: &str, list: &[String]) -> Result<Vec<MemRid>, ApiError> {
    if list.len() > MAX_REFS {
        return Err(ApiError::invalid(field, "at most 50 refs"));
    }
    let mut out = Vec::new();
    for (i, r) in list.iter().enumerate() {
        let rid = resolve(txn, r, &format!("{field}[{i}]"))?.rid;
        if !out.contains(&rid) {
            out.push(rid);
        }
    }
    Ok(out)
}

/// The memories a prompt offers at most (interfaces §8.5).
pub const PROMPT_MAX: usize = 8;
/// The questions of the reflection prompt.
pub const QUESTIONS: [&str; 2] = ["What will matter next time?", "Which memory helped or misled you?"];

/// Whether a `reflect` call records something (otherwise it asks for the prompt).
pub fn records(input: &ReflectInput) -> bool {
    input.outcome.is_some()
        || input.lesson.is_some()
        || !input.from.is_empty()
        || !input.helped.is_empty()
        || !input.misled.is_empty()
        || !input.irrelevant.is_empty()
}

/// Prompt mode: salient unreflected memories of this session, trajectory or day, and the questions.
fn prompt(ctx: &mut Ctx) -> Result<Output, ApiError> {
    use crate::model::query::{MemoryFilter, MemoryQuery, Order};
    let now = ctx.now;
    let (session, trajectory) = (ctx.session_id(), ctx.meta.trajectory.clone().filter(|t| !t.is_empty()));
    let txn = ctx.store()?.read()?;
    let mut f = MemoryFilter::current(now);
    f.own_trajectory = trajectory.clone();
    let mut q = MemoryQuery::new(f);
    // The newest 1,000 of the scope, then by salience (a trajectory has no query filter).
    q.order = Order::Newest;
    q.limit = 1_000;
    match (&session, &trajectory) {
        (Some(s), _) => q.session = Some(s.clone()),
        (None, Some(_)) => {}
        (None, None) => q.valid_from_in = Some((now - 86_400_000, now + 1)),
    }
    let mut items: Vec<Memory> = txn
        .query(&q)?
        .items
        .into_iter()
        .filter(|m| m.kind() != crate::model::enums::Kind::Rule && m.origin != Origin::Reflection)
        .filter(|m| session.is_some() || trajectory.is_none() || m.trajectory == trajectory)
        .collect();
    let rids: Vec<MemRid> = items.iter().map(|m| m.rid).collect();
    // Evidence already used (EXEMPLIFIES) and the agent's own lessons (DERIVED_FROM) drop out.
    let used: std::collections::HashSet<MemRid> = txn
        .links(
            &rids,
            crate::model::graph::Direction::Out,
            Some(&[LinkType::Exemplifies, LinkType::DerivedFrom]),
            1,
        )?
        .into_iter()
        .map(|l| l.from)
        .collect();
    items.retain(|m| !used.contains(&m.rid));
    items.sort_by(|a, b| b.appraisal.salience.total_cmp(&a.appraisal.salience));
    items.truncate(PROMPT_MAX);
    let mut text = crate::render::Text::new();
    let mut memories = Vec::with_capacity(items.len());
    for m in &items {
        text.line(
            "LIST",
            crate::render::memory_line(
                &m.r#ref,
                Some(&agent_memory_proto::time::format_day(m.valid_from)),
                &m.text,
                m.trust,
            ),
        );
        memories.push(crate::model::memory_to_wire(m, &*txn, None)?);
    }
    for q in QUESTIONS {
        text.after(format!("REFLECT {q}"));
    }
    let rendered = text.render();
    let mut out = Output::new(&ReflectOutput {
        prompt: Some(agent_memory_proto::v1::ReflectPrompt {
            memories,
            questions: QUESTIONS.iter().map(|q| q.to_string()).collect(),
        }),
        text: rendered.clone(),
        ..Default::default()
    });
    out.text = Some(rendered);
    Ok(out)
}

pub fn handle(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: ReflectInput = decode_input(input)?;
    ctx.set_input(&input);
    if !records(&input) {
        return prompt(ctx);
    }
    if input.core || input.facet.is_some() {
        return Err(
            ApiError::unsupported("a lesson as supporting evidence for an identity facet arrives with emergent identity (P3b)")
                .field("core"),
        );
    }
    let self_report = input.outcome.is_some() || input.felt.is_some() || input.intensity.is_some();
    let unattached = self_report && input.lesson.is_none() && input.from.is_empty();
    let rated = !input.helped.is_empty() || !input.misled.is_empty() || !input.irrelevant.is_empty();
    if unattached && !rated {
        return Err(ApiError::invalid(
            "outcome",
            "an outcome, felt or intensity is attached to the lesson or to the memories in `from`",
        ));
    }
    if let Some(l) = &input.lesson {
        check_len("lesson", l, 1, LESSON_MAX)?;
    }
    crate::runtime::backpressure::admit(ctx, crate::runtime::backpressure::WriteClass::Remember)?;
    let (from, helped, misled, irrelevant) = {
        let store = ctx.store()?.clone();
        let txn = store.read()?;
        (
            refs(txn.as_ref(), "from", &input.from)?,
            refs(txn.as_ref(), "helped", &input.helped)?,
            refs(txn.as_ref(), "misled", &input.misled)?,
            refs(txn.as_ref(), "irrelevant", &input.irrelevant)?,
        )
    };
    let as_remember = RememberInput {
        text: input.lesson.clone().unwrap_or_default(),
        kind: Some(MemoryKind::Lesson as i32),
        outcome: input.outcome,
        felt: input.felt,
        intensity: input.intensity,
        ..Default::default()
    };
    let lesson = match &input.lesson {
        Some(_) => Some(intake::prepare(ctx, &as_remember, Origin::Remember, None, "").map_err(|e| {
            let field = e.field.as_ref().map(|f| f.replace("text", "lesson"));
            ApiError { field, ..e }
        })?),
        None => None,
    };
    let redactions = lesson.as_ref().map_or(0, |p| p.redactions);
    let late = if lesson.is_none() {
        intake::self_report(&as_remember, ctx.now, ctx.grant.trust, ctx.calibration_model().as_deref())
    } else {
        vec![]
    };
    let now = ctx.now;
    let (applied, revision) = idempotency::write(ctx, Priority::Ack, move |txn| {
        let mut affected = Vec::new();
        let mut written = None;
        if let Some(p) = lesson {
            let lesson_id = p.memory.memory.id;
            let session = p.memory.memory.session.clone();
            let (w, _, lesson_rid) = intake::apply(txn, p, now)?;
            affected.push(lesson_id.hyphenated());
            if !from.is_empty() {
                let mut links = Vec::new();
                for e in &from {
                    for (a, b, kind) in [(lesson_rid, *e, LinkType::DerivedFrom), (*e, lesson_rid, LinkType::Exemplifies)] {
                        links.push(Link {
                            from: a,
                            kind,
                            to: b,
                            weight: 1.0,
                            created_at: now,
                        });
                    }
                }
                txn.put_links(&links)?;
                let evidence: Vec<String> = txn.memories(&from)?.into_iter().map(|m| m.r#ref).collect();
                txn.append_events(&[NewEvent {
                    at: now,
                    kind: EventKind::Reflected as i32,
                    subject: format!("m:{}", lesson_id.hyphenated()),
                    session,
                    data: vec![("ref".into(), w.r#ref.clone()), ("evidence".into(), evidence.join(" "))],
                }])?;
            }
            written = Some(w);
        } else if !late.is_empty() {
            let signals: Vec<SignalWrite> = from
                .iter()
                .flat_map(|e| late.iter().map(|s| SignalWrite { memory: *e, ..s.clone() }))
                .collect();
            txn.put_signals(&signals)?;
            appraise::request(txn, &from, now)?;
        }
        let mut judged = Vec::new();
        // F1: reflection is about a task, not one question: misled and irrelevant mark for any
        // question; helped clears.
        let mark = |verdict| Marking::Mark {
            verdict,
            any: true,
            terms: vec![],
        };
        for (list, helpful, marking) in [
            (&helped, true, Marking::Clear),
            (&misled, false, mark(MarkVerdict::Harmful)),
            (&irrelevant, false, mark(MarkVerdict::Irrelevant)),
        ] {
            let ids = apply_verdict(txn, list, helpful, &marking, crate::model::utility::FULL, now)?;
            for rid in list {
                if !judged.contains(rid) {
                    judged.push(*rid);
                }
            }
            affected.extend(ids);
        }
        let applied = txn.memories(&judged)?.len() as u32;
        let mut text = match &written {
            Some(w) => format!("ok {}\n", w.r#ref),
            None if unattached => format!("ok {applied} judged; the outcome was not kept, it needs a lesson\n"),
            None => format!("ok {applied} judged\n"),
        };
        if redactions > 0 {
            text.push_str(&crate::redact::notice(redactions));
            text.push('\n');
        }
        let out = ReflectOutput {
            lesson: written,
            feedback_applied: applied,
            prompt: None,
            text,
        };
        Ok(Done {
            data: out.encode_to_vec(),
            affected,
        })
    })?;
    let mut out = applied.output(revision);
    out.text = ReflectOutput::decode(out.data.as_slice()).ok().map(|o| o.text);
    if redactions > 0 {
        out.warnings.push(crate::redact::notice(redactions));
    }
    Ok(out)
}
