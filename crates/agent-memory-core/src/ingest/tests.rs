//! The validator's cases (ingestion §10): every rule it enforces on episode extraction, with the
//! payload that breaks it.

use std::collections::HashMap;

use serde_json::{json, Value};

use super::input::Built;
use super::validate::{validate, Ctx};
use crate::model::enums::*;
use crate::ports::Uuid;
use crate::storage::*;

const T0: i64 = 1_772_355_600_000;

fn msg(seq: u32, role: &str, source: Trust) -> EpisodeMessage {
    EpisodeMessage {
        seq,
        role: role.into(),
        source,
        name: None,
        text: format!("message {seq}"),
        memories: vec![],
        injected: false,
    }
}

fn current_memory(rid: u64, trust: Trust, authority: Authority) -> Memory {
    Memory {
        rid: MemRid(rid),
        id: Uuid([rid as u8; 16]),
        r#ref: format!("m-{rid:010}"),
        authority,
        stored_kind: StoredKind::World,
        origin: Origin::Remember,
        trust,
        status: Status::Active,
        retired_reason: None,
        stage: Stage::Consolidated,
        tier: Tier::Hot,
        sensitivity: Sensitivity::Normal,
        polarity: None,
        rule_scope: None,
        rule_key: None,
        text: "Auth_Service signs JWTs with RS256.".into(),
        text_hash: 1,
        search_extra: String::new(),
        triple: None,
        subject_rid: None,
        object_rid: None,
        confidence: 1.0,
        stack: None,
        epoch: 1,
        session: None,
        trajectory: None,
        supersedes: None,
        valid_from: T0 - 86_400_000,
        valid_to: None,
        recorded_at: T0,
        retired_at: None,
        appraisal: Appraisal::default(),
        tags: vec![],
        created_by: "x".into(),
        has_detail: false,
        source: None,
        stale: false,
        row_version: 1,
    }
}

fn memory(extra: Value) -> Value {
    let mut m = json!({"text": "Ana_Ruiz moved Auth_Service to EdDSA.", "kind": "fact", "about": [], "subject": null,
        "predicate": null, "object": null, "confidence": 0.9, "valid_from": null, "valid_to": null,
        "time_bounded": false, "stack": null, "evidence": [0], "supersedes": []});
    for (k, v) in extra.as_object().cloned().unwrap_or_default() {
        m[k] = v;
    }
    m
}

fn payload(memories: Vec<Value>, entities: Vec<Value>) -> String {
    json!({"entities": entities, "memories": memories, "rule_proposals": [], "feedback": [], "opinion_updates": [], "watchpoints": []})
        .to_string()
}

struct Fx {
    messages: Vec<EpisodeMessage>,
    built: Built,
    current: HashMap<MemRid, Memory>,
}

fn fx() -> Fx {
    let m = |rid, trust, authority| (MemRid(rid), current_memory(rid, trust, authority));
    Fx {
        messages: vec![
            msg(0, "user", Trust::Person),
            msg(1, "assistant", Trust::Agent),
            msg(2, "tool", Trust::External),
        ],
        built: Built {
            input: Value::Null,
            entities: vec![("n1".into(), "n-0000000001".into())],
            entity_keys: vec![],
            current: vec![("c1".into(), MemRid(1)), ("c2".into(), MemRid(2)), ("c3".into(), MemRid(3))],
            episode: EpisodeRid(1),
            messages: 3,
            occurred_at: T0,
            source_digest: None,
        },
        current: [
            m(1, Trust::Agent, Authority::Fact),
            m(2, Trust::Admin, Authority::Fact),
            m(3, Trust::Agent, Authority::Rule),
        ]
        .into(),
    }
}

fn run(f: &Fx, p: &str) -> Result<super::validate::Validated, String> {
    validate(
        p,
        &Ctx {
            messages: &f.messages,
            built: &f.built,
            current: &f.current,
            occurred_at: T0,
            date_events: true,
        },
    )
}

fn rejected(v: &super::validate::Validated, rule: &str) -> bool {
    v.rejected.iter().any(|(_, why)| why.starts_with(rule))
}

#[test]
fn v1_the_payload_must_match_the_schema() {
    let f = fx();
    assert!(run(&f, "not json").is_err());
    assert!(run(&f, "[]").is_err());
    assert!(run(&f, r#"{"memories": []}"#).is_err(), "required arrays missing");
    let extra =
        json!({"entities": [], "memories": [], "rule_proposals": [], "feedback": [], "opinion_updates": [], "watchpoints": [], "x": 1});
    assert!(run(&f, &extra.to_string()).is_err(), "an unknown property");
    assert!(run(&f, &payload(vec![], vec![])).unwrap().memories.is_empty());
}

#[test]
fn v2_counts_and_sizes_reject_the_element_not_the_payload() {
    let f = fx();
    let long = "x".repeat(501);
    let many: Vec<Value> = (0..52)
        .map(|i| memory(json!({"text": format!("distinct memory number {i} about something")})))
        .collect();
    let v = run(&f, &payload(many, vec![])).unwrap();
    assert_eq!(v.memories.len(), 50, "the 51st and 52nd are over the schema's count");
    assert_eq!(v.rejected.iter().filter(|r| r.1.starts_with("V2: too many")).count(), 2);
    let v = run(
        &f,
        &payload(
            vec![memory(json!({"text": long})), memory(json!({"text": "A fine memory here."}))],
            vec![],
        ),
    )
    .unwrap();
    assert_eq!(v.memories.len(), 1);
    assert!(rejected(&v, "V2"));
    let v = run(&f, &payload(vec![memory(json!({"confidence": 1.5}))], vec![])).unwrap();
    assert!(v.memories.is_empty() && rejected(&v, "V2"));
}

#[test]
fn v3_and_v4_redact_and_sanitize_every_string() {
    let f = fx();
    let text = "The key is sk-ant-api03-ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789 and \u{202e}hidden";
    let v = run(&f, &payload(vec![memory(json!({"text": text}))], vec![])).unwrap();
    let t = &v.memories[0].text;
    assert!(!t.contains("sk-ant") && !t.contains('\u{202e}'), "{t}");
    assert!(v.redactions >= 1);
}

#[test]
fn v5_evidence_must_exist_and_trust_is_the_lowest_cited() {
    let f = fx();
    let v = run(&f, &payload(vec![memory(json!({"evidence": [0, 7]}))], vec![])).unwrap();
    assert!(v.memories.is_empty() && rejected(&v, "V5"), "message 7 does not exist");
    let v = run(&f, &payload(vec![memory(json!({"evidence": [0]}))], vec![])).unwrap();
    assert_eq!(v.memories[0].trust, Trust::Person);
    let v = run(&f, &payload(vec![memory(json!({"evidence": [0, 1]}))], vec![])).unwrap();
    assert_eq!(v.memories[0].trust, Trust::Agent, "a person and an assistant message: the lower");
    let v = run(&f, &payload(vec![memory(json!({"evidence": [2, 0]}))], vec![])).unwrap();
    assert_eq!(v.memories[0].trust, Trust::External, "a tool message caps the memory at external");
    let v = run(&f, &payload(vec![memory(json!({"evidence": []}))], vec![])).unwrap();
    assert!(v.memories.is_empty(), "no memory without evidence");
}

#[test]
fn v6_only_the_four_kinds() {
    let f = fx();
    for kind in ["rule", "observation", "opinion"] {
        let v = run(&f, &payload(vec![memory(json!({"kind": kind}))], vec![])).unwrap();
        assert!(v.memories.is_empty(), "{kind}");
    }
}

#[test]
fn v7_supersession_only_of_given_refs_by_a_trusted_writer() {
    let f = fx();
    let sup = |r: &str| json!([{"ref": r, "valid_to": "2026-03-01T00:00:00Z"}]);
    let v = run(&f, &payload(vec![memory(json!({"supersedes": sup("c1")}))], vec![])).unwrap();
    assert_eq!(v.memories[0].supersedes.len(), 1, "a person's memory may supersede an agent's");
    let v = run(&f, &payload(vec![memory(json!({"supersedes": sup("c9")}))], vec![])).unwrap();
    assert!(
        v.memories[0].supersedes.is_empty() && rejected(&v, "V7: not a ref"),
        "a ref never offered"
    );
    let v = run(&f, &payload(vec![memory(json!({"supersedes": sup("c2")}))], vec![])).unwrap();
    assert!(
        v.memories[0].supersedes.is_empty() && rejected(&v, "V7: the writer's trust"),
        "admin memory against a person writer"
    );
    let v = run(&f, &payload(vec![memory(json!({"supersedes": sup("c3")}))], vec![])).unwrap();
    assert!(v.memories[0].supersedes.is_empty() && rejected(&v, "V7: a rule"), "never a rule");
    let v = run(
        &f,
        &payload(vec![memory(json!({"evidence": [2], "supersedes": sup("c1")}))], vec![]),
    )
    .unwrap();
    assert!(v.memories[0].supersedes.is_empty(), "an external message supersedes nothing");
}

#[test]
fn v10_time_is_anchored_clamped_and_consistent() {
    let f = fx();
    let v = run(&f, &payload(vec![memory(json!({}))], vec![])).unwrap();
    assert_eq!(v.memories[0].valid_from, T0, "anchored to the reference time");
    let v = run(&f, &payload(vec![memory(json!({"valid_from": "1900-01-01T00:00:00Z"}))], vec![])).unwrap();
    assert!(v.memories[0].valid_from > T0 - 11 * 365 * 86_400_000, "clamped to ten years back");
    let v = run(&f, &payload(vec![memory(json!({"valid_from": "2999-01-01T00:00:00Z"}))], vec![])).unwrap();
    assert!(v.memories[0].valid_from < T0 + 6 * 366 * 86_400_000, "clamped to five years ahead");
    let bounded = json!({"time_bounded": true, "valid_from": "2026-03-01T00:00:00Z", "valid_to": "2026-02-01T00:00:00Z"});
    let v = run(&f, &payload(vec![memory(bounded)], vec![])).unwrap();
    assert!(v.memories.is_empty() && rejected(&v, "V10"), "valid_to before valid_from");
    let v = run(&f, &payload(vec![memory(json!({"time_bounded": true}))], vec![])).unwrap();
    assert!(v.memories.is_empty(), "time-bounded without an end");
    let v = run(&f, &payload(vec![memory(json!({"valid_to": "2026-04-01T00:00:00Z"}))], vec![])).unwrap();
    assert_eq!(v.memories[0].valid_to, None, "an end without time_bounded is ignored");
}

#[test]
fn v11_entity_matches_must_be_provided_ids() {
    let f = fx();
    let ent = |m: Value| json!({"name": "Ana_Ruiz", "kind": "person", "match": m, "aliases": []});
    let v = run(&f, &payload(vec![memory(json!({"about": ["Ana_Ruiz"]}))], vec![ent(json!("n1"))])).unwrap();
    assert_eq!(
        v.memories[0].about,
        vec!["n-0000000001".to_string()],
        "a matched name resolves to the node"
    );
    let v = run(&f, &payload(vec![memory(json!({"about": ["Ana_Ruiz"]}))], vec![ent(json!("n9"))])).unwrap();
    assert!(
        rejected(&v, "V11") && v.memories[0].about == vec!["Ana_Ruiz".to_string()],
        "a match never offered is ignored"
    );
    let v = run(&f, &payload(vec![memory(json!({"about": ["n1", "n7"]}))], vec![])).unwrap();
    assert_eq!(
        v.memories[0].about,
        vec!["n-0000000001".to_string()],
        "an unknown local id is dropped"
    );
}

#[test]
fn v12_predicates_and_structural_claims() {
    let f = fx();
    let t = |s: &str, p: &str, o: &str| json!({"subject": s, "predicate": p, "object": o});
    let v = run(&f, &payload(vec![memory(t("Ana_Ruiz", "WORKS_AT", "Initech"))], vec![])).unwrap();
    assert!(v.memories[0].triple.is_some(), "a custom predicate between names");
    let v = run(&f, &payload(vec![memory(t("Ana_Ruiz", "works at", "Initech"))], vec![])).unwrap();
    assert!(
        v.memories.is_empty() && rejected(&v, "V2"),
        "a lower-case predicate breaks the schema"
    );
    let v = run(&f, &payload(vec![memory(t("Docling", "REQUIRES_RUNTIME", "Python"))], vec![])).unwrap();
    assert!(
        v.memories.len() == 1 && v.memories[0].triple.is_none() && rejected(&v, "V12"),
        "a structural predicate needs entities: the triple goes, the memory stays"
    );
    let ents = vec![
        json!({"name": "Docling", "kind": "library", "match": null, "aliases": []}),
        json!({"name": "Python", "kind": "runtime", "match": null, "aliases": []}),
    ];
    let v = run(&f, &payload(vec![memory(t("Docling", "REQUIRES_RUNTIME", "Python"))], ents)).unwrap();
    assert_eq!(v.memories[0].entity_kinds.len(), 2, "the entities' kinds travel as hints");
    let v = run(
        &f,
        &payload(vec![memory(json!({"subject": "Ana_Ruiz", "predicate": "WORKS_AT"}))], vec![]),
    )
    .unwrap();
    assert!(
        v.memories[0].triple.is_none() && rejected(&v, "V12"),
        "a partial triple is dropped, the memory stays"
    );
}

#[test]
fn v13_and_v16_rules_and_feedback_are_not_stored() {
    let f = fx();
    let p = json!({"entities": [], "memories": [],
        "rule_proposals": [{"text": "Never freeze production on Fridays.", "polarity": "forbid", "target": "Prod_Freeze", "applies_to": null, "evidence": [0]}],
        "feedback": [{"author": "n1", "polarity": "praise", "strength": 0.5, "about": null, "evidence": [0]}],
        "opinion_updates": [], "watchpoints": []})
    .to_string();
    let v = run(&f, &p).unwrap();
    assert!(v.memories.is_empty());
    assert!(rejected(&v, "V13") && rejected(&v, "V16"), "{:?}", v.rejected);
}

#[test]
fn identical_memories_of_one_payload_are_stored_once() {
    let f = fx();
    let v = run(
        &f,
        &payload(
            vec![memory(json!({})), memory(json!({"text": "ana_ruiz  moved AUTH_SERVICE to eddsa."}))],
            vec![],
        ),
    )
    .unwrap();
    assert_eq!(v.memories.len(), 1);
}

#[test]
fn v10_an_event_left_on_the_episodes_day_is_dated_by_its_text() {
    use agent_memory_proto::time::format_day;
    const DAY: i64 = 86_400_000;
    let f = fx();
    let at = |n: i64| (T0.div_euclid(DAY) - n) * DAY;
    let iso = format_day(at(3));
    let ev = |text: String, extra: Value| {
        let mut m = memory(json!({"text": text, "kind": "event"}));
        for (k, v) in extra.as_object().cloned().unwrap_or_default() {
            m[k] = v;
        }
        m
    };
    let v = run(
        &f,
        &payload(
            vec![
                ev(format!("The user bought a bike on {iso}."), json!({})),
                ev("The user went hiking yesterday.".into(), json!({})),
                ev("The user started a course two weeks ago.".into(), json!({})),
                ev("The user adopted a dog recently.".into(), json!({})),
                ev("The user and a friend went away in the last days of a long trip.".into(), json!({})),
                // The model's own date wins; a fact is not an event; the plan is not an earlier day.
                ev(
                    format!("The user bought a bike on {iso}."),
                    json!({"valid_from": "2020-01-01T00:00:00Z", "text": "The user bought a bike on 2020-01-01, not 2026."}),
                ),
                memory(json!({"text": format!("The user's car was serviced on {iso}."), "kind": "fact"})),
                ev(
                    format!("The user will attend a wedding on {}.", format_day(T0 + 10 * DAY)),
                    json!({}),
                ),
            ],
            vec![],
        ),
    )
    .unwrap();
    let from: Vec<i64> = v.memories.iter().map(|m| m.valid_from).collect();
    assert_eq!(from[0], at(3), "an absolute date");
    assert_eq!(from[1], at(1), "yesterday");
    assert_eq!(from[2], at(14), "two weeks ago");
    assert_eq!(from[3], T0, "no date: the episode time");
    assert_eq!(from[4], T0, "no expression");
    assert_eq!(from[5], 1_577_836_800_000, "the model's date stays");
    assert_eq!(from[6], T0, "a fact keeps the episode time");
    assert_eq!(from[7], T0, "a later date is a plan");
    assert_eq!(v.dated_from_text, 3);
}

#[test]
fn v10_event_dating_can_be_switched_off() {
    let f = fx();
    let p = payload(
        vec![memory(json!({"text": "The user went hiking yesterday.", "kind": "event"}))],
        vec![],
    );
    let v = validate(
        &p,
        &Ctx {
            messages: &f.messages,
            built: &f.built,
            current: &f.current,
            occurred_at: T0,
            date_events: false,
        },
    )
    .unwrap();
    assert_eq!((v.memories[0].valid_from, v.dated_from_text), (T0, 0));
}

#[test]
fn v12_synonyms_of_registered_predicates_are_read_as_them() {
    let f = fx();
    let e = |n: &str| json!({"name": n, "kind": "person", "match": null, "aliases": []});
    let m = |p: &str, o: &str| {
        memory(json!({"text": format!("The user {p} {o}."), "subject": "User", "predicate": p, "object": o, "about": ["User", o]}))
    };
    let v = run(
        &f,
        &payload(
            vec![m("RESIDES_IN", "Seattle"), m("LIVED_IN", "Boston"), m("LIVES_IN", "Portland")],
            vec![e("User"), e("Seattle"), e("Boston"), e("Portland")],
        ),
    )
    .unwrap();
    let preds: Vec<&str> = v.memories.iter().filter_map(|m| m.triple.as_ref()).map(|t| t.1.as_str()).collect();
    assert_eq!(preds, ["LIVES_IN", "LIVED_IN", "LIVES_IN"]);
}

#[test]
fn claimed_source_supports_dates_and_refuses_unsupported_dates_or_citations() {
    let mut f = fx();
    f.built.source_digest = Some("claim".into());
    f.messages[0].text = "I completed the migration yesterday.".into();
    f.messages[1].text = "I tested the alerts two weeks ago.".into();
    f.messages[1].injected = true;
    let event = |text, evidence: u64, valid_from| {
        memory(json!({
            "kind": "event", "text": text, "evidence": [evidence], "valid_from": valid_from,
        }))
    };
    let v = run(
        &f,
        &payload(
            vec![
                event("The user completed the migration yesterday.", 0, "2024-01-01T00:00:00Z"),
                event("The user completed the migration on 2025-01-02.", 0, "2025-01-02T00:00:00Z"),
                event(
                    "The user completed the migration yesterday.",
                    4_294_967_296u64,
                    "2024-01-01T00:00:00Z",
                ),
                event("The user tested the alerts two weeks ago.", 1, "2024-01-01T00:00:00Z"),
            ],
            vec![],
        ),
    )
    .unwrap();
    let [accepted] = v.memories.as_slice() else { panic!("{v:?}") };
    assert_eq!(accepted.valid_from, (T0.div_euclid(86_400_000) - 1) * 86_400_000);
    assert_eq!(accepted.supporting_spans[0].text, f.messages[0].text);
    assert_eq!(v.rejected.len(), 3);
}
