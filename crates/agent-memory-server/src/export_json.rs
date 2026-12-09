//! The JSON lines of `agent-memory-export/1` (storage §14; P1a A11): one record per line, `type`
//! first, ids and enum words as in the spec's example, timestamps as RFC 3339 with milliseconds,
//! floats in their shortest form. The typed records are the core's (`model::export`); a stream
//! written here and read back is the same records.

mod threads;

use std::collections::BTreeMap;

use agent_memory_core::model::enums::*;
use agent_memory_core::model::episode::EpisodeState;
use agent_memory_core::model::export::*;
use agent_memory_core::model::graph::{LinkType, SpanTarget};
use agent_memory_core::model::memory::{Appraisal, LinkHints, Origin, RawTriple};
use agent_memory_core::model::vectors::SpaceState;
use agent_memory_core::ports::Uuid;
use agent_memory_proto::time::{format_ms, parse_ms};
use serde_json::{Map, Value};

mod p1b;
mod sources;

type Obj = Map<String, Value>;
type R<T> = Result<T, String>;

// ---- encoding -----------------------------------------------------------------------------------

fn f(x: f32) -> Value {
    // The shortest decimal that reads back as the same f32.
    let d: f64 = format!("{x}").parse().unwrap_or(0.0);
    serde_json::Number::from_f64(d).map_or(Value::from(0), Value::Number)
}

fn t(ms: i64) -> Value {
    Value::from(format_ms(ms))
}

fn ot(ms: Option<i64>) -> Value {
    ms.map_or(Value::Null, t)
}

fn os(s: &Option<String>) -> Value {
    s.as_ref().map_or(Value::Null, |s| Value::from(s.as_str()))
}

fn id(u: &Uuid) -> Value {
    Value::from(u.hyphenated())
}

fn kind_word(k: StoredKind) -> &'static str {
    match k {
        StoredKind::World => "world",
        StoredKind::Experience => "experience",
        StoredKind::Opinion => "opinion",
        StoredKind::Observation => "observation",
        StoredKind::Procedure => "procedure",
    }
}

const ORIGINS: [(Origin, &str); 8] = [
    (Origin::Remember, "remember"),
    (Origin::Capture, "capture"),
    (Origin::Extracted, "extracted"),
    (Origin::Reflection, "reflection"),
    (Origin::Projection, "projection"),
    (Origin::Import, "import"),
    (Origin::Manifest, "manifest"),
    (Origin::Admin, "admin"),
];

const ROLES: [&str; 5] = ["subject", "object", "mention", "author", "source"];

const LINKS: [(LinkType, &str); 8] = [
    (LinkType::DerivedFrom, "DERIVED_FROM"),
    (LinkType::Supports, "SUPPORTS"),
    (LinkType::Contradicts, "CONTRADICTS"),
    (LinkType::Supersedes, "SUPERSEDES"),
    (LinkType::SameEvent, "SAME_EVENT"),
    (LinkType::FollowedBy, "FOLLOWED_BY"),
    (LinkType::Exemplifies, "EXEMPLIFIES"),
    (LinkType::Related, "RELATED"),
];

fn span_word(s: SpanTarget) -> &'static str {
    match s {
        SpanTarget::Gist => "gist",
        SpanTarget::Detail => "detail",
        SpanTarget::Message => "message",
    }
}

fn put(o: &mut Obj, k: &str, v: impl Into<Value>) {
    o.insert(k.into(), v.into());
}

fn memory_fields(m: &MemoryRec, o: &mut Obj) {
    put(o, "id", id(&m.id));
    put(o, "authority", m.authority.word());
    put(o, "kind", kind_word(m.stored_kind));
    put(
        o,
        "origin",
        ORIGINS.iter().find(|(x, _)| *x == m.origin).map_or("remember", |x| x.1),
    );
    put(o, "trust", m.trust.word());
    put(o, "status", m.status.word());
    put(o, "stage", m.stage.word());
    put(o, "tier", m.tier.word());
    put(o, "sensitivity", m.sensitivity.word());
    put(o, "retired_reason", m.retired_reason.map_or(Value::Null, |r| Value::from(r.word())));
    put(o, "polarity", m.polarity.map_or(Value::Null, |p| Value::from(p.word())));
    put(o, "rule_scope", m.rule_scope.map_or(Value::Null, |p| Value::from(p.word())));
    put(o, "rule_key", os(&m.rule_key));
    put(o, "text", m.text.as_str());
    put(o, "search_extra", m.search_extra.as_str());
    put(
        o,
        "triple",
        m.triple.as_ref().map_or(
            Value::Null,
            |t| serde_json::json!({"subject": t.subject, "predicate": t.predicate, "object": t.object}),
        ),
    );
    put(
        o,
        "claim",
        m.claim
            .as_ref()
            .map_or(Value::Null, |(s, ob)| serde_json::json!({"subject": id(s), "object": id(ob)})),
    );
    put(o, "confidence", f(m.confidence));
    put(o, "stack", os(&m.stack));
    put(o, "epoch", m.epoch);
    put(o, "session", os(&m.session));
    put(o, "trajectory", os(&m.trajectory));
    put(o, "valid_from", t(m.valid_from));
    put(o, "valid_to", ot(m.valid_to));
    put(o, "recorded_at", t(m.recorded_at));
    put(o, "retired_at", ot(m.retired_at));
    put(
        o,
        "appraisal",
        serde_json::json!({"salience": f(m.appraisal.salience), "valence": f(m.appraisal.valence),
            "surprise": f(m.appraisal.surprise), "emotion": m.appraisal.emotion, "emotion2": m.appraisal.emotion2}),
    );
    put(o, "tags", m.tags.clone());
    put(o, "created_by", m.created_by.as_str());
    put(o, "stale", m.stale);
    sources::put_anchor(o, &m.source);
    put(o, "detail", os(&m.detail));
    put(
        o,
        "mentions",
        Value::Array(
            m.mentions
                .iter()
                .map(|x| {
                    let role = ROLES.get((x.role - 1).max(0) as usize).copied().unwrap_or("mention");
                    serde_json::json!({"node": id(&x.node), "role": role, "at": t(x.at)})
                })
                .collect(),
        ),
    );
    put(
        o,
        "spans",
        Value::Array(
            m.spans
                .iter()
                .map(|s| serde_json::json!({"target": span_word(s.target), "node": id(&s.node), "start": s.start, "len": s.len}))
                .collect(),
        ),
    );
    let h = &m.link_hints;
    put(
        o,
        "link_hints",
        if h.is_empty() {
            Value::Null
        } else {
            let kinds: Obj = h.entity_kinds.iter().map(|(k, v)| (k.clone(), Value::from(v.as_str()))).collect();
            serde_json::json!({"about": h.about, "entity_kinds": kinds})
        },
    );
}

/// The record as one line (no newline), `type` first.
pub fn encode(r: &ExportRecord) -> String {
    let mut o = Obj::new();
    match r {
        ExportRecord::Header(h) => {
            put(&mut o, "format", FORMAT);
            put(&mut o, "version", VERSION);
            put(&mut o, "exported_at", t(h.exported_at));
            put(
                &mut o,
                "source",
                serde_json::json!({"engine": h.engine, "backend": h.backend, "schema_version": h.schema_version, "store_id": h.store_id}),
            );
            put(
                &mut o,
                "agent",
                serde_json::json!({"agent_id": h.agent_id, "display_name": h.display_name}),
            );
            put(
                &mut o,
                "includes",
                serde_json::json!({"episodes": h.includes.episodes, "vectors": h.includes.vectors, "events": h.includes.events}),
            );
        }
        ExportRecord::Session(s) => {
            put(&mut o, "id", s.id.as_str());
            put(&mut o, "parent", os(&s.parent));
            put(&mut o, "label", os(&s.label));
            put(&mut o, "model", os(&s.model));
            put(&mut o, "started_at", t(s.started_at));
            threads::put_thread(&mut o, &s.thread);
        }
        ExportRecord::Node(n) => {
            put(&mut o, "id", id(&n.id));
            put(&mut o, "name", n.name.as_str());
            put(&mut o, "kind", n.kind.as_str());
            put(&mut o, "is_self", n.is_self);
            put(&mut o, "disambig", n.disambig.as_str());
            put(&mut o, "aliases", n.aliases.clone());
            let ids: Vec<Value> = n
                .identities
                .iter()
                .map(|i| {
                    let (ns, ext) = i.split_once(':').unwrap_or(("", i));
                    serde_json::json!({"namespace": ns, "external_id": ext})
                })
                .collect();
            put(&mut o, "identities", Value::Array(ids));
            put(&mut o, "summary", os(&n.summary));
            put(&mut o, "trust", n.trust.word());
            put(&mut o, "created_at", t(n.created_at));
            put(&mut o, "updated_at", t(n.updated_at));
        }
        ExportRecord::Memory(m) => memory_fields(m, &mut o),
        ExportRecord::Supersede(s) => {
            put(&mut o, "memory", id(&s.memory));
            put(&mut o, "supersedes", id(&s.supersedes));
        }
        ExportRecord::Signal(s) => {
            put(&mut o, "memory", id(&s.memory));
            put(&mut o, "channel", s.channel.as_str());
            put(&mut o, "value", f(s.value));
            put(&mut o, "valence", s.valence.map_or(Value::Null, f));
            put(&mut o, "tags", s.tags.clone());
            put(&mut o, "source_kind", s.source_kind.as_str());
            put(&mut o, "source_trust", s.source_trust.word());
            put(&mut o, "at", t(s.at));
        }
        ExportRecord::Link(l) => {
            put(&mut o, "from", id(&l.from));
            put(&mut o, "link", LINKS.iter().find(|(k, _)| *k == l.kind).map_or("RELATED", |x| x.1));
            put(&mut o, "to", id(&l.to));
            put(&mut o, "weight", f(l.weight));
            put(&mut o, "created_at", t(l.created_at));
        }
        ExportRecord::Episode(e) => {
            put(&mut o, "id", id(&e.id));
            put(&mut o, "session", os(&e.session));
            put(&mut o, "trajectory", os(&e.trajectory));
            put(&mut o, "created_by", e.created_by.as_str());
            put(&mut o, "min_trust", e.min_trust.word());
            put(&mut o, "bytes", e.bytes);
            put(&mut o, "occurred_at", t(e.occurred_at));
            put(&mut o, "recorded_at", t(e.recorded_at));
            put(&mut o, "state", e.state.word());
            put(&mut o, "extracted_at", ot(e.extracted_at));
            let msgs: Vec<Value> = e
                .messages
                .iter()
                .map(|m| {
                    let mut v = serde_json::json!({"seq": m.seq, "role": m.role, "source": m.source.word(), "name": os(&m.name),
                        "text": m.text, "memories": m.memories.iter().map(id).collect::<Vec<_>>(),
                        "author": m.author.as_ref().map_or(Value::Null, id)});
                    // T1: written only when set, so exports without threads are unchanged.
                    if m.injected {
                        v["injected"] = Value::Bool(true);
                    }
                    v
                })
                .collect();
            put(&mut o, "messages", Value::Array(msgs));
        }
        ExportRecord::Evidence(e) => {
            put(&mut o, "memory", id(&e.memory));
            put(&mut o, "episode", id(&e.episode));
            put(&mut o, "seqs", e.seqs.clone());
        }
        ExportRecord::Note(n) => {
            put(&mut o, "session", os(&n.session));
            put(&mut o, "section", n.section.as_str());
            put(&mut o, "committed", n.committed.as_str());
            put(&mut o, "updated_at", t(n.updated_at));
            put(&mut o, "updated_by", n.updated_by.as_str());
        }
        ExportRecord::Watchpoint(w) => {
            put(&mut o, "id", id(&w.id));
            put(&mut o, "on_entity", w.on_entity.as_ref().map_or(Value::Null, id));
            put(&mut o, "on_file_glob", os(&w.on_file_glob));
            put(&mut o, "on_tool", os(&w.on_tool));
            put(&mut o, "text", w.text.as_str());
            put(&mut o, "one_shot", w.one_shot);
            put(&mut o, "trust", w.trust.word());
            put(&mut o, "created_at", t(w.created_at));
            put(&mut o, "created_by", w.created_by.as_str());
            put(&mut o, "done_at", ot(w.done_at));
        }
        ExportRecord::Space(s) => {
            put(&mut o, "name", s.name.as_str());
            put(&mut o, "model", s.model.as_str());
            put(&mut o, "weights_hash", s.weights_hash.as_str());
            put(&mut o, "dims", s.dims);
            put(&mut o, "pooling", s.pooling.as_str());
            put(&mut o, "query_prefix", s.query_prefix.as_str());
            put(&mut o, "doc_prefix", s.doc_prefix.as_str());
            put(&mut o, "max_tokens", s.max_tokens);
            put(&mut o, "code_center", Value::Array(s.code_center.iter().map(|x| f(*x)).collect()));
            put(&mut o, "center_hash", s.center_hash.as_str());
            put(&mut o, "state", s.state.word());
            put(&mut o, "created_at", t(s.created_at));
        }
        ExportRecord::Vector(v) => {
            put(&mut o, "memory", id(&v.memory));
            put(&mut o, "space", v.space.as_str());
            put(&mut o, "vec", Value::Array(v.vec.iter().map(|x| f(*x)).collect()));
        }
        ExportRecord::Tombstone(x) => {
            put(&mut o, "id", x.id.as_str());
            put(&mut o, "kind", x.kind.as_str());
            put(&mut o, "deleted_at", t(x.deleted_at));
            put(&mut o, "reason", x.reason.as_str());
        }
        ExportRecord::Footer(x) => {
            let counts: Obj = x.counts.iter().map(|(k, v)| (k.clone(), Value::from(*v))).collect();
            put(&mut o, "counts", Value::Object(counts));
            put(&mut o, "blake3", x.blake3.as_str());
        }
        other => {
            p1b::encode(other, &mut o);
        }
    }
    let body = serde_json::to_string(&Value::Object(o)).unwrap_or_else(|_| "{}".into());
    let name = r.type_name();
    if body == "{}" {
        format!("{{\"type\":\"{name}\"}}")
    } else {
        format!("{{\"type\":\"{name}\",{}", &body[1..])
    }
}

// ---- decoding -----------------------------------------------------------------------------------

struct In<'a>(&'a Obj);

impl In<'_> {
    fn raw(&self, k: &str) -> R<&Value> {
        self.0.get(k).ok_or_else(|| format!("the record has no {k:?}"))
    }

    fn str(&self, k: &str) -> R<String> {
        self.raw(k)?
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| format!("{k:?} is not a string"))
    }

    fn opt_str(&self, k: &str) -> R<Option<String>> {
        match self.0.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.clone())),
            Some(_) => Err(format!("{k:?} is not a string")),
        }
    }

    fn u64(&self, k: &str) -> R<u64> {
        self.raw(k)?.as_u64().ok_or_else(|| format!("{k:?} is not a number"))
    }

    fn f32(&self, k: &str) -> R<f32> {
        self.raw(k)?
            .as_f64()
            .map(|x| x as f32)
            .ok_or_else(|| format!("{k:?} is not a number"))
    }

    fn opt_f32(&self, k: &str) -> R<Option<f32>> {
        match self.0.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => v.as_f64().map(|x| Some(x as f32)).ok_or_else(|| format!("{k:?} is not a number")),
        }
    }

    fn opt_u64(&self, k: &str) -> R<Option<u64>> {
        match self.0.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => v.as_u64().map(Some).ok_or_else(|| format!("{k:?} is not a number")),
        }
    }

    fn bool(&self, k: &str) -> R<bool> {
        self.raw(k)?.as_bool().ok_or_else(|| format!("{k:?} is not a boolean"))
    }

    fn time(&self, k: &str) -> R<i64> {
        parse_ms(&self.str(k)?).map_err(|e| format!("{k:?}: {e}"))
    }

    fn opt_time(&self, k: &str) -> R<Option<i64>> {
        self.opt_str(k)?
            .map(|s| parse_ms(&s).map_err(|e| format!("{k:?}: {e}")))
            .transpose()
    }

    fn uuid(&self, k: &str) -> R<Uuid> {
        let s = self.str(k)?;
        Uuid::parse(&s).ok_or_else(|| format!("{k:?} is not an id"))
    }

    fn opt_uuid(&self, k: &str) -> R<Option<Uuid>> {
        self.opt_str(k)?
            .map(|s| Uuid::parse(&s).ok_or_else(|| format!("{k:?} is not an id")))
            .transpose()
    }

    fn arr(&self, k: &str) -> R<&Vec<Value>> {
        match self.0.get(k) {
            None | Some(Value::Null) => Ok(empty()),
            Some(Value::Array(a)) => Ok(a),
            Some(_) => Err(format!("{k:?} is not a list")),
        }
    }

    fn strings(&self, k: &str) -> R<Vec<String>> {
        self.arr(k)?
            .iter()
            .map(|v| v.as_str().map(str::to_string).ok_or_else(|| format!("{k:?} holds a non-string")))
            .collect()
    }

    fn obj(&self, k: &str) -> R<Option<In<'_>>> {
        match self.0.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Object(o)) => Ok(Some(In(o))),
            Some(_) => Err(format!("{k:?} is not an object")),
        }
    }
}

fn empty() -> &'static Vec<Value> {
    static EMPTY: Vec<Value> = Vec::new();
    &EMPTY
}

fn by_word<T: Copy>(w: &str, ints: std::ops::RangeInclusive<i64>, from: fn(i64) -> Option<T>, word: fn(T) -> &'static str) -> R<T> {
    ints.filter_map(from)
        .find(|v| word(*v) == w)
        .ok_or_else(|| format!("unknown word {w:?}"))
}

fn trust(o: &In, k: &str) -> R<Trust> {
    by_word(&o.str(k)?, 0..=4, Trust::from_int, Trust::word)
}

fn opt_enum<T: Copy>(
    o: &In,
    k: &str,
    ints: std::ops::RangeInclusive<i64>,
    from: fn(i64) -> Option<T>,
    word: fn(T) -> &'static str,
) -> R<Option<T>> {
    o.opt_str(k)?.map(|w| by_word(&w, ints, from, word)).transpose()
}

fn memory(o: &In) -> R<MemoryRec> {
    let kind_w = o.str("kind")?;
    let stored_kind = [
        StoredKind::World,
        StoredKind::Experience,
        StoredKind::Opinion,
        StoredKind::Observation,
        StoredKind::Procedure,
    ]
    .into_iter()
    .find(|k| kind_word(*k) == kind_w)
    .ok_or("an unknown kind")?;
    let origin_w = o.str("origin")?;
    let origin = ORIGINS.iter().find(|x| x.1 == origin_w).map(|x| x.0).ok_or("an unknown origin")?;
    let triple = match o.obj("triple")? {
        Some(t) => Some(RawTriple {
            subject: t.str("subject")?,
            predicate: t.str("predicate")?,
            object: t.str("object")?,
        }),
        None => None,
    };
    let claim = match o.obj("claim")? {
        Some(c) => Some((c.uuid("subject")?, c.uuid("object")?)),
        None => None,
    };
    let ap = o.obj("appraisal")?.ok_or("a memory has no appraisal")?;
    let mut mentions = Vec::new();
    for v in o.arr("mentions")? {
        let Value::Object(m) = v else {
            return Err("a mention is not an object".into());
        };
        let m = In(m);
        let role_w = m.str("role")?;
        let role = ROLES.iter().position(|r| *r == role_w).ok_or("an unknown mention role")? as i32 + 1;
        mentions.push(MentionRec {
            node: m.uuid("node")?,
            role,
            at: m.time("at")?,
        });
    }
    let mut spans = Vec::new();
    for v in o.arr("spans")? {
        let Value::Object(s) = v else {
            return Err("a span is not an object".into());
        };
        let s = In(s);
        let tw = s.str("target")?;
        let target = [SpanTarget::Gist, SpanTarget::Detail, SpanTarget::Message]
            .into_iter()
            .find(|t| span_word(*t) == tw)
            .ok_or("an unknown span target")?;
        spans.push(SpanRec {
            target,
            node: s.uuid("node")?,
            start: s.u64("start")? as u32,
            len: s.u64("len")? as u32,
        });
    }
    let link_hints = match o.obj("link_hints")? {
        Some(h) => LinkHints {
            about: h.strings("about")?,
            entity_kinds: match h.obj("entity_kinds")? {
                Some(k) => {
                    k.0.iter()
                        .map(|(n, v)| Ok((n.clone(), v.as_str().ok_or("an entity kind is not a string")?.to_string())))
                        .collect::<R<Vec<_>>>()?
                }
                None => vec![],
            },
        },
        None => LinkHints::default(),
    };
    Ok(MemoryRec {
        id: o.uuid("id")?,
        authority: by_word(&o.str("authority")?, 1..=4, Authority::from_int, Authority::word)?,
        stored_kind,
        origin,
        trust: trust(o, "trust")?,
        status: by_word(&o.str("status")?, 0..=5, Status::from_int, Status::word)?,
        retired_reason: opt_enum(o, "retired_reason", 1..=6, RetiredReason::from_int, RetiredReason::word)?,
        stage: by_word(&o.str("stage")?, 0..=4, Stage::from_int, Stage::word)?,
        tier: by_word(&o.str("tier")?, 0..=2, Tier::from_int, Tier::word)?,
        sensitivity: by_word(&o.str("sensitivity")?, 0..=1, Sensitivity::from_int, Sensitivity::word)?,
        polarity: opt_enum(o, "polarity", -1..=1, Polarity::from_int, Polarity::word)?,
        rule_scope: opt_enum(o, "rule_scope", 1..=2, RuleScope::from_int, RuleScope::word)?,
        rule_key: o.opt_str("rule_key")?,
        text: o.str("text")?,
        search_extra: o.opt_str("search_extra")?.unwrap_or_default(),
        triple,
        claim,
        confidence: o.f32("confidence")?,
        stack: o.opt_str("stack")?,
        epoch: o.u64("epoch")? as u32,
        session: o.opt_str("session")?,
        trajectory: o.opt_str("trajectory")?,
        valid_from: o.time("valid_from")?,
        valid_to: o.opt_time("valid_to")?,
        recorded_at: o.time("recorded_at")?,
        retired_at: o.opt_time("retired_at")?,
        appraisal: Appraisal {
            salience: ap.f32("salience")?,
            valence: ap.f32("valence")?,
            surprise: ap.f32("surprise")?,
            emotion: ap.u64("emotion")? as i32,
            emotion2: ap.u64("emotion2")? as i32,
        },
        tags: o.strings("tags")?,
        created_by: o.str("created_by")?,
        stale: o.bool("stale")?,
        source: sources::anchor(o)?,
        detail: o.opt_str("detail")?,
        mentions,
        spans,
        link_hints,
    })
}

fn floats(o: &In, k: &str) -> R<Vec<f32>> {
    o.arr(k)?
        .iter()
        .map(|v| v.as_f64().map(|x| x as f32).ok_or_else(|| format!("{k:?} holds a non-number")))
        .collect()
}

/// Parses one line.
pub fn decode(line: &str) -> R<ExportRecord> {
    let v: Value = serde_json::from_str(line).map_err(|e| format!("not JSON: {e}"))?;
    let Value::Object(map) = v else {
        return Err("a record is a JSON object".into());
    };
    let o = In(&map);
    let ty = o.str("type")?;
    Ok(match ty.as_str() {
        "header" => {
            if o.str("format")? != FORMAT {
                return Err(format!("the format is not {FORMAT}"));
            }
            if o.u64("version")? != u64::from(VERSION) {
                return Err(format!("the version is not {VERSION}"));
            }
            let (src, agent, inc) = (
                o.obj("source")?.ok_or("no source")?,
                o.obj("agent")?.ok_or("no agent")?,
                o.obj("includes")?.ok_or("no includes")?,
            );
            ExportRecord::Header(Header {
                exported_at: o.time("exported_at")?,
                engine: src.str("engine")?,
                backend: src.str("backend")?,
                schema_version: src.u64("schema_version")? as u32,
                store_id: src.str("store_id")?,
                agent_id: agent.str("agent_id")?,
                display_name: agent.opt_str("display_name")?.unwrap_or_default(),
                includes: Includes {
                    episodes: inc.bool("episodes")?,
                    vectors: inc.bool("vectors")?,
                    events: inc.bool("events")?,
                },
            })
        }
        "session" => ExportRecord::Session(SessionRec {
            id: o.str("id")?,
            parent: o.opt_str("parent")?,
            label: o.opt_str("label")?,
            model: o.opt_str("model")?,
            thread: threads::session_thread(&o)?,
            started_at: o.time("started_at")?,
        }),
        "node" => {
            let mut identities = Vec::new();
            for v in o.arr("identities")? {
                let Value::Object(i) = v else {
                    return Err("an identity is not an object".into());
                };
                let i = In(i);
                identities.push(format!("{}:{}", i.str("namespace")?, i.str("external_id")?));
            }
            ExportRecord::Node(NodeRec {
                id: o.uuid("id")?,
                name: o.str("name")?,
                kind: o.str("kind")?,
                is_self: o.bool("is_self")?,
                disambig: o.opt_str("disambig")?.unwrap_or_default(),
                aliases: o.strings("aliases")?,
                identities,
                summary: o.opt_str("summary")?,
                trust: trust(&o, "trust")?,
                created_at: o.time("created_at")?,
                updated_at: o.time("updated_at")?,
            })
        }
        "memory" => ExportRecord::Memory(Box::new(memory(&o)?)),
        "supersede" => ExportRecord::Supersede(SupersedeRec {
            memory: o.uuid("memory")?,
            supersedes: o.uuid("supersedes")?,
        }),
        "signal" => ExportRecord::Signal(SignalRec {
            memory: o.uuid("memory")?,
            channel: o.str("channel")?,
            value: o.f32("value")?,
            valence: o.opt_f32("valence")?,
            tags: o.strings("tags")?,
            source_kind: o.str("source_kind")?,
            source_trust: trust(&o, "source_trust")?,
            at: o.time("at")?,
        }),
        "link" => {
            let w = o.str("link")?;
            ExportRecord::Link(LinkRec {
                from: o.uuid("from")?,
                kind: LINKS.iter().find(|x| x.1 == w).map(|x| x.0).ok_or("an unknown link type")?,
                to: o.uuid("to")?,
                weight: o.f32("weight")?,
                created_at: o.time("created_at")?,
            })
        }
        "episode" => {
            let mut messages = Vec::new();
            for v in o.arr("messages")? {
                let Value::Object(m) = v else {
                    return Err("a message is not an object".into());
                };
                let m = In(m);
                messages.push(MessageRec {
                    seq: m.u64("seq")? as u32,
                    role: m.str("role")?,
                    source: trust(&m, "source")?,
                    name: m.opt_str("name")?,
                    text: m.str("text")?,
                    memories: m
                        .strings("memories")?
                        .iter()
                        .map(|s| Uuid::parse(s).ok_or("a message memory is not an id".to_string()))
                        .collect::<R<Vec<_>>>()?,
                    author: m.opt_uuid("author")?,
                    injected: m.0.get("injected").and_then(Value::as_bool).unwrap_or(false),
                });
            }
            ExportRecord::Episode(Box::new(EpisodeRec {
                id: o.uuid("id")?,
                session: o.opt_str("session")?,
                trajectory: o.opt_str("trajectory")?,
                created_by: o.str("created_by")?,
                min_trust: trust(&o, "min_trust")?,
                bytes: o.u64("bytes")?,
                occurred_at: o.time("occurred_at")?,
                recorded_at: o.time("recorded_at")?,
                state: by_word(&o.str("state")?, 0..=3, EpisodeState::from_int, EpisodeState::word)?,
                extracted_at: o.opt_time("extracted_at")?,
                messages,
            }))
        }
        "evidence" => ExportRecord::Evidence(EvidenceRec {
            memory: o.uuid("memory")?,
            episode: o.uuid("episode")?,
            seqs: o.arr("seqs")?.iter().filter_map(|v| v.as_u64().map(|x| x as u32)).collect(),
        }),
        "note" => ExportRecord::Note(NoteRec {
            session: o.opt_str("session")?,
            section: o.str("section")?,
            committed: o.str("committed")?,
            updated_at: o.opt_time("updated_at")?.unwrap_or(0),
            updated_by: o.opt_str("updated_by")?.unwrap_or_else(|| "import".into()),
        }),
        "watchpoint" => ExportRecord::Watchpoint(WatchRec {
            id: o.uuid("id")?,
            on_entity: o.opt_uuid("on_entity")?,
            on_file_glob: o.opt_str("on_file_glob")?,
            on_tool: o.opt_str("on_tool")?,
            text: o.str("text")?,
            one_shot: o.bool("one_shot")?,
            trust: trust(&o, "trust")?,
            created_at: o.time("created_at")?,
            created_by: o.str("created_by")?,
            done_at: o.opt_time("done_at")?,
        }),
        "space" => ExportRecord::Space(SpaceRec {
            name: o.str("name")?,
            model: o.str("model")?,
            weights_hash: o.str("weights_hash")?,
            dims: o.u64("dims")? as u32,
            pooling: o.str("pooling")?,
            query_prefix: o.opt_str("query_prefix")?.unwrap_or_default(),
            doc_prefix: o.opt_str("doc_prefix")?.unwrap_or_default(),
            max_tokens: o.u64("max_tokens")? as u32,
            code_center: floats(&o, "code_center")?,
            center_hash: o.str("center_hash")?,
            state: SpaceState::from_word(&o.str("state")?).ok_or("an unknown space state")?,
            created_at: o.time("created_at")?,
        }),
        "vector" => ExportRecord::Vector(VectorRec {
            memory: o.uuid("memory")?,
            space: o.str("space")?,
            vec: floats(&o, "vec")?,
        }),
        "tombstone" => ExportRecord::Tombstone(TombstoneRec {
            id: o.str("id")?,
            kind: o.str("kind")?,
            deleted_at: o.time("deleted_at")?,
            reason: o.opt_str("reason")?.unwrap_or_default(),
        }),
        "footer" => {
            let counts: BTreeMap<String, u64> = match o.obj("counts")? {
                Some(c) => c.0.iter().filter_map(|(k, v)| v.as_u64().map(|n| (k.clone(), n))).collect(),
                None => BTreeMap::new(),
            };
            ExportRecord::Footer(Footer {
                counts,
                blake3: o.str("blake3")?,
            })
        }
        other => return p1b::decode(other, &o).unwrap_or_else(|| Err(format!("an unknown record type {other:?}"))),
    })
}
