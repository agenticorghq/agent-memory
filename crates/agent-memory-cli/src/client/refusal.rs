use agent_memory_proto::v1::{self, ErrorCode, ExitClass, Render, ResponseStatus};
use prost::Message;

use crate::json::quote;

#[derive(Message)]
struct Response {
    #[prost(message, optional, tag = "1")]
    meta: Option<v1::ResponseMeta>,
    #[prost(message, optional, tag = "2")]
    error: Option<v1::Error>,
}

/// Return a regular response envelope even though the call did not go out.
pub(super) fn result(mut error: v1::Error, render: Render) -> v1::Result {
    if error.code == ErrorCode::Unspecified as i32 {
        error.code = ErrorCode::Internal as i32;
    }
    let code = error.code().as_str_name().trim_start_matches("ERROR_CODE_").to_ascii_lowercase();
    let rendered = match render {
        Render::Json => json(&error, &code).into_bytes(),
        Render::Text => format!("error {code}: {}\n", error.message).into_bytes(),
        _ => Vec::new(),
    };
    let exit = if error.code == ErrorCode::AmbiguousAgent as i32 {
        ExitClass::Usage
    } else {
        ExitClass::Refused
    };
    let error_code = error.code;
    let response = Response {
        meta: Some(v1::ResponseMeta {
            status: ResponseStatus::Completed as i32,
            ..Default::default()
        }),
        error: Some(error),
    };
    v1::Result {
        response: response.encode_to_vec(),
        rendered,
        exit: exit as i32,
        code: error_code,
    }
}

fn json(error: &v1::Error, code: &str) -> String {
    let field = error.field.as_deref().map_or_else(|| "null".into(), quote);
    let retry = error.retry_after_ms.map_or_else(|| "null".into(), |ms| ms.to_string());
    let candidates: Vec<_> = error
        .candidates
        .iter()
        .map(|c| {
            format!(
                "{{\"ref\":{},\"name\":{},\"kind\":{},\"summary\":{}}}",
                quote(&c.r#ref),
                quote(&c.name),
                quote(&c.kind),
                quote(&c.summary)
            )
        })
        .collect();
    format!(
        concat!(
            "{{\"ok\":false,\"data\":null,\"meta\":{{\"status\":\"completed\"}},",
            "\"error\":{{\"code\":{},\"message\":{},\"hint\":{},\"field\":{},",
            "\"retry_after_ms\":{},\"candidates\":[{}]}}}}"
        ),
        quote(code),
        quote(&error.message),
        quote(&error.hint),
        field,
        retry,
        candidates.join(","),
    )
}
