//! AMP-JSON golden files and rules (interfaces §3.3, I-2, I-3): field names and order, enum
//! spelling, nulls, empty lists and maps, 64-bit numbers, timestamps, round trips with protobuf,
//! and strict input. Set `UPDATE_GOLDENS=1` to rewrite the golden files after a reviewed change.
#![cfg(feature = "json")]
#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use agent_memory_proto::json::{self, from_json, from_str, to_json, Json};
use agent_memory_proto::time::ms_timestamp;
use agent_memory_proto::v1::*;
use prost::Message;
use serde_json::json;

fn golden(name: &str, actual: &str) {
    let path = format!("{}/tests/golden/{name}.json", env!("CARGO_MANIFEST_DIR"));
    if std::env::var_os("UPDATE_GOLDENS").is_some() {
        std::fs::write(&path, actual).unwrap();
    }
    let expected = std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("missing golden {path}"));
    assert_eq!(actual, expected, "golden {name} differs");
}

fn sample_memory() -> Memory {
    Memory {
        id: "0193b2d4-11aa-7000-8000-5d1e0f2a3b00".into(),
        r#ref: "m-5d1e0f2a3b".into(),
        kind: MemoryKind::Lesson as i32,
        class: MemoryClass::Procedural as i32,
        authority: Authority::Heuristic as i32,
        trust: Trust::Agent as i32,
        status: Status::Active as i32,
        retired_reason: None,
        stage: Stage::Received as i32,
        tier: Tier::Hot as i32,
        sensitivity: Sensitivity::Normal as i32,
        text: "Billing tests fail on macOS".into(),
        detail: None,
        triple: Some(Triple {
            subject: "Billing_Service".into(),
            predicate: "RUNS_ON".into(),
            object: "macOS".into(),
        }),
        confidence: 0.75,
        valid_from: Some(ms_timestamp(1_772_355_600_000)),
        valid_to: None,
        recorded_at: Some(ms_timestamp(1_772_355_600_123)),
        appraisal: None,
        activation: 0.0,
        tags: vec!["fx:flaky".into()],
        created_by: "dev_test".into(),
        ..Default::default()
    }
}

#[test]
fn memory_golden_names_order_enums_nulls_times() {
    let j = to_json(&sample_memory());
    let text = j.to_pretty();
    golden("memory", &text);
    // Rule 1 and 3: proto names, declaration order, every field.
    let Json::Object(fields) = &j else { panic!() };
    let names: Vec<&str> = fields.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(&names[..4], ["id", "ref", "kind", "class"]);
    assert_eq!(names.len(), 35, "every declared field of Memory is printed");
    // Rule 2: lower case, no prefix; UNSPECIFIED never printed.
    assert_eq!(j.get("trust"), Some(&Json::String("agent".into())));
    assert_eq!(j.get("polarity"), Some(&Json::Null));
    assert_eq!(j.get("retired_reason"), Some(&Json::Null));
    // Rule 3: unset optional → null, empty repeated → [].
    assert_eq!(j.get("detail"), Some(&Json::Null));
    assert_eq!(j.get("mentions"), Some(&Json::Array(vec![])));
    // Rule 5: RFC 3339 UTC with milliseconds.
    assert_eq!(j.get("recorded_at"), Some(&Json::String("2026-03-01T09:00:00.123Z".into())));
}

#[test]
fn response_envelope_golden_and_64_bit_numbers() {
    let resp = RememberResponse {
        meta: Some(ResponseMeta {
            status: ResponseStatus::Completed as i32,
            operation_id: "18843".into(),
            revision: 9_007_199_254_740_991,
            pending: 1,
            ..Default::default()
        }),
        error: None,
        data: Some(RememberOutput {
            written: vec![Written {
                r#ref: "m-77c0de21aa".into(),
                stage: Stage::Received as i32,
                status: Status::Active as i32,
            }],
            superseded: vec![],
        }),
    };
    let j = to_json(&resp);
    golden("remember_response", &j.to_pretty());
    let meta = j.get("meta").unwrap();
    // Rule 4: 64-bit integers are JSON numbers.
    assert_eq!(meta.get("revision"), Some(&Json::Number("9007199254740991".into())));
    assert_eq!(meta.get("next_cursor"), Some(&Json::Null));
    assert_eq!(meta.get("degraded"), Some(&Json::Array(vec![])));
    assert_eq!(j.get("error"), Some(&Json::Null));
}

#[test]
fn error_envelope_golden() {
    let resp = AboutResponse {
        meta: Some(ResponseMeta {
            status: ResponseStatus::Completed as i32,
            operation_id: "18850".into(),
            ..Default::default()
        }),
        error: Some(Error {
            code: ErrorCode::Ambiguous as i32,
            message: "2 entities match \"Alice\"".into(),
            hint: "agent-memory about n-4c1d9e0a7b".into(),
            field: Some("entity".into()),
            retry_after_ms: None,
            candidates: vec![Candidate {
                r#ref: "n-4c1d9e0a7b".into(),
                name: "Alice_Martin".into(),
                kind: "person".into(),
                summary: "tech lead".into(),
            }],
        }),
        data: None,
    };
    let j = to_json(&resp);
    golden("error_response", &j.to_pretty());
    assert_eq!(j.get("data"), Some(&Json::Null));
    assert_eq!(j.get("error").unwrap().get("code"), Some(&Json::String("ambiguous".into())));
}

#[test]
fn maps_and_oneofs_print_every_member() {
    let mut kinds = BTreeMap::new();
    kinds.insert("Priya_Nair".to_string(), "person".to_string());
    let input = RememberInput {
        text: "Priya_Nair maintains the guide.".into(),
        entity_kinds: kinds,
        ..Default::default()
    };
    let j = to_json(&input);
    golden("remember_input", &j.to_pretty());
    assert_eq!(
        j.get("entity_kinds").unwrap().get("Priya_Nair"),
        Some(&Json::String("person".into()))
    );
    let empty = to_json(&AgentCreateInput::default());
    assert_eq!(empty.get("settings"), Some(&Json::Object(vec![])), "an empty map prints {{}}");

    let forget = ForgetInput {
        target: Some(forget_input::Target::AgentWide(true)),
        purge: false,
        reason: "x".into(),
    };
    let j = to_json(&forget);
    assert_eq!(
        j.to_compact(),
        r#"{"refs":null,"subject":null,"person":null,"source":null,"agent_wide":true,"purge":false,"reason":"x"}"#
    );
}

#[test]
fn round_trips_with_protobuf() {
    let m = sample_memory();
    let back: Memory = from_json(&to_json(&m).to_value()).unwrap();
    assert_eq!(back, m);
    let req = RecallRequest {
        meta: Some(RequestMeta {
            agent: "agt_a".into(),
            render: Some(Render::Text as i32),
            act_as: Some(ActAs::Agent as i32),
            ..Default::default()
        }),
        input: Some(RecallInput {
            query: Some("q".into()),
            k: Some(20),
            kinds: vec![MemoryKind::Fact as i32, MemoryKind::Event as i32],
            include: Some(RecallInclude {
                memories: Some(false),
                ..Default::default()
            }),
            ..Default::default()
        }),
    };
    let j = to_json(&req);
    assert_eq!(j.get("input").unwrap().get("kinds").unwrap().to_compact(), r#"["fact","event"]"#);
    let back: RecallRequest = from_json(&j.to_value()).unwrap();
    assert_eq!(back, req);
    let bytes = EnrollPollInput {
        enrollment_id: "e".into(),
        signature: vec![0, 1, 2, 250],
    };
    let j = to_json(&bytes);
    assert_eq!(j.get("signature"), Some(&Json::String("AAEC+g==".into())));
    assert_eq!(from_json::<EnrollPollInput>(&j.to_value()).unwrap(), bytes);
}

#[test]
fn inputs_accept_rfc3339_with_offsets_and_unix_ms() {
    let a: RememberInput = from_str(r#"{"text":"12345678","valid_from":"2026-03-01T10:00:00+01:00"}"#).unwrap();
    let b: RememberInput = from_str(r#"{"text":"12345678","valid_from":1772355600000}"#).unwrap();
    assert_eq!(a.valid_from, b.valid_from);
    assert_eq!(
        to_json(&a).get("valid_from"),
        Some(&Json::String("2026-03-01T09:00:00.000Z".into()))
    );
    let null_is_absent: RememberInput = from_str(r#"{"text":"12345678","kind":null}"#).unwrap();
    assert_eq!(null_is_absent.kind, None);
}

fn refused<M: prost::Message + prost::Name + Default + std::fmt::Debug>(v: serde_json::Value) -> json::JsonError {
    from_json::<M>(&v).expect_err("must be refused")
}

#[test]
fn unknown_fields_are_refused_with_their_path() {
    let e = refused::<RememberRequest>(json!({"input": {"text": "12345678", "wait_ms": 5}}));
    assert_eq!(e.field.as_deref(), Some("input.wait_ms"));
    let e = refused::<RememberRequest>(json!({"input": {"text": "12345678", "triple": {"subject": "a", "verb": "b"}}}));
    assert_eq!(e.field.as_deref(), Some("input.triple.verb"));
    let e = refused::<RememberRequest>(json!({"meta": {"agent": "a", "wait_until": "linked"}}));
    assert_eq!(e.field.as_deref(), Some("meta.wait_until"));
    let e = refused::<RememberInput>(json!({"text": "12345678", "validFrom": "2026-03-01T09:00:00Z"}));
    assert_eq!(e.field.as_deref(), Some("validFrom"), "lowerCamelCase names are not accepted");
}

#[test]
fn unspecified_and_unknown_enum_words_are_refused() {
    for word in ["unspecified", "TRUST_AGENT", "Agent", "boss"] {
        let e = refused::<RememberRequest>(json!({"meta": {"content_trust": word}}));
        assert_eq!(e.field.as_deref(), Some("meta.content_trust"), "{word}");
    }
    let e = refused::<RememberInput>(json!({"text": "12345678", "kind": "unspecified"}));
    assert_eq!(e.field.as_deref(), Some("kind"));
    let e = refused::<RecallInput>(json!({"kinds": ["fact", "memory_kind_event"]}));
    assert_eq!(e.field.as_deref(), Some("kinds[1]"));
}

#[test]
fn wrong_json_types_and_ranges_are_refused() {
    let cases = [
        (json!({"k": "20"}), "k"),
        (json!({"k": 2.5}), "k"),
        (json!({"k": -1}), "k"),
        (json!({"k": 4294967296u64}), "k"),
        (json!({"query": 5}), "query"),
        (json!({"deep": "yes"}), "deep"),
        (json!({"about": "Alice"}), "about"),
        (json!({"about": [null]}), "about[0]"),
        (json!({"as_of": "yesterday"}), "as_of"),
        (json!({"include": []}), "include"),
    ];
    for (v, field) in cases {
        let e = refused::<RecallInput>(v.clone());
        assert_eq!(e.field.as_deref(), Some(field), "{v}");
    }
    let e = refused::<ForgetInput>(json!({"subject": "a", "agent_wide": true}));
    assert_eq!(
        e.field.as_deref(),
        Some("subject"),
        "two members of one oneof: the later key is named"
    );
    let e = refused::<RecallInput>(json!([1]));
    assert_eq!(e.field, None);
}

#[test]
fn interface_examples_decode() {
    // interfaces §3.2 and §8.1: the response and request examples decode into their messages.
    let resp = json!({ "ok": true,
        "data": { "written": [ { "ref": "m-77c0de21aa", "stage": "received", "status": "active" } ], "superseded": [] },
        "meta": { "status": "completed", "operation_id": "18843", "revision": 18843, "next_cursor": null,
                  "total": null, "tokens": 0, "truncated": false, "dropped": 0, "degraded": [], "warnings": [],
                  "deprecations": [], "pending": 1, "elapsed_ms": 3 },
        "error": null });
    let mut obj = resp.as_object().unwrap().clone();
    obj.remove("ok"); // synthesized as error == null (§3.2), not a field of XResponse
    let r: RememberResponse = from_json(&serde_json::Value::Object(obj)).unwrap();
    assert_eq!(r.meta.unwrap().revision, 18843);
    let req: RememberRequest = from_json(
        &json!({ "input": { "text": "Billing tests fail on macOS because the rounding mode differs from Linux",
        "kind": "lesson", "about": ["Billing_Service", "macOS"], "outcome": "failure" } }),
    )
    .unwrap();
    assert_eq!(req.input.unwrap().outcome, Some(Outcome::Failure as i32));
}

#[test]
fn encoding_rejects_nothing_prost_writes() {
    // Every message of the descriptor encodes from its default value.
    let ix = agent_memory_proto::descriptor::index();
    for name in ix.messages.keys().filter(|n| n.starts_with("agentmemory.v1.")) {
        let j = json::encode(name, &[]).unwrap();
        let back = json::decode(name, &j.to_value()).unwrap();
        assert!(Memory::decode(&[][..]).is_ok());
        let _ = back;
    }
}
