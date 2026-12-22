//! Generic envelopes: every `XRequest` is `{meta = 1, input = 2}` and every `XResponse` is
//! `{meta = 1, error = 2, data = 3}` (interfaces §2.2), so the dispatcher decodes and encodes them
//! without knowing `X`; handlers decode their own `XInput` and encode their `XOutput`.

use agent_memory_proto::catalogue::MethodSpec;
use agent_memory_proto::v1::{Error as WireError, ErrorCode, ExitClass, RequestMeta, ResponseMeta};
use prost::Message;

/// Any `XRequest`, with the input left encoded.
#[derive(Clone, PartialEq, Message)]
pub struct RawRequest {
    #[prost(message, optional, tag = "1")]
    pub meta: Option<RequestMeta>,
    #[prost(bytes = "vec", optional, tag = "2")]
    pub input: Option<Vec<u8>>,
}

/// Any `XResponse`, with the data already encoded.
#[derive(Clone, PartialEq, Message)]
pub struct RawResponse {
    #[prost(message, optional, tag = "1")]
    pub meta: Option<ResponseMeta>,
    #[prost(message, optional, tag = "2")]
    pub error: Option<WireError>,
    #[prost(bytes = "vec", optional, tag = "3")]
    pub data: Option<Vec<u8>>,
}

/// The outcome of one call: exactly one per call (I-18).
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    /// The method, when known.
    pub method: Option<&'static MethodSpec>,
    /// The encoded `XResponse`.
    pub response: Vec<u8>,
    /// `None` on success.
    pub code: Option<ErrorCode>,
    pub exit: ExitClass,
    /// `data.text` (render `text`) or AMP-JSON (render `json`), as the frame's `rendered`.
    pub rendered: Option<String>,
    /// The agent store the call was authorized for and found (never a name the caller merely
    /// sent): the server queues pipeline work for it and for no other.
    pub agent: Option<String>,
    /// Why Recall abstained: for the operator, never on the wire (see `recall::abstain`).
    pub abstain_reason: Option<&'static str>,
}

impl Reply {
    pub fn ok(&self) -> bool {
        self.code.is_none()
    }

    /// The response decoded generically.
    pub fn raw(&self) -> RawResponse {
        RawResponse::decode(self.response.as_slice()).unwrap_or_default()
    }

    /// AMP-JSON of the response: `{ok, data, meta, error}` in that order (interfaces §3.2).
    #[cfg(feature = "json")]
    pub fn to_amp_json(&self) -> agent_memory_proto::json::Json {
        use agent_memory_proto::json::{self, Json};
        let name = self.method.map(|m| m.response).filter(|r| r.ends_with("Response"));
        let body = name.and_then(|n| json::encode(n, &self.response).ok());
        let (data, meta, error) = match &body {
            Some(b) => (b.get("data").cloned(), b.get("meta").cloned(), b.get("error").cloned()),
            None => {
                let raw = self.raw();
                let meta = raw.meta.map(|m| json::to_json(&m));
                let error = raw.error.map(|e| json::to_json(&e));
                (None, meta, error)
            }
        };
        Json::Object(vec![
            ("ok".into(), Json::Bool(self.ok())),
            ("data".into(), data.unwrap_or(Json::Null)),
            ("meta".into(), meta.unwrap_or(Json::Null)),
            ("error".into(), error.unwrap_or(Json::Null)),
        ])
    }
}

/// Builds a reply.
pub fn build(
    method: Option<&'static MethodSpec>,
    meta: ResponseMeta,
    error: Option<WireError>,
    data: Option<Vec<u8>>,
    rendered: Option<String>,
) -> Reply {
    let code = error.as_ref().and_then(|e| ErrorCode::try_from(e.code).ok());
    let exit = crate::error::exit_class(code);
    let response = RawResponse {
        meta: Some(meta),
        error,
        data,
    }
    .encode_to_vec();
    Reply {
        method,
        response,
        code,
        exit,
        rendered,
        agent: None,
        abstain_reason: None,
    }
}
