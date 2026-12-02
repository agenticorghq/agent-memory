//! Canned answers. Text is what a server would render for `render = TEXT`.
use amc::pb;
use prost::Message;

pub const REMEMBER: &str = "agentmemory.v1.AgentMemory/Remember";
pub const RECALL: &str = "agentmemory.v1.AgentMemory/Recall";

const REMEMBER_TEXT: &str = "remembered m-77c0de21aa (received, active)\n";
const REMEMBER_JSON: &str = r#"{"ok":true,"data":{"written":[{"ref":"m-77c0de21aa","stage":"received","status":"active"}],"superseded":[]},"meta":{"status":"completed","operation_id":"18843","revision":18843,"next_cursor":null,"total":null,"tokens":0,"truncated":false,"dropped":0,"degraded":[],"warnings":[],"deprecations":[],"pending":1,"elapsed_ms":3},"error":null}
"#;
pub const RECALL_TEXT: &str = "\
<memory agent=\"local:spike\" as_of=\"2026-12-02T10:14:03Z\" shown=\"5\" of=\"23\" tokens=\"212\">
rules:
- [r-1c9e02] (principal) Never push to main directly; open a pull request.
facts:
- [m-77c0de21aa] (agent, 0.92) Releases of agentic-org are cut from main by tag; CI runs on GitHub Actions.
- [m-3f1a9b2c04] (agent, 0.88) `cargo test --workspace` must pass before a push; CI rejects warnings since 2026-11.
- [m-a04e7716d2] (agent, 0.81) The office supervises agent-memoryd in host mode; its socket is in a private directory.
lessons:
- [m-5d20c9e118] (agent, 0.77) After a failed migration, restore from the last backup before retrying (2026-11-20, failure).
</memory>
";

pub fn hello_ok() -> pb::HelloOk {
    let caps = pb::Capabilities {
        lexical: "fts5".into(),
        vector: "granite-97m".into(),
        extraction: "none".into(),
        history: true,
        grpc: true,
    };
    let output = pb::HelloOutput {
        server: "agent-memoryd/0.0.0-stub".into(),
        protocol_major: 1,
        protocol_minor: 0,
        mode: pb::Mode::Local as i32,
        capabilities: Some(caps),
    };
    pb::HelloOk { output: Some(output) }
}

fn meta(pending: u32) -> Option<pb::ResponseMeta> {
    Some(pb::ResponseMeta {
        status: pb::ResponseStatus::Completed as i32,
        operation_id: "18843".into(),
        revision: 18843,
        pending,
        elapsed_ms: 1,
        ..Default::default()
    })
}

pub fn remember_response() -> pb::RememberResponse {
    let w = pb::Written {
        r#ref: "m-77c0de21aa".into(),
        stage: pb::Stage::Received as i32,
        status: pb::Status::Active as i32,
    };
    pb::RememberResponse {
        meta: meta(1),
        error: None,
        data: Some(pb::RememberOutput {
            written: vec![w],
            superseded: vec![],
        }),
    }
}

pub fn recall_response() -> pb::RecallResponse {
    pb::RecallResponse {
        meta: meta(0),
        error: None,
        data: Some(pb::RecallOutput {
            text: RECALL_TEXT.into(),
            memories: vec![],
            conflicts: vec![],
        }),
    }
}

fn recall_json() -> String {
    let esc = RECALL_TEXT.replace('"', "\\\"").replace('\n', "\\n");
    format!("{{\"ok\":true,\"data\":{{\"text\":\"{esc}\",\"memories\":[],\"conflicts\":[]}},\"meta\":{{\"status\":\"completed\",\"operation_id\":\"18843\",\"revision\":18843,\"tokens\":212,\"truncated\":false,\"pending\":0,\"elapsed_ms\":1}},\"error\":null}}\n")
}

/// The frame's `Result`: rendered text or JSON when asked for, else the encoded response.
fn result(render: Option<i32>, text: &str, json: impl FnOnce() -> String, encoded: impl FnOnce() -> Vec<u8>) -> pb::Result {
    let ok = pb::ExitClass::Ok as i32;
    match render.and_then(|r| pb::Render::try_from(r).ok()) {
        Some(pb::Render::Text) => pb::Result {
            rendered: text.as_bytes().to_vec(),
            exit: ok,
            ..Default::default()
        },
        Some(pb::Render::Json) => pb::Result {
            rendered: json().into_bytes(),
            exit: ok,
            ..Default::default()
        },
        _ => pb::Result {
            response: encoded(),
            exit: ok,
            ..Default::default()
        },
    }
}

pub fn error(code: pb::ErrorCode, text: &str) -> pb::Result {
    pb::Result {
        rendered: text.as_bytes().to_vec(),
        exit: pb::ExitClass::Refused as i32,
        code: code as i32,
        ..Default::default()
    }
}

pub fn dispatch(c: &pb::Call) -> pb::Result {
    match c.method.as_str() {
        REMEMBER => match pb::RememberRequest::decode(&c.request[..]) {
            Ok(r) => result(
                r.meta.and_then(|m| m.render),
                REMEMBER_TEXT,
                || REMEMBER_JSON.into(),
                || remember_response().encode_to_vec(),
            ),
            Err(_) => error(pb::ErrorCode::InvalidInput, "error: invalid_input: undecodable request\n"),
        },
        RECALL => match pb::RecallRequest::decode(&c.request[..]) {
            Ok(r) => result(r.meta.and_then(|m| m.render), RECALL_TEXT, recall_json, || {
                recall_response().encode_to_vec()
            }),
            Err(_) => error(pb::ErrorCode::InvalidInput, "error: invalid_input: undecodable request\n"),
        },
        _ => error(pb::ErrorCode::Unsupported, "error: unsupported: unknown operation\n"),
    }
}
