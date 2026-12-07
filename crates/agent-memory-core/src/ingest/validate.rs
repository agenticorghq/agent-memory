//! The validator (ingestion §10): the write choke-point for model output. It treats the payload
//! as untrusted input and turns it into `Validated` rows-to-be, or refuses the whole payload
//! (V1) or single elements (V2, V5, V10, V12), reporting every rejection (V15).
//!
//! Implemented for episode extraction: V1 schema, V2 counts and sizes, V3 redaction, V4
//! sanitization, V5 evidence and trust, V6 kinds, V7 supersession refs and trust, V8 (everything
//! `active`), V10 time, V11 entity matches, V12 predicates (a bad claim loses the triple, not the memory), V13 rule proposals (dropped and
//! counted), V14 (in `apply`: one transaction guarded by the lease, with provenance), V15
//! rejections, V16 feedback (dropped and counted). V9 is the link stage's; V17 and V18 belong to
//! projections and reflection; V19 needs the privacy epoch of person forgetting (not built).

use std::collections::HashMap;

use serde_json::Value;

use super::input::Built;
use super::schema;
use crate::model::enums::{Kind, Trust};
use crate::model::predicates;
use crate::read::recall::temporal;
use crate::redact::redact;
use crate::sanitize::sanitize;
use crate::storage::*;
use crate::text::name_key;

/// Times are clamped to `[occurred − 10 y, occurred + 5 y]` (V10).
const BEFORE_MS: i64 = 10 * 365 * 86_400_000;
const AFTER_MS: i64 = 5 * 366 * 86_400_000;

/// A memory that passed validation.
#[derive(Debug, Clone, PartialEq)]
pub struct VMemory {
    /// Its position in the payload.
    pub index: usize,
    pub text: String,
    pub kind: Kind,
    pub about: Vec<String>,
    pub triple: Option<(String, String, String)>,
    pub confidence: f32,
    pub valid_from: Millis,
    pub valid_to: Option<Millis>,
    pub stack: Option<String>,
    pub evidence: Vec<u32>,
    /// The lowest trust among the cited messages (V5).
    pub trust: Trust,
    /// Memories it replaces, with the end of their validity (V7).
    pub supersedes: Vec<(MemRid, Millis)>,
    /// Kind hints for the names this memory mentions.
    pub entity_kinds: Vec<(String, String)>,
}

/// What a payload leaves after validation.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Validated {
    pub memories: Vec<VMemory>,
    /// Entities the payload named (after V11): name and kind.
    pub entities: Vec<(String, String)>,
    /// `(path, reason)` of everything dropped (V15).
    pub rejected: Vec<(String, String)>,
    /// Strings V3 changed.
    pub redactions: u32,
    /// Events whose `valid_from` was set from a date their text names (V10, I3).
    pub dated_from_text: u32,
}

/// What the validator may check the payload against.
pub struct Ctx<'a> {
    pub messages: &'a [EpisodeMessage],
    pub built: &'a Built,
    /// The current memories offered to the extractor, by their local ref.
    pub current: &'a HashMap<MemRid, Memory>,
    pub occurred_at: Millis,
    /// Date an event the model left on the episode's day by the date its text names (V10).
    pub date_events: bool,
}

const DAY_MS: i64 = 86_400_000;

fn s(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_string)
}

fn kind_of(word: &str) -> Option<Kind> {
    Some(match word {
        "fact" => Kind::Fact,
        "event" => Kind::Event,
        "lesson" => Kind::Lesson,
        "preference" => Kind::Preference,
        _ => return None,
    })
}

/// V3 and V4 on one string: redaction, then sanitization.
fn clean(x: &str, redactions: &mut u32) -> String {
    let r = redact(x);
    if r.text != x {
        *redactions += 1;
    }
    sanitize(&r.text)
}

fn time(x: &str) -> Option<Millis> {
    let (secs, nanos) = agent_memory_proto::time::parse_rfc3339(x).ok()?;
    Some(secs * 1000 + i64::from(nanos) / 1_000_000)
}

/// Validates a payload. `Err` is a V1 failure: the job fails with `invalid_payload`.
pub fn validate(payload: &str, ctx: &Ctx) -> Result<Validated, String> {
    let root: Value = serde_json::from_str(payload).map_err(|_| "the payload is not JSON".to_string())?;
    let Some(obj) = root.as_object() else {
        return Err("the payload is not an object".into());
    };
    let top = schema::schema();
    let props = top.get("properties").and_then(Value::as_object).ok_or("no schema")?;
    for k in obj.keys() {
        if !props.contains_key(k) {
            return Err(format!("unknown property {k}"));
        }
    }
    for k in top
        .get("required")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if !obj.get(k).is_some_and(Value::is_array) {
            return Err(format!("{k} is missing or not an array"));
        }
    }
    let mut out = Validated::default();
    // V2: sizes per element; the arrays' own maximum rejects the surplus.
    let element = |name: &str, out: &mut Validated| -> Vec<(usize, Value)> {
        let max = props[name].get("maxItems").and_then(Value::as_u64).unwrap_or(u64::MAX) as usize;
        let item = schema::items_schema(name);
        let mut ok = Vec::new();
        for (i, v) in obj[name].as_array().into_iter().flatten().enumerate() {
            let path = format!("{name}[{i}]");
            if i >= max {
                out.rejected.push((path, "V2: too many items".into()));
                continue;
            }
            let mut errs = Vec::new();
            if let Some(item) = item {
                schema::check(item, v, &path, &mut errs);
            }
            match errs.first() {
                Some((p, why)) => out.rejected.push((p.clone(), format!("V2: {why}"))),
                None => ok.push((i, v.clone())),
            }
        }
        ok
    };
    // Entities: V11 (a match must be a local id we gave out), the kind hints.
    let mut by_name: HashMap<String, String> = HashMap::new();
    let mut known_names: Vec<String> = Vec::new();
    for (i, e) in element("entities", &mut out) {
        let name = clean(&s(&e, "name").unwrap_or_default(), &mut out.redactions);
        let kind = s(&e, "kind").unwrap_or_default();
        if let Some(m) = s(&e, "match") {
            match ctx.built.entities.iter().find(|x| x.0 == m) {
                Some((_, node_ref)) => {
                    by_name.insert(name_key(&name), node_ref.clone());
                }
                None => out.rejected.push((
                    format!("entities[{i}].match"),
                    "V11: not a provided entity id; resolving by name".into(),
                )),
            }
        }
        known_names.push(name_key(&name));
        out.entities.push((name, kind));
    }
    let local = |x: &str| -> Option<&String> { ctx.built.entities.iter().find(|e| e.0 == x).map(|e| &e.1) };
    let is_local_shape = |x: &str| {
        x.strip_prefix('n')
            .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
    };
    // A name as the apply step wants it: a local id becomes the node's ref, a matched entity name
    // too; `None` for an id we did not give out.
    let resolve = |x: &str, redactions: &mut u32| -> Option<String> {
        let x = x.trim();
        if is_local_shape(x) {
            return local(x).cloned();
        }
        let c = clean(x, redactions);
        Some(by_name.get(&name_key(&c)).cloned().unwrap_or(c))
    };
    let mut seen_text = std::collections::HashSet::new();
    for (i, m) in element("memories", &mut out) {
        let path = format!("memories[{i}]");
        let reject = |out: &mut Validated, sub: &str, why: &str| out.rejected.push((format!("{path}{sub}"), why.to_string()));
        let Some(kind) = s(&m, "kind").and_then(|k| kind_of(&k)) else {
            reject(&mut out, ".kind", "V6: only fact, event, lesson and preference");
            continue;
        };
        let text = clean(&s(&m, "text").unwrap_or_default(), &mut out.redactions);
        if text.chars().count() < 8 {
            reject(&mut out, ".text", "V3: too short after redaction");
            continue;
        }
        if !seen_text.insert(crate::text::normalize_gist(&text)) {
            reject(&mut out, "", "duplicate of an earlier memory of this payload");
            continue;
        }
        // V5: every cited message exists; the memory's trust is the lowest among them.
        let evidence: Vec<u32> = {
            let mut e: Vec<u32> = m["evidence"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_u64)
                .map(|x| x as u32)
                .collect();
            e.sort_unstable();
            e.dedup();
            e
        };
        let cited: Vec<&EpisodeMessage> = evidence.iter().filter_map(|i| ctx.messages.iter().find(|x| x.seq == *i)).collect();
        if cited.len() != evidence.len() {
            reject(&mut out, ".evidence", "V5: a cited message does not exist");
            continue;
        }
        let trust = cited.iter().map(|x| x.source).min_by_key(|t| t.rank()).unwrap_or(Trust::External);
        // V10: time.
        let lo = ctx.occurred_at - BEFORE_MS;
        let hi = ctx.occurred_at + AFTER_MS;
        let mut valid_from = s(&m, "valid_from")
            .and_then(|t| time(&t))
            .map_or(ctx.occurred_at, |t| t.clamp(lo, hi));
        // SPEC: ingestion §10 V10 only clamps the model's times. About half the events an extractor
        // proposed in the I2 run carried the episode's own day although their text names another
        // (an absolute date, `last Sunday`, `two weeks ago`). When the model left an event on the
        // episode's day and the text names exactly one earlier day, `valid_from` is that day (start
        // of the UTC day); an ambiguous or later date, and every non-event, is left alone.
        if ctx.date_events && kind == Kind::Event && valid_from.div_euclid(DAY_MS) == ctx.occurred_at.div_euclid(DAY_MS) {
            if let Some(t) = temporal::event_date(&text, ctx.occurred_at).filter(|t| *t < valid_from.div_euclid(DAY_MS) * DAY_MS) {
                valid_from = t.clamp(lo, hi);
                out.dated_from_text += 1;
            }
        }
        let mut valid_to = s(&m, "valid_to").and_then(|t| time(&t)).map(|t| t.clamp(lo, hi));
        let bounded = m["time_bounded"].as_bool().unwrap_or(false);
        if bounded && valid_to.is_none_or(|t| t <= valid_from) {
            reject(&mut out, ".valid_to", "V10: a time-bounded memory needs valid_to after valid_from");
            continue;
        }
        if !bounded && valid_to.take().is_some() {
            reject(&mut out, ".valid_to", "V10: valid_to without time_bounded ignored");
        }
        // Names: about, and the triple's ends (local ids and matched names become node refs).
        let mut about = Vec::new();
        for a in m["about"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            match resolve(a, &mut out.redactions) {
                Some(r) if !r.is_empty() => about.push(r),
                _ => out
                    .rejected
                    .push((format!("{path}.about"), "V11: not a provided entity id; dropped".into())),
            }
        }
        let parts = (s(&m, "subject"), s(&m, "predicate"), s(&m, "object"));
        let triple = match parts {
            (Some(su), Some(p), Some(ob)) => {
                // SPEC: a synonym of a registered predicate is read as that predicate (I3, storage §3.3).
                let p = predicates::canonical(&p).to_string();
                let (rs, ro) = (resolve(&su, &mut out.redactions), resolve(&ob, &mut out.redactions));
                match (rs, ro) {
                    (Some(rs), Some(ro)) if !rs.is_empty() && !ro.is_empty() => {
                        // V12: structural predicates only between entities.
                        let structural = predicates::lookup(&p).is_some_and(|x| x.family == "structural");
                        let is_entity = |raw: &str, resolved: &str| {
                            known_names.contains(&name_key(raw)) || local(raw.trim()).is_some() || resolved.starts_with("n-")
                        };
                        // SPEC: ingestion §10 V12 rejects the element when a structural predicate does not
                        // join two entities. The I2 dry run lost real facts that way (a weak model left
                        // `entities` empty, 14 of 113 memories): the memory is sound, only its claim is
                        // not. The triple is dropped and the memory kept; the rejection is still reported.
                        if structural && !(is_entity(&su, &rs) && is_entity(&ob, &ro)) {
                            reject(
                                &mut out,
                                ".predicate",
                                "V12: a structural predicate only between entities; triple dropped",
                            );
                            None
                        } else {
                            Some((rs, p, ro))
                        }
                    }
                    _ => {
                        reject(
                            &mut out,
                            ".subject",
                            "V11: a triple end is not a provided entity id; triple dropped",
                        );
                        None
                    }
                }
            }
            // A subject alone is a memory about an entity, not a claim: nothing to report.
            (None, None, None) | (Some(_), None, None) => None,
            _ => {
                reject(
                    &mut out,
                    ".predicate",
                    "V12: a triple needs subject, predicate and object together; triple dropped",
                );
                None
            }
        };
        // V7: supersession only of refs we gave out, by a writer of at least the target's trust.
        let mut supersedes = Vec::new();
        for (j, sup) in m["supersedes"].as_array().into_iter().flatten().enumerate() {
            let r = s(sup, "ref").unwrap_or_default();
            let target = ctx.built.current.iter().find(|c| c.0 == r).and_then(|c| ctx.current.get(&c.1));
            let to = s(sup, "valid_to").and_then(|t| time(&t)).map(|t| t.clamp(lo, hi));
            let p = format!("{path}.supersedes[{j}]");
            match (target, to) {
                (Some(t), Some(to)) if !t.is_rule() && trust.may_supersede(t.trust) => supersedes.push((t.rid, to.max(t.valid_from))),
                (Some(t), _) if t.is_rule() => out.rejected.push((p, "V7: a rule is never superseded by extraction".into())),
                (Some(_), Some(_)) => out.rejected.push((p, "V7: the writer's trust is below the target's".into())),
                _ => out.rejected.push((p, "V7: not a ref of the current memories".into())),
            }
        }
        let mut entity_kinds = Vec::new();
        for (name, kind) in &out.entities {
            let key = name_key(name);
            let mentioned = about
                .iter()
                .chain(triple.iter().flat_map(|t| [&t.0, &t.2]))
                .any(|n| name_key(n) == key);
            if mentioned {
                entity_kinds.push((name.clone(), kind.clone()));
            }
        }
        out.memories.push(VMemory {
            index: i,
            text,
            kind,
            about,
            triple,
            confidence: m["confidence"].as_f64().unwrap_or(1.0).clamp(0.0, 1.0) as f32,
            valid_from,
            valid_to,
            stack: s(&m, "stack").map(|x| clean(&x, &mut out.redactions)),
            evidence,
            trust,
            supersedes,
            entity_kinds,
        });
    }
    // V13, V16 and the rest: valid by schema, not stored in this build; counted and reported.
    for (name, why) in [
        ("rule_proposals", "V13: rule proposals are not stored in this build"),
        ("feedback", "V16: feedback items are not applied in this build"),
        ("opinion_updates", "opinion updates are not applied in this build"),
        ("watchpoints", "watchpoints are not stored in this build"),
    ] {
        for (i, _) in element(name, &mut out) {
            out.rejected.push((format!("{name}[{i}]"), why.into()));
        }
    }
    Ok(out)
}
