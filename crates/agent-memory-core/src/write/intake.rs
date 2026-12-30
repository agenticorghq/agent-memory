//! Intake (ingestion §3.1, interfaces §8.1): validation and limits, the gist/detail split,
//! redaction and sanitization, kinds, kind hints and ids are prepared outside any transaction;
//! [`apply`] then writes in the agent's lane: the memory, its detail and self-report signals, the
//! session, the `replaces` supersession, the `encode` job and the `received` event.

use agent_memory_proto::v1::{self as wire, EventKind, RememberInput, Written};

use crate::dispatch::{check_len, Ctx};
use crate::error::ApiError;
use crate::model::enums::*;
use crate::model::{parse_ref, short_ref, RefInput, RefKind};
use crate::pipeline::jobs;
use crate::redact::redact;
use crate::sanitize::sanitize;
use crate::storage::*;
use crate::text::{is_identity, name_key, text_hash};

/// Byte limits of `remember` (interfaces §8.1, §14.4).
pub const TEXT_MIN: usize = 8;
pub const TEXT_MAX: usize = 65_536;
pub const GIST_MAX: usize = 2_000;
pub const GIST_CUT: usize = 300;
pub const DETAIL_MAX: usize = 65_536;
pub const ABOUT_MAX: usize = 16;
pub const TAGS_MAX: usize = 8;
pub const NAME_MAX: usize = 128;

/// Built-in node kinds (storage §3.2); custom kinds are `x-<name>`.
pub const NODE_KINDS: &[&str] = &[
    "agent",
    "person",
    "team",
    "organization",
    "project",
    "repo",
    "file",
    "document",
    "service",
    "library",
    "tool",
    "runtime",
    "database",
    "protocol",
    "concept",
    "place",
];

/// A memory ready to write.
pub struct Prepared {
    pub memory: NewMemory,
    /// Whether the caller named the kind, or it is `fact` for want of one.
    pub kind_given: bool,
    pub detail: Option<String>,
    /// The `replaces` reference as given, with the input field naming it in errors.
    pub replaces: Option<(String, String)>,
    pub signals: Vec<SignalWrite>,
    pub session: Option<SessionWrite>,
    /// `about[i]` entries that are identities or node refs, checked against the store.
    pub about_refs: Vec<(usize, String)>,
    pub prefix: String,
    /// C4a: the `--source` anchor, registered at apply.
    pub source: Option<crate::write::sources::Anchor>,
    /// Number of values replaced with `[REDACTED]` across `text`, `detail` and `tags`.
    pub redactions: u32,
}

fn f(prefix: &str, field: &str) -> String {
    format!("{prefix}{field}")
}

/// The leading sentences of `text` within [`GIST_CUT`] bytes, cut at a sentence boundary.
// Decided in round 13 (was a SPEC note of E0): model §3.2 — when even the first sentence is over 300 bytes there is no sentence boundary
// to cut at; E0 then cuts at the last word boundary within 297 bytes and appends "...".
pub fn gist_of(text: &str) -> String {
    let t = text.trim_start();
    let b = t.as_bytes();
    let mut best = None;
    for (i, &c) in b.iter().enumerate() {
        if i + 1 > GIST_CUT {
            break;
        }
        if matches!(c, b'.' | b'!' | b'?') && b.get(i + 1).is_none_or(|n| n.is_ascii_whitespace()) {
            best = Some(i + 1);
        }
    }
    if let Some(end) = best {
        return t[..end].trim_end().to_string();
    }
    let mut end = GIST_CUT - 3;
    while !t.is_char_boundary(end) {
        end -= 1;
    }
    let cut = t[..end].rfind(char::is_whitespace).filter(|i| *i > 0).unwrap_or(end);
    format!("{}...", t[..cut].trim_end())
}

pub(crate) fn valid_kind(kind: &str) -> bool {
    NODE_KINDS.contains(&kind)
        || kind.strip_prefix("x-").is_some_and(|n| {
            !n.is_empty()
                && n.len() <= 32
                && n.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
        })
}

/// Predicates are upper snake case, 2-48 characters (storage §3.3).
pub fn valid_predicate(p: &str) -> bool {
    (2..=48).contains(&p.len())
        && p.as_bytes()[0].is_ascii_uppercase()
        && p.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

pub(crate) fn search_extra(names: &[&str], tags: &[String]) -> String {
    let mut parts: Vec<String> = Vec::new();
    for n in names {
        parts.push(n.to_string());
        let split: Vec<&str> = n.split(['_', '-', '.', '/']).filter(|s| !s.is_empty()).collect();
        if split.len() > 1 {
            parts.extend(split.into_iter().map(str::to_string));
        }
    }
    parts.extend(tags.iter().cloned());
    parts.join(" ")
}

/// The tag of a self-report that names the model whose statistics calibrate it.
pub const MODEL_TAG: &str = "model:";

pub(crate) fn self_report(input: &RememberInput, at: Millis, trust: Trust, model: Option<&str>) -> Vec<SignalWrite> {
    if input.outcome.is_none() && input.felt.is_none() && input.intensity.is_none() {
        return vec![];
    }
    let mut tags = Vec::new();
    let mut valence = None;
    if let Some(o) = input.outcome.and_then(|o| wire::Outcome::try_from(o).ok()) {
        tags.push(format!(
            "outcome:{}",
            o.as_str_name().trim_start_matches("OUTCOME_").to_ascii_lowercase()
        ));
        valence = Some(match o {
            wire::Outcome::Success => 1.0,
            wire::Outcome::Partial | wire::Outcome::NearMiss => 0.0,
            _ => -1.0,
        });
    }
    if let Some(e) = input.felt {
        tags.push(format!("felt:{}", crate::model::emotion_word(e)));
    }
    if let Some(m) = model {
        tags.push(format!("{MODEL_TAG}{m}"));
    }
    // The self-report channel of model §4.2; calibrated and weighed by the appraise stage (E1).
    vec![SignalWrite {
        memory: MemRid(0),
        channel: "self_report".into(),
        value: input.intensity.unwrap_or(0.5),
        valence,
        tags,
        source_kind: "self_report".into(),
        source_trust: trust,
        at,
    }]
}

/// Validates and prepares `input` for the calling connection. `prefix` names the input path in
/// errors (`replacement.` for `revise`); `valid_from` overrides the default of now.
pub fn prepare(ctx: &Ctx, input: &RememberInput, origin: Origin, valid_from: Option<Millis>, prefix: &str) -> Result<Prepared, ApiError> {
    let now = ctx.now;
    check_len(&f(prefix, "text"), &input.text, TEXT_MIN, TEXT_MAX)?;
    let kind = match input.kind {
        None => Kind::Fact,
        Some(k) => match Kind::from_wire(k) {
            Some(Kind::Rule) => {
                return Err(ApiError::invalid(
                    f(prefix, "kind"),
                    "remember cannot write a rule: the admin uses rule add",
                ))
            }
            Some(k) => k,
            None => return Err(ApiError::invalid(f(prefix, "kind"), "unknown kind")),
        },
    };
    if let Some(d) = &input.detail {
        check_len(&f(prefix, "detail"), d, 0, DETAIL_MAX)?;
        if input.text.len() > GIST_MAX {
            return Err(ApiError::invalid(
                f(prefix, "text"),
                "with a detail, text must be at most 2,000 bytes",
            ));
        }
    }
    let source = match &input.source {
        Some(a) => Some(crate::write::sources::check(
            a,
            &f(prefix, "source"),
            ctx.engine.ids.uuid_v7(now),
            ctx.engine.ids.uuid_v7(now),
        )?),
        None => None,
    };
    if input.about.len() > ABOUT_MAX {
        return Err(ApiError::invalid(f(prefix, "about"), "at most 16 entities"));
    }
    let mut about_refs = Vec::new();
    for (i, a) in input.about.iter().enumerate() {
        check_len(&format!("{prefix}about[{i}]"), a.trim(), 1, NAME_MAX)?;
        if is_identity(a) || matches!(parse_ref(a), Some(RefInput::Short(RefKind::Node, _))) {
            about_refs.push((i, a.clone()));
        }
    }
    if let Some(t) = &input.triple {
        check_len(&f(prefix, "triple.subject"), t.subject.trim(), 1, NAME_MAX)?;
        check_len(&f(prefix, "triple.object"), t.object.trim(), 1, NAME_MAX)?;
        if !valid_predicate(&t.predicate) {
            return Err(ApiError::invalid(
                f(prefix, "triple.predicate"),
                "a predicate is upper snake case, 2 to 48 characters",
            ));
        }
    }
    let named: Vec<String> = input
        .about
        .iter()
        .chain(input.triple.iter().flat_map(|t| [&t.subject, &t.object]))
        .map(|n| name_key(n))
        .collect();
    for (name, k) in &input.entity_kinds {
        let field = format!("{prefix}entity_kinds.{name}");
        if !named.contains(&name_key(name)) {
            return Err(ApiError::invalid(field, "a kind hint must name an entity of about or triple"));
        }
        if !valid_kind(k) {
            return Err(ApiError::invalid(field, "unknown entity kind (storage §3.2, or x-<name>)"));
        }
    }
    if input.intensity.is_some_and(|x| !(0.0..=1.0).contains(&x)) {
        return Err(ApiError::invalid(f(prefix, "intensity"), "intensity is between 0 and 1"));
    }
    if input.confidence.is_some_and(|x| !(0.0..=1.0).contains(&x)) {
        return Err(ApiError::invalid(f(prefix, "confidence"), "confidence is between 0 and 1"));
    }
    if input.tags.len() > TAGS_MAX {
        return Err(ApiError::invalid(f(prefix, "tags"), "at most 8 tags"));
    }
    for (i, t) in input.tags.iter().enumerate() {
        check_len(&format!("{prefix}tags[{i}]"), t, 1, 64)?;
    }
    if let Some(s) = &input.stack {
        check_len(&f(prefix, "stack"), s, 1, 64)?;
    }
    let valid_from = valid_from
        .or(input.valid_from.as_ref().map(agent_memory_proto::time::timestamp_ms))
        .unwrap_or(now);
    let valid_to = input.valid_to.as_ref().map(agent_memory_proto::time::timestamp_ms);
    if valid_to.is_some_and(|to| to <= valid_from) {
        return Err(ApiError::invalid(f(prefix, "valid_to"), "valid_to must be after valid_from"));
    }
    let replaces = match &input.replaces {
        Some(r) if parse_ref(r).is_some() => Some((r.clone(), f(prefix, "replaces"))),
        Some(_) => return Err(ApiError::invalid(f(prefix, "replaces"), "not a memory ref or id")),
        None => None,
    };

    // Redaction (the choke-point), then the gist/detail split, then sanitization of the gist.
    // Decided in round 13 (was a SPEC note of E0): ingestion §2 runs sanitize "at intake"; E0 sanitizes the gist and tags only and keeps
    // the detail verbatim after redaction (model §3.2); the renderer sanitizes whatever it shows.
    let text_red = redact(&input.text);
    let mut redactions = text_red.redactions;
    let text = text_red.text;
    let (gist, detail) = if input.text.len() > GIST_MAX {
        (gist_of(&text), Some(text))
    } else {
        let detail = input.detail.as_ref().map(|d| {
            let r = redact(d);
            redactions += r.redactions;
            r.text
        });
        (text, detail)
    };
    let gist = sanitize(&gist);
    let tags: Vec<String> = input
        .tags
        .iter()
        .map(|t| {
            let r = redact(t);
            redactions += r.redactions;
            sanitize(&r.text)
        })
        .collect();
    let trust = ctx.grant.trust;
    let (authority, stored_kind) = kind.authority_and_stored();
    let id = ctx.engine.ids.uuid_v7(now);
    let names: Vec<&str> = input
        .about
        .iter()
        .map(String::as_str)
        .chain(input.triple.iter().flat_map(|t| [t.subject.as_str(), t.object.as_str()]))
        .collect();
    let memory = Memory {
        rid: MemRid(0),
        id,
        r#ref: short_ref(RefKind::Memory, &id),
        authority,
        stored_kind,
        origin,
        trust,
        status: Status::Active,
        retired_reason: None,
        stage: Stage::Received,
        tier: Tier::Hot,
        sensitivity: if input.personal {
            Sensitivity::Personal
        } else {
            Sensitivity::Normal
        },
        polarity: None,
        rule_scope: None,
        rule_key: None,
        text_hash: text_hash(&gist),
        search_extra: search_extra(&names, &tags),
        text: gist,
        triple: input.triple.as_ref().map(|t| RawTriple {
            subject: t.subject.trim().into(),
            predicate: t.predicate.clone(),
            object: t.object.trim().into(),
        }),
        subject_rid: None,
        object_rid: None,
        confidence: input.confidence.unwrap_or(1.0),
        stack: input.stack.clone(),
        epoch: 1,
        session: ctx.session_id(),
        trajectory: ctx.meta.trajectory.clone(),
        supersedes: None,
        valid_from,
        valid_to,
        recorded_at: now,
        retired_at: None,
        appraisal: Appraisal::default(),
        tags,
        created_by: ctx.caller.credential.clone(),
        has_detail: false,
        source: None,
        stale: false,
        row_version: 0,
    };
    let session = ctx.session_write()?;
    let link_hints = LinkHints {
        about: input.about.iter().map(|a| a.trim().to_string()).collect(),
        entity_kinds: input.entity_kinds.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
    };
    Ok(Prepared {
        signals: self_report(input, now, trust, ctx.calibration_model().as_deref()),
        memory: NewMemory { memory, link_hints },
        kind_given: input.kind.is_some(),
        detail,
        replaces,
        session,
        about_refs,
        prefix: prefix.to_string(),
        source,
        redactions,
    })
}

/// Resolves a memory reference in this store: `not_found` naming `field`, or `ambiguous` with
/// candidates when a short ref matches several.
pub fn resolve(txn: &dyn ReadTxn, r: &str, field: &str) -> Result<Memory, ApiError> {
    let rids = match parse_ref(r) {
        Some(RefInput::Id(id)) => txn.by_id(&id)?.into_iter().collect(),
        Some(RefInput::Short(RefKind::Memory, s)) => txn.by_ref(&s)?,
        _ => vec![],
    };
    let mut found = txn.memories(&rids)?;
    match found.len() {
        0 => Err(ApiError::not_found("no memory with this ref").field(field)),
        1 => Ok(found.remove(0)),
        n => {
            let mut e = ApiError::new(wire::ErrorCode::Ambiguous, format!("{n} memories match this ref")).field(field);
            e.candidates = found
                .iter()
                .map(|m| wire::Candidate {
                    r#ref: m.id.hyphenated(),
                    name: m.r#ref.clone(),
                    kind: m.kind().word().into(),
                    summary: String::new(),
                })
                .collect();
            Err(e)
        }
    }
}

/// The supersession of `old` by a memory valid from `at` written with `trust` (architecture §2.2
/// rule 2; ingestion §14): checks and the change to apply. The checks run in the spec's order
/// (round 13): trust (`forbidden`), a rule (`invalid_input`), a retired memory (`conflict`), an
/// earlier start (`invalid_input`). A replacement at the same instant leaves the old memory an
/// empty validity interval (`valid_to = valid_from`), kept in history.
pub fn supersede_change(old: &Memory, trust: Trust, at: Millis, field: &str) -> Result<MemoryChange, ApiError> {
    if !trust.may_supersede(old.trust) {
        return Err(ApiError::forbidden("a writer cannot supersede a memory of higher trust").field(field));
    }
    if old.is_rule() {
        return Err(ApiError::invalid(field, "a rule changes only through rule add and rule retract"));
    }
    if old.status == Status::Retired {
        return Err(ApiError::conflict("the memory is retired").field(field));
    }
    if old.valid_from > at {
        return Err(ApiError::invalid(field, "the superseded memory starts after the new one"));
    }
    let valid_to = Some(old.valid_to.map_or(at, |t| t.min(at)));
    Ok(MemoryChange {
        rid: old.rid,
        valid_to: Some(valid_to),
        ..Default::default()
    })
}

/// Writes a prepared memory. Returns its `Written`, the superseded refs and the new rid.
pub fn apply(txn: &mut dyn WriteTxn, p: Prepared, now: Millis) -> Result<(Written, Vec<String>, MemRid), ApiError> {
    for (i, r) in &p.about_refs {
        // An identity no node holds (`entity link` creates them, P1b) is not_found (FX-28).
        let known = match parse_ref(r) {
            Some(RefInput::Short(RefKind::Node, s)) => !txn.node_by_ref(&s)?.is_empty(),
            _ if is_identity(r) => txn.node_by_identity(r)?.is_some(),
            _ => false,
        };
        if !known {
            return Err(
                ApiError::not_found("no entity holds this identity or ref: link it first (entity link)")
                    .field(format!("{}about[{i}]", p.prefix)),
            );
        }
    }
    // A name shared by two known people must not quietly inherit the oldest
    // identity. Ask for the existing node ref before committing the write.
    if p.memory.memory.origin == Origin::Remember {
        let mut names: Vec<_> = p.memory.link_hints.about.iter().map(|s| s.as_str()).collect();
        if let Some(t) = &p.memory.memory.triple {
            names.extend([t.subject.as_str(), t.object.as_str()]);
        }
        for name in names {
            if let crate::read::entities::Resolved::Ambiguous(nodes) = crate::read::entities::resolve(txn, name)? {
                return Err(crate::read::entities::ambiguous(txn, name, &nodes, "about", now)?);
            }
        }
    }
    let NewMemory { mut memory, link_hints } = p.memory;
    let trust = memory.trust;
    let mut superseded = Vec::new();
    let mut change = None;
    if let Some((r, field)) = &p.replaces {
        let old = resolve(txn, r, field)?;
        change = Some(supersede_change(&old, memory.trust, memory.valid_from, field)?);
        super::interval::preserve_tail(txn, &old, memory.valid_to, now)?;
        memory.supersedes = Some(old.rid);
        superseded.push(old.r#ref.clone());
    }
    if let Some(s) = &p.session {
        crate::write::threads::upsert(txn, s)?;
    }
    // C2: a lesson or preference under an open trajectory is staged (V8).
    memory.status = crate::write::trajectory::initial_status(txn, &memory)?;
    // C3: written in the agent's current epoch.
    memory.epoch = crate::write::epochs::current(txn)?;
    // C4a: the source is registered (authority none) and the memory anchored to its chunk.
    let mut source_node = None;
    if let Some(a) = &p.source {
        let by = crate::write::entities::Asserter {
            by: memory.created_by.as_str(),
            trust: memory.trust,
        };
        let (anchor, node) = crate::write::sources::register(txn, a, by, now)?;
        memory.source = Some(anchor);
        source_node = Some(node);
    }
    let status = memory.status;
    let (r#ref, id, session) = (memory.r#ref.clone(), memory.id, memory.session.clone());
    let rid = txn.insert_memories(&[NewMemory { memory, link_hints }])?[0];
    if let Some(node) = source_node {
        txn.put_mentions(&[crate::write::sources::mention(node, rid, now)])?;
    }
    if let Some(d) = p.detail {
        txn.put_details(&[DetailWrite { memory: rid, detail: d }])?;
    }
    if !p.signals.is_empty() {
        let signals: Vec<SignalWrite> = p
            .signals
            .into_iter()
            .map(|mut s| {
                s.memory = rid;
                s
            })
            .collect();
        txn.put_signals(&signals)?;
    }
    let mut events = vec![NewEvent {
        at: now,
        kind: EventKind::Received as i32,
        subject: format!("m:{}", id.hyphenated()),
        session: session.clone(),
        data: vec![("ref".into(), r#ref.clone())],
    }];
    if let Some(c) = change {
        txn.update_memories(&[c])?;
        events.push(NewEvent {
            at: now,
            kind: EventKind::Superseded as i32,
            subject: format!("m:{}", id.hyphenated()),
            session,
            data: vec![("by".into(), r#ref.clone())],
        });
    }
    txn.enqueue(&[jobs::intake_job(JobKind::Encode, rid, trust, now)])?;
    txn.append_events(&events)?;
    let written = Written {
        r#ref,
        stage: Stage::Received.to_wire(),
        status: status.to_wire(),
    };
    Ok((written, superseded, rid))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gist_is_cut_at_a_sentence_boundary() {
        let long = format!(
            "Postmortem of the invoice batch outage on 2026-03-03. {}",
            "The batch hung on a lock. ".repeat(100)
        );
        assert_eq!(gist_of(&long), "Postmortem of the invoice batch outage on 2026-03-03. The batch hung on a lock. The batch hung on a lock. The batch hung on a lock. The batch hung on a lock. The batch hung on a lock. The batch hung on a lock. The batch hung on a lock. The batch hung on a lock. The batch hung on a lock.");
        let one = format!("First. {}", "x".repeat(400));
        assert_eq!(gist_of(&one), "First.");
        let none = "word ".repeat(100);
        let g = gist_of(&none);
        assert!(g.len() <= GIST_CUT && g.ends_with("..."));
    }

    #[test]
    fn predicates_and_kinds() {
        assert!(valid_predicate("USES_ALGORITHM"));
        assert!(!valid_predicate("uses"));
        assert!(!valid_predicate("A"));
        assert!(valid_kind("person") && valid_kind("x-vendor") && !valid_kind("x-") && !valid_kind("human"));
    }
}
