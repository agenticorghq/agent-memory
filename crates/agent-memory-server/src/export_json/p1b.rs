//! The JSON of the records P1b added to `agent-memory-export/1` (storage §14, round 22): the
//! activation columns, staged note deltas, core memories, the identity log and its lineage,
//! `entity_stats`, the forget log, the kept `store_meta` keys and events. Same conventions as the
//! parent module: `type` first, ids as hyphenated UUIDs, enum words, RFC 3339 times.

use agent_memory_core::model::activation::Activation;
use agent_memory_core::model::export::*;
use agent_memory_core::model::feedback::MarkVerdict;
use agent_memory_core::model::forget::ForgetState;
use agent_memory_core::model::identity::{CoreStatus, EntityStats, Facet, IdentityChangeKind, LineageRole, LineageRow};
use agent_memory_core::model::notes::{NoteOp, NoteScope};
use serde_json::Value;

use super::{by_word, f, id, os, ot, put, t, trust, In, Obj, R};

const CORE_STATUS: [(CoreStatus, &str); 6] = [
    (CoreStatus::Candidate, "candidate"),
    (CoreStatus::Probation, "probation"),
    (CoreStatus::Active, "active"),
    (CoreStatus::Demoted, "demoted"),
    (CoreStatus::Superseded, "superseded"),
    (CoreStatus::Reverted, "reverted"),
];

const NOTE_OPS: [(NoteOp, &str); 3] = [(NoteOp::Set, "set"), (NoteOp::Append, "append"), (NoteOp::Clear, "clear")];

fn scope_word(s: NoteScope) -> &'static str {
    match s {
        NoteScope::Agent => "agent",
        NoteScope::Session => "session",
    }
}

fn ou64(v: Option<u64>) -> Value {
    v.map_or(Value::Null, Value::from)
}

fn facet(o: &In) -> R<Facet> {
    by_word(&o.str("facet")?, 1..=6, Facet::from_int, Facet::word)
}

/// Fills `o` for the records of this module; `false` for any other.
pub(super) fn encode(r: &ExportRecord, o: &mut Obj) -> bool {
    match r {
        ExportRecord::Activation(a) => {
            put(o, "memory", id(&a.memory));
            let events: Vec<Value> = a
                .activation
                .events
                .iter()
                .map(|(at, w)| serde_json::json!({"at": t(*at), "w": f(*w)}))
                .collect();
            put(o, "events", Value::Array(events));
            put(o, "old_n", a.activation.old_n);
            put(o, "old_first", ot(a.activation.old_first));
            put(o, "decay", f(a.activation.decay));
            put(o, "tier_check_at", ot(a.activation.tier_check_at));
        }
        ExportRecord::FeedbackMark(m) => {
            put(o, "memory", id(&m.memory));
            put(
                o,
                "verdict",
                if m.verdict == MarkVerdict::Harmful {
                    "harmful"
                } else {
                    "irrelevant"
                },
            );
            put(o, "scope", if m.any { "any" } else { "query" });
            let terms: Vec<Value> = m.terms.iter().map(|x| Value::from(format!("{x:016x}"))).collect();
            put(o, "terms", Value::Array(terms));
            put(o, "at", t(m.at));
        }
        ExportRecord::Utility(u) => {
            put(o, "memory", id(&u.memory));
            put(o, "alpha", u.utility.alpha);
            put(o, "beta", u.utility.beta);
            put(o, "obs", u.utility.obs);
            put(o, "wins", u.utility.wins);
        }
        ExportRecord::NoteDelta(d) => {
            put(o, "session", d.session.as_str());
            put(o, "scope", scope_word(d.scope));
            put(o, "section", d.section.as_str());
            put(o, "op", NOTE_OPS.iter().find(|x| x.0 == d.op).map_or("set", |x| x.1));
            put(o, "text", d.text.as_str());
            put(o, "if_etag", os(&d.if_etag));
            put(o, "created_at", t(d.created_at));
        }
        ExportRecord::Core(c) => {
            put(o, "id", id(&c.id));
            put(o, "memory", id(&c.memory));
            put(o, "facet", c.facet.word());
            put(o, "counterpart", c.counterpart.as_ref().map_or(Value::Null, id));
            put(o, "status", CORE_STATUS.iter().find(|x| x.0 == c.status).map_or("active", |x| x.1));
            put(o, "strength", f(c.strength));
            put(o, "evidence_count", c.evidence_count);
            put(o, "supersedes", c.supersedes.as_ref().map_or(Value::Null, id));
            put(o, "last_change", ou64(c.last_change));
            put(o, "proposed_at", t(c.proposed_at));
            put(o, "activated_at", ot(c.activated_at));
            put(o, "probation_until", ot(c.probation_until));
            put(o, "ended_at", ot(c.ended_at));
        }
        ExportRecord::IdentityLog(l) => {
            put(o, "seq", l.seq);
            put(o, "at", t(l.at));
            put(o, "change", l.change.word());
            put(o, "core", l.core.as_ref().map_or(Value::Null, id));
            put(o, "facet", l.facet.word());
            put(o, "actor", l.actor.as_str());
            put(o, "reason", l.reason.as_str());
            put(o, "text_before", l.text_before.as_ref().map_or(Value::Null, id));
            put(o, "text_after", l.text_after.as_ref().map_or(Value::Null, id));
            put(o, "etag_before", l.etag_before.as_str());
            put(o, "etag_after", l.etag_after.as_str());
        }
        ExportRecord::IdentityLineage(l) => {
            put(o, "change", l.change);
            put(o, "memory", id(&l.row.memory_id));
            put(o, "role", l.row.role.word());
            put(o, "weight", f(l.row.weight));
            put(o, "raw", f(l.row.raw));
            put(o, "trust", l.row.trust.word());
            put(o, "trigger", l.row.trigger);
        }
        ExportRecord::EntityStats(s) => {
            let e = &s.stats;
            put(o, "node", id(&s.node));
            put(o, "mentions", e.mentions);
            put(o, "interactions", e.interactions);
            put(o, "first_at", ot(e.first_at));
            put(o, "last_at", ot(e.last_at));
            put(o, "valence_sum", f(e.valence_sum));
            put(o, "valence_n", e.valence_n);
            put(o, "salience_max", f(e.salience_max));
            put(o, "emotions", e.emotions.to_vec());
            put(o, "feedback_pos", e.feedback_pos);
            put(o, "feedback_neg", e.feedback_neg);
        }
        ExportRecord::ForgetLog(l) => {
            put(o, "seq", l.seq);
            put(o, "at", t(l.at));
            put(o, "placeholder", l.placeholder.as_ref().map_or(Value::Null, id));
            put(o, "label", os(&l.label));
            put(o, "requested_by", l.requested_by.as_str());
            put(o, "attribution", os(&l.attribution));
            put(o, "reason", l.reason.as_str());
            put(o, "counts", l.counts.as_str());
            put(o, "state", l.state.word());
            put(o, "start_revision", l.start_revision);
            put(o, "checkpoint", os(&l.checkpoint));
        }
        ExportRecord::Meta(m) => {
            put(o, "key", m.key.as_str());
            put(o, "value", m.value.as_str());
        }
        ExportRecord::Event(e) => {
            put(o, "seq", e.seq);
            put(o, "at", t(e.at));
            put(o, "kind", e.kind);
            put(o, "subject", e.subject.as_str());
            put(o, "session", os(&e.session));
            let data: Vec<Value> = e.data.iter().map(|(k, v)| serde_json::json!([k, v])).collect();
            put(o, "data", Value::Array(data));
        }
        ExportRecord::Source(s) => super::sources::put_source(o, s),
        _ => return false,
    }
    true
}

/// Parses the record of `ty` if this module owns it.
pub(super) fn decode(ty: &str, o: &In) -> Option<R<ExportRecord>> {
    Some(match ty {
        "activation" => activation(o),
        "feedback_mark" => feedback_mark(o),
        "utility" => utility(o),
        "note_delta" => note_delta(o),
        "core" => core(o),
        "identity_log" => identity_log(o),
        "identity_lineage" => lineage(o),
        "entity_stats" => entity_stats(o),
        "forget_log" => forget_log(o),
        "meta" => (|| {
            Ok(ExportRecord::Meta(MetaRec {
                key: o.str("key")?,
                value: o.str("value")?,
            }))
        })(),
        "event" => event(o),
        "source" => super::sources::source(o),
        _ => return None,
    })
}

fn f64_of(o: &In, k: &str) -> R<f64> {
    o.raw(k)?.as_f64().ok_or_else(|| format!("{k:?} is not a number"))
}

fn activation(o: &In) -> R<ExportRecord> {
    let mut events = Vec::new();
    for v in o.arr("events")? {
        let Value::Object(e) = v else {
            return Err("an activation event is not an object".into());
        };
        let e = In(e);
        events.push((e.time("at")?, e.f32("w")?));
    }
    Ok(ExportRecord::Activation(ActivationRec {
        memory: o.uuid("memory")?,
        activation: Activation {
            events,
            old_n: f64_of(o, "old_n")?,
            old_first: o.opt_time("old_first")?,
            decay: o.f32("decay")?,
            tier_check_at: o.opt_time("tier_check_at")?,
        },
    }))
}

fn feedback_mark(o: &In) -> R<ExportRecord> {
    let verdict = match o.str("verdict")?.as_str() {
        "harmful" => MarkVerdict::Harmful,
        "irrelevant" => MarkVerdict::Irrelevant,
        v => return Err(format!("unknown verdict {v:?}")),
    };
    let any = match o.str("scope")?.as_str() {
        "any" => true,
        "query" => false,
        v => return Err(format!("unknown scope {v:?}")),
    };
    let mut terms = Vec::new();
    for v in o.arr("terms")? {
        let h = v
            .as_str()
            .and_then(|s| u64::from_str_radix(s, 16).ok())
            .ok_or("a term is not a hex hash")?;
        terms.push(h);
    }
    Ok(ExportRecord::FeedbackMark(FeedbackMarkRec {
        memory: o.uuid("memory")?,
        verdict,
        any,
        terms,
        at: o.time("at")?,
    }))
}

fn utility(o: &In) -> R<ExportRecord> {
    let count = |k: &str| -> R<u32> {
        o.raw(k)?
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| format!("{k:?} is not a count"))
    };
    Ok(ExportRecord::Utility(UtilityRec {
        memory: o.uuid("memory")?,
        utility: agent_memory_core::model::utility::Utility {
            alpha: f64_of(o, "alpha")?,
            beta: f64_of(o, "beta")?,
            obs: count("obs")?,
            wins: count("wins")?,
        },
    }))
}

fn note_delta(o: &In) -> R<ExportRecord> {
    let scope = match o.str("scope")?.as_str() {
        "agent" => NoteScope::Agent,
        "session" => NoteScope::Session,
        _ => return Err("an unknown note scope".into()),
    };
    let op = o.str("op")?;
    Ok(ExportRecord::NoteDelta(NoteDeltaRec {
        session: o.str("session")?,
        scope,
        section: o.str("section")?,
        op: NOTE_OPS.iter().find(|x| x.1 == op).map(|x| x.0).ok_or("an unknown note op")?,
        text: o.str("text")?,
        if_etag: o.opt_str("if_etag")?,
        created_at: o.time("created_at")?,
    }))
}

fn core(o: &In) -> R<ExportRecord> {
    let status = o.str("status")?;
    Ok(ExportRecord::Core(CoreRec {
        id: o.uuid("id")?,
        memory: o.uuid("memory")?,
        facet: facet(o)?,
        counterpart: o.opt_uuid("counterpart")?,
        status: CORE_STATUS
            .iter()
            .find(|x| x.1 == status)
            .map(|x| x.0)
            .ok_or("an unknown core status")?,
        strength: o.f32("strength")?,
        evidence_count: o.u64("evidence_count")? as u32,
        supersedes: o.opt_uuid("supersedes")?,
        last_change: o.opt_u64("last_change")?,
        proposed_at: o.time("proposed_at")?,
        activated_at: o.opt_time("activated_at")?,
        probation_until: o.opt_time("probation_until")?,
        ended_at: o.opt_time("ended_at")?,
    }))
}

fn identity_log(o: &In) -> R<ExportRecord> {
    Ok(ExportRecord::IdentityLog(IdentityLogRec {
        seq: o.u64("seq")?,
        at: o.time("at")?,
        change: by_word(&o.str("change")?, 1..=6, IdentityChangeKind::from_int, IdentityChangeKind::word)?,
        core: o.opt_uuid("core")?,
        facet: facet(o)?,
        actor: o.str("actor")?,
        reason: o.str("reason")?,
        text_before: o.opt_uuid("text_before")?,
        text_after: o.opt_uuid("text_after")?,
        etag_before: o.str("etag_before")?,
        etag_after: o.str("etag_after")?,
    }))
}

fn lineage(o: &In) -> R<ExportRecord> {
    Ok(ExportRecord::IdentityLineage(LineageRec {
        change: o.u64("change")?,
        row: LineageRow {
            memory_id: o.uuid("memory")?,
            role: by_word(&o.str("role")?, 1..=3, LineageRole::from_int, LineageRole::word)?,
            weight: o.f32("weight")?,
            raw: o.f32("raw")?,
            trust: trust(o, "trust")?,
            trigger: o.bool("trigger")?,
        },
    }))
}

fn entity_stats(o: &In) -> R<ExportRecord> {
    let mut emotions = [0u32; 7];
    for (i, v) in o.arr("emotions")?.iter().take(7).enumerate() {
        emotions[i] = v.as_u64().ok_or("an emotion count is not a number")? as u32;
    }
    Ok(ExportRecord::EntityStats(EntityStatsRec {
        node: o.uuid("node")?,
        stats: EntityStats {
            mentions: o.u64("mentions")? as u32,
            interactions: o.u64("interactions")? as u32,
            first_at: o.opt_time("first_at")?,
            last_at: o.opt_time("last_at")?,
            valence_sum: o.f32("valence_sum")?,
            valence_n: o.u64("valence_n")? as u32,
            salience_max: o.f32("salience_max")?,
            emotions,
            feedback_pos: o.u64("feedback_pos")? as u32,
            feedback_neg: o.u64("feedback_neg")? as u32,
        },
    }))
}

fn forget_log(o: &In) -> R<ExportRecord> {
    Ok(ExportRecord::ForgetLog(ForgetRec {
        seq: o.u64("seq")?,
        at: o.time("at")?,
        placeholder: o.opt_uuid("placeholder")?,
        label: o.opt_str("label")?,
        requested_by: o.str("requested_by")?,
        attribution: o.opt_str("attribution")?,
        reason: o.str("reason")?,
        counts: o.str("counts")?,
        state: ForgetState::from_word(&o.str("state")?).ok_or("an unknown forget state")?,
        start_revision: o.u64("start_revision")?,
        checkpoint: o.opt_str("checkpoint")?,
    }))
}

fn event(o: &In) -> R<ExportRecord> {
    let mut data = Vec::new();
    for v in o.arr("data")? {
        match v.as_array().map(Vec::as_slice) {
            Some([Value::String(k), Value::String(x)]) => data.push((k.clone(), x.clone())),
            _ => return Err("an event datum is not a [key, value] pair".into()),
        }
    }
    Ok(ExportRecord::Event(EventRec {
        seq: o.u64("seq")?,
        at: o.time("at")?,
        kind: o.u64("kind")? as i32,
        subject: o.str("subject")?,
        session: o.opt_str("session")?,
        data,
    }))
}

#[cfg(test)]
mod tests {
    use super::super::{decode, encode, f, Footer};
    use super::{Activation, CoreStatus, EntityStats, Facet, ForgetState, IdentityChangeKind, LineageRole, LineageRow, NoteOp, NoteScope};
    use agent_memory_core::model::export::*;

    #[test]
    fn floats_keep_their_short_form_and_value() {
        for x in [0.62f32, -0.7, 0.1, 1.0, 1e-7, 123456.79] {
            let v = f(x);
            assert_eq!(v.as_f64().map(|d| d as f32), Some(x), "{x}");
        }
        assert_eq!(f(0.62).to_string(), "0.62");
    }

    #[test]
    fn every_p1b_record_round_trips_through_its_line() {
        use agent_memory_core::model::enums::Trust;
        use agent_memory_core::ports::Uuid;
        let id = |n: u32| Uuid::parse(&format!("01930000-0000-7000-8000-{n:012x}")).unwrap();
        let recs = vec![
            ExportRecord::Activation(ActivationRec {
                memory: id(1),
                activation: Activation {
                    events: vec![(1_000, 1.0), (2_000, 0.5)],
                    old_n: 2.25,
                    old_first: Some(500),
                    decay: 0.35,
                    tier_check_at: Some(9_000),
                },
            }),
            ExportRecord::NoteDelta(NoteDeltaRec {
                session: "s1".into(),
                scope: NoteScope::Session,
                section: "todo".into(),
                op: NoteOp::Append,
                text: "later".into(),
                if_etag: Some("ab".into()),
                created_at: 5,
            }),
            ExportRecord::Core(CoreRec {
                id: id(2),
                memory: id(1),
                facet: Facet::Relationship,
                counterpart: Some(id(3)),
                status: CoreStatus::Probation,
                strength: 0.8,
                evidence_count: 3,
                supersedes: Some(id(4)),
                last_change: Some(7),
                proposed_at: 1,
                activated_at: None,
                probation_until: Some(2),
                ended_at: None,
            }),
            ExportRecord::IdentityLog(IdentityLogRec {
                seq: 7,
                at: 3,
                change: IdentityChangeKind::Revert,
                core: Some(id(2)),
                facet: Facet::Lesson,
                actor: "adm".into(),
                reason: "no".into(),
                text_before: None,
                text_after: Some(id(1)),
                etag_before: "e1".into(),
                etag_after: "e2".into(),
            }),
            ExportRecord::IdentityLineage(LineageRec {
                change: 7,
                row: LineageRow {
                    memory_id: id(1),
                    role: LineageRole::Edit,
                    weight: 1.0,
                    raw: 0.9,
                    trust: Trust::Admin,
                    trigger: true,
                },
            }),
            ExportRecord::EntityStats(EntityStatsRec {
                node: id(3),
                stats: EntityStats {
                    mentions: 4,
                    interactions: 2,
                    first_at: Some(1),
                    last_at: Some(2),
                    valence_sum: -0.5,
                    valence_n: 2,
                    salience_max: 0.7,
                    emotions: [0, 1, 0, 0, 0, 2, 0],
                    feedback_pos: 1,
                    feedback_neg: 0,
                },
            }),
            ExportRecord::ForgetLog(ForgetRec {
                seq: 1,
                at: 9,
                placeholder: Some(id(3)),
                label: Some("Person A (forgotten)".into()),
                requested_by: "adm".into(),
                attribution: None,
                reason: "asked".into(),
                counts: "{\"memories\":3}".into(),
                state: ForgetState::Completed,
                start_revision: 12,
                checkpoint: None,
            }),
            ExportRecord::Meta(MetaRec {
                key: "privacy_epoch".into(),
                value: "2".into(),
            }),
            ExportRecord::Event(EventRec {
                seq: 4,
                at: 8,
                kind: 28,
                subject: "c:x".into(),
                session: Some("s1".into()),
                data: vec![("a".into(), "b".into()), ("a".into(), "c".into())],
            }),
        ];
        for r in recs {
            let line = encode(&r);
            assert!(line.starts_with(&format!("{{\"type\":\"{}\"", r.type_name())), "{line}");
            assert_eq!(decode(&line).unwrap(), r, "{line}");
        }
    }

    #[test]
    fn a_footer_and_a_node_round_trip() {
        let foot = ExportRecord::Footer(Footer {
            counts: [("memory".to_string(), 3u64), ("node".to_string(), 2)].into_iter().collect(),
            blake3: "ab".repeat(32),
        });
        let line = encode(&foot);
        assert!(line.starts_with("{\"type\":\"footer\","), "{line}");
        assert_eq!(decode(&line).unwrap(), foot);
        assert!(decode("{\"type\":\"wat\"}").is_err());
        assert!(decode("not json").is_err());
    }
}
