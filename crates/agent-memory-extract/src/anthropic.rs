//! `AnthropicExtractor`: the Messages API over blocking HTTPS (Rust has no official SDK, so raw
//! HTTP), default model `claude-haiku-5-5`, structured output through `output_config.format`.
//! Headers and fields follow the API reference: `x-api-key`, `anthropic-version`, `content-type`.
//! The key comes from `ANTHROPIC_API_KEY`.

use std::time::Duration;

use serde_json::{json, Value};

use crate::http::Http;
use crate::{Error, Extractor, Request, Response, Usage};

pub const DEFAULT_MODEL: &str = "claude-haiku-5-5";
pub const DEFAULT_BASE: &str = "https://api.anthropic.com";
/// The API version of the current reference (curl/examples.md).
pub const API_VERSION: &str = "2026-10-21";

pub struct AnthropicExtractor {
    model: String,
    base: String,
    key: String,
    http: Http,
    max_tokens: u32,
    effort: String,
}

impl AnthropicExtractor {
    /// Reads `ANTHROPIC_API_KEY`; the model defaults to `claude-haiku-5-5`.
    pub fn from_env(model: Option<&str>) -> Result<Self, Error> {
        let key = std::env::var("ANTHROPIC_API_KEY").map_err(|_| Error::new("ANTHROPIC_API_KEY is not set", false))?;
        Ok(Self::new(model.unwrap_or(DEFAULT_MODEL), key, DEFAULT_BASE))
    }

    /// An extractor against another endpoint (tests use a local server).
    pub fn new(model: &str, key: String, base: &str) -> Self {
        Self {
            model: model.to_string(),
            base: base.trim_end_matches('/').to_string(),
            key,
            http: Http::new(Duration::from_secs(180)),
            max_tokens: 8_192,
            effort: "low".into(),
        }
    }

    /// Thinking depth: extraction is reading comprehension, so the default is `low`.
    pub fn with_effort(mut self, effort: &str) -> Self {
        self.effort = effort.to_string();
        self
    }

    fn body(&self, req: &Request) -> Result<Value, Error> {
        // The API takes no bounds on numbers, strings or arrays; the validator enforces them.
        let schema = crate::schema::for_provider(req.schema_json, crate::schema::ANTHROPIC_DROP)?;
        Ok(json!({
            "model": self.model,
            "max_tokens": self.max_tokens,
            "system": req.system,
            "messages": [{"role": "user", "content": req.input_json}],
            "output_config": {
                "effort": self.effort,
                "format": {"type": "json_schema", "schema": schema},
            },
        }))
    }
}

impl Extractor for AnthropicExtractor {
    fn id(&self) -> (String, String) {
        (self.model.clone(), format!("messages-{API_VERSION}"))
    }

    fn extract(&self, req: &Request) -> Result<Response, Error> {
        let body = self.body(req)?;
        let v = self.http.post_json(
            &format!("{}/v1/messages", self.base),
            &[("x-api-key", self.key.as_str()), ("anthropic-version", API_VERSION)],
            &body,
        )?;
        match v.get("stop_reason").and_then(Value::as_str) {
            Some("refusal") => return Err(Error::new("the model refused", false)),
            Some("max_tokens") => return Err(Error::new("the output was cut at the token limit", false)),
            _ => {}
        }
        // Structured output: the first text block holds the JSON.
        let payload = v
            .get("content")
            .and_then(Value::as_array)
            .and_then(|c| c.iter().find(|b| b.get("type").and_then(Value::as_str) == Some("text")))
            .and_then(|b| b.get("text").and_then(Value::as_str))
            .ok_or_else(|| Error::new("no text block in the response", true))?
            .to_string();
        let n = |p: &str| v.pointer(p).and_then(Value::as_u64).unwrap_or(0);
        Ok(Response {
            payload,
            model: v.get("model").and_then(Value::as_str).unwrap_or(&self.model).to_string(),
            version: format!("messages-{API_VERSION}"),
            usage: Usage {
                input_tokens: n("/usage/input_tokens"),
                output_tokens: n("/usage/output_tokens"),
            },
        })
    }
}
