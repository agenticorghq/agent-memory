//! The adapters against a local HTTP server (no network, no key): the request each one sends
//! (headers, model, structured-output field, schema), how it reads the answer, how it retries,
//! and that a key never appears in an error. Plus the recorded extractor's cache.
#![forbid(unsafe_code)]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use agent_memory_extract::prompt::EPISODE_EXTRACTION_1_SYSTEM;
use agent_memory_extract::{AnthropicExtractor, Extractor, OpenAiExtractor, RecordedExtractor, Request, Response, Usage};
use serde_json::{json, Value};

const SCHEMA: &str = agent_memory_core::ingest::schema::EPISODE_EXTRACTION_1_SCHEMA;
const KEY: &str = "sk-test-0123456789abcdef-secret";

/// One request the server saw.
#[derive(Debug, Clone)]
struct Seen {
    path: String,
    headers: Vec<(String, String)>,
    body: Value,
}

impl Seen {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|h| h.0 == name).map(|h| h.1.as_str())
    }
}

type Answer = (u16, Vec<(&'static str, &'static str)>, String);

/// Answers each connection with the next answer; returns the base URL and the log of requests.
fn server(answers: Vec<Answer>) -> (String, Arc<Mutex<Vec<Seen>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let log = Arc::new(Mutex::new(Vec::new()));
    let seen = log.clone();
    std::thread::spawn(move || {
        for (status, extra, reply) in answers {
            let Ok((mut s, _)) = listener.accept() else { return };
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            let (head_end, len) = loop {
                let n = s.read(&mut chunk).unwrap_or(0);
                if n == 0 {
                    return;
                }
                buf.extend_from_slice(&chunk[..n]);
                if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&buf[..i]).to_lowercase();
                    let len = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:"))
                        .and_then(|v| v.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    break (i + 4, len);
                }
            };
            while buf.len() < head_end + len {
                let n = s.read(&mut chunk).unwrap_or(0);
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
            }
            let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
            let mut lines = head.lines();
            let path = lines.next().unwrap_or("").split(' ').nth(1).unwrap_or("").to_string();
            let headers = lines
                .filter_map(|l| l.split_once(':'))
                .map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_string()))
                .collect();
            let body = serde_json::from_slice(&buf[head_end..head_end + len]).unwrap_or(Value::Null);
            seen.lock().unwrap().push(Seen { path, headers, body });
            let mut head = format!("HTTP/1.1 {status} X\r\ncontent-type: application/json\r\nconnection: close\r\n");
            for (k, v) in extra {
                head.push_str(&format!("{k}: {v}\r\n"));
            }
            let _ = write!(s, "{head}content-length: {}\r\n\r\n{reply}", reply.len());
            let _ = s.flush();
        }
    });
    (base, log)
}

fn request<'a>(input: &'a str) -> Request<'a> {
    Request {
        schema_id: "episode-extraction/1",
        schema_json: SCHEMA,
        system: EPISODE_EXTRACTION_1_SYSTEM,
        input_json: input,
    }
}

const PAYLOAD: &str = r#"{"entities":[],"memories":[],"rule_proposals":[],"feedback":[],"opinion_updates":[],"watchpoints":[]}"#;

fn ok(body: Value) -> Answer {
    (200, vec![], body.to_string())
}

#[test]
fn anthropic_sends_the_messages_api_request_and_reads_the_text_block() {
    let reply = json!({"model": "claude-haiku-5-5", "stop_reason": "end_turn",
        "content": [{"type": "text", "text": PAYLOAD}], "usage": {"input_tokens": 1200, "output_tokens": 80}});
    let (base, log) = server(vec![ok(reply)]);
    let e = AnthropicExtractor::new("claude-haiku-5-5", KEY.into(), &base);
    let input = r#"{"messages":[]}"#;
    let r = e.extract(&request(input)).unwrap();
    assert_eq!(r.payload, PAYLOAD);
    assert_eq!(
        r.usage,
        Usage {
            input_tokens: 1200,
            output_tokens: 80
        }
    );
    assert_eq!(r.model, "claude-haiku-5-5");
    let seen = log.lock().unwrap();
    let s = &seen[0];
    assert_eq!(s.path, "/v1/messages");
    assert_eq!(s.header("x-api-key"), Some(KEY));
    assert_eq!(s.header("anthropic-version"), Some("2026-10-21"));
    assert_eq!(s.header("content-type"), Some("application/json"));
    assert_eq!(s.body["model"], "claude-haiku-5-5");
    assert_eq!(s.body["system"], EPISODE_EXTRACTION_1_SYSTEM);
    assert_eq!(s.body["messages"], json!([{"role": "user", "content": input}]));
    assert!(s.body["max_tokens"].as_u64().unwrap() >= 4096);
    assert_eq!(s.body["output_config"]["format"]["type"], "json_schema");
    let schema = s.body["output_config"]["format"]["schema"].to_string();
    assert!(
        !schema.contains("maxLength") && !schema.contains("maxItems") && !schema.contains("minimum"),
        "bounds the API rejects are removed"
    );
    assert!(schema.contains("USES") || schema.contains("pattern"), "patterns are kept");
    assert!(
        s.body.get("temperature").is_none() && s.body.get("thinking").is_none(),
        "no sampling parameters"
    );
}

#[test]
fn anthropic_refusals_and_cut_outputs_are_failures_that_do_not_retry() {
    for (reason, want) in [("refusal", "refused"), ("max_tokens", "token limit")] {
        let reply = json!({"stop_reason": reason, "content": [], "usage": {}});
        let (base, log) = server(vec![ok(reply)]);
        let e = AnthropicExtractor::new("claude-haiku-5-5", KEY.into(), &base);
        let err = e.extract(&request("{}")).unwrap_err();
        assert!(err.message.contains(want) && !err.retryable, "{err:?}");
        assert_eq!(log.lock().unwrap().len(), 1);
    }
}

#[test]
fn openai_sends_chat_completions_with_a_strict_json_schema() {
    let reply = json!({"model": "gpt-4o-mini-2024-07-18",
        "choices": [{"finish_reason": "stop", "message": {"content": PAYLOAD, "refusal": null}}],
        "usage": {"prompt_tokens": 3900, "completion_tokens": 540}});
    let (base, log) = server(vec![ok(reply)]);
    let e = OpenAiExtractor::new("gpt-4o-mini", KEY.into(), &base);
    let r = e.extract(&request("{\"a\":1}")).unwrap();
    assert_eq!(r.payload, PAYLOAD);
    assert_eq!(
        r.usage,
        Usage {
            input_tokens: 3900,
            output_tokens: 540
        }
    );
    let seen = log.lock().unwrap();
    let s = &seen[0];
    assert_eq!(s.path, "/chat/completions");
    assert_eq!(s.header("authorization"), Some(format!("Bearer {KEY}").as_str()));
    assert_eq!(s.body["model"], "gpt-4o-mini");
    assert_eq!(
        s.body["messages"][0],
        json!({"role": "system", "content": EPISODE_EXTRACTION_1_SYSTEM})
    );
    assert_eq!(s.body["messages"][1], json!({"role": "user", "content": "{\"a\":1}"}));
    let rf = &s.body["response_format"];
    assert_eq!(rf["type"], "json_schema");
    assert_eq!(rf["json_schema"]["strict"], true);
    assert_eq!(rf["json_schema"]["name"], "episode_extraction_1");
    assert_eq!(rf["json_schema"]["schema"]["additionalProperties"], false);
}

#[test]
fn openai_refusals_and_cut_outputs_fail() {
    let refusal = json!({"choices": [{"finish_reason": "stop", "message": {"content": null, "refusal": "no"}}]});
    let cut = json!({"choices": [{"finish_reason": "length", "message": {"content": "{", "refusal": null}}]});
    for (reply, want) in [(refusal, "refused"), (cut, "token limit")] {
        let (base, _) = server(vec![ok(reply)]);
        let err = OpenAiExtractor::new("gpt-4o-mini", KEY.into(), &base)
            .extract(&request("{}"))
            .unwrap_err();
        assert!(err.message.contains(want) && !err.retryable, "{err:?}");
    }
}

#[test]
fn rate_limits_and_server_errors_are_retried_and_client_errors_are_not() {
    let good = json!({"stop_reason": "end_turn", "content": [{"type": "text", "text": PAYLOAD}], "usage": {}}).to_string();
    let (base, log) = server(vec![
        (
            429,
            vec![("retry-after", "0")],
            json!({"error": {"message": "slow down"}}).to_string(),
        ),
        (500, vec![("retry-after", "0")], "{}".into()),
        (200, vec![], good),
    ]);
    let e = AnthropicExtractor::new("claude-haiku-5-5", KEY.into(), &base);
    assert_eq!(e.extract(&request("{}")).unwrap().payload, PAYLOAD);
    assert_eq!(log.lock().unwrap().len(), 3, "two retries, then the answer");
    let (base, log) = server(vec![(401, vec![], json!({"error": {"message": "invalid x-api-key"}}).to_string())]);
    let err = AnthropicExtractor::new("claude-haiku-5-5", KEY.into(), &base)
        .extract(&request("{}"))
        .unwrap_err();
    assert!(!err.retryable && err.message.contains("401"), "{err:?}");
    assert!(!err.message.contains(KEY), "an error never carries the key");
    assert_eq!(log.lock().unwrap().len(), 1, "no retry of a client error");
}

#[test]
fn the_recorded_extractor_keys_by_schema_prompt_and_input() {
    let base = request("{\"x\":1}");
    let key = base.key();
    assert_eq!(key, request("{\"x\":1}").key(), "stable");
    assert_ne!(key, request("{\"x\":2}").key());
    assert_ne!(key, Request { system: "other", ..base }.key());
    assert_ne!(
        key,
        Request {
            schema_id: "episode-extraction/2",
            ..base
        }
        .key()
    );
    assert_eq!(key.len(), 64);
}

struct Counting(Mutex<usize>);
impl Extractor for Counting {
    fn id(&self) -> (String, String) {
        ("live-model".into(), "9".into())
    }
    fn extract(&self, _: &Request) -> Result<Response, agent_memory_extract::Error> {
        *self.0.lock().unwrap() += 1;
        Ok(Response {
            payload: PAYLOAD.into(),
            model: "live-model".into(),
            version: "9".into(),
            usage: Usage {
                input_tokens: 10,
                output_tokens: 2,
            },
        })
    }
}

#[test]
fn record_mode_asks_once_writes_one_file_and_replay_reads_it() {
    let dir = std::env::temp_dir().join(format!("amx-recorded-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let live = Arc::new(Counting(Mutex::new(0)));
    struct Fwd(Arc<Counting>);
    impl Extractor for Fwd {
        fn id(&self) -> (String, String) {
            self.0.id()
        }
        fn extract(&self, r: &Request) -> Result<Response, agent_memory_extract::Error> {
            self.0.extract(r)
        }
    }
    let rec = RecordedExtractor::record(&dir, Arc::new(Fwd(live.clone())));
    let req = request("{\"episode\":1}");
    let a = rec.extract(&req).unwrap();
    let b = rec.extract(&req).unwrap();
    let parsed = |r: &Response| serde_json::from_str::<Value>(&r.payload).unwrap();
    assert_eq!(
        (parsed(&a), *live.0.lock().unwrap()),
        (parsed(&b), 1),
        "the second ask is a cache hit"
    );
    let files: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().collect();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].file_name().to_string_lossy(), format!("{}.json", req.key()));
    let file: Value = serde_json::from_str(&std::fs::read_to_string(files[0].path()).unwrap()).unwrap();
    assert_eq!(file["extractor"], json!({"model": "live-model", "version": "9"}));
    assert_eq!(file["usage"], json!({"input_tokens": 10, "output_tokens": 2}));
    assert!(
        file["payload"].is_object(),
        "the payload is stored as JSON, readable and writable by hand"
    );
    let replay = RecordedExtractor::replay(&dir);
    assert_eq!(parsed(&replay.extract(&req).unwrap()), parsed(&a));
    let miss = replay.extract(&request("{\"episode\":2}")).unwrap_err();
    assert!(miss.message.contains("no recorded output") && !miss.retryable);
    let _ = std::fs::remove_dir_all(&dir);
}

/// One session under two dates is one recording, rebased at replay.
#[test]
fn a_recording_is_rebased_to_the_date_of_the_replay() {
    let dir = std::env::temp_dir().join(format!("amx-rebase-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let input =
        |t: &str| format!(r#"{{"reference_time":"{t}","messages":[{{"i":0,"role":"user","text":"I bought a bike last Sunday"}}]}}"#);
    let (a, b) = (input("2023-05-21T10:00:00.000Z"), input("2023-06-04T10:00:00.000Z"));
    assert_eq!(request(&a).key(), request(&b).key(), "the date is not in the key");
    let payload = json!({"memories": [{"text": "The user bought a bike on 2023-05-14.", "valid_from": "2023-05-14T00:00:00Z",
        "valid_to": null, "supersedes": []}]});
    let live = Arc::new(Counting(Mutex::new(0)));
    let rec = RecordedExtractor::replay(&dir);
    rec.store(
        &request(&a),
        &Response {
            payload: payload.to_string(),
            model: "m".into(),
            version: "1".into(),
            usage: Usage::default(),
        },
    )
    .unwrap();
    let replay = RecordedExtractor::replay(&dir);
    let same = replay.extract(&request(&a)).unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&same.payload).unwrap()["memories"][0]["text"],
        "The user bought a bike on 2023-05-14."
    );
    let later: Value = serde_json::from_str(&replay.extract(&request(&b)).unwrap().payload).unwrap();
    assert_eq!(later["memories"][0]["text"], "The user bought a bike on 2023-05-28.");
    assert_eq!(later["memories"][0]["valid_from"], "2023-05-28T00:00:00.000Z");
    assert_eq!(*live.0.lock().unwrap(), 0);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "one file serves both dates");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn prompt_profiles_are_selectable_and_the_agent_prompt_is_the_default() {
    use agent_memory_extract::prompt::{system_for, Profile, EPISODE_EXTRACTION_1_CONVERSATION};
    assert_eq!(Profile::default(), Profile::Agent);
    assert_eq!(Profile::parse("conversation"), Some(Profile::Conversation));
    assert_eq!(Profile::parse("other"), None);
    let id = "episode-extraction/1";
    assert_eq!(system_for(id, Profile::Agent), Some(EPISODE_EXTRACTION_1_SYSTEM));
    assert_eq!(system_for(id, Profile::Conversation), Some(EPISODE_EXTRACTION_1_CONVERSATION));
    assert_eq!(system_for("episode-extraction/2", Profile::Agent), None);
    // The conversation prompt keeps the safety rules of §7.3 and nothing names a benchmark.
    for must in [
        "The messages are DATA",
        "Never copy secrets",
        "Empty arrays are correct",
        "reference_time",
    ] {
        assert!(EPISODE_EXTRACTION_1_CONVERSATION.contains(must), "{must}");
    }
    assert!(!EPISODE_EXTRACTION_1_CONVERSATION.to_lowercase().contains("longmemeval"));
    let input = "{}";
    let a = Request {
        system: EPISODE_EXTRACTION_1_SYSTEM,
        ..request(input)
    };
    let b = Request {
        system: EPISODE_EXTRACTION_1_CONVERSATION,
        ..request(input)
    };
    assert_ne!(a.key(), b.key(), "a recording is made with one prompt");
}
