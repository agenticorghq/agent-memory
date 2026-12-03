//! `OpenAiExtractor`: Chat Completions with JSON-schema structured output (strict). The model is
//! configurable (default `gpt-4o-mini`); the key comes from `OPENAI_API_KEY`.

use std::time::Duration;

use serde_json::{json, Value};

use crate::http::Http;
use crate::{Error, Extractor, Request, Response, Usage};

pub const DEFAULT_MODEL: &str = "gpt-4o-mini";
pub const DEFAULT_BASE: &str = "https://api.openai.com/v1";

pub struct OpenAiExtractor {
    model: String,
    base: String,
    key: String,
    http: Http,
    max_tokens: u32,
}

impl OpenAiExtractor {
    /// Reads `OPENAI_API_KEY`; the model defaults to `gpt-4o-mini`.
    pub fn from_env(model: Option<&str>) -> Result<Self, Error> {
        let key = std::env::var("OPENAI_API_KEY").map_err(|_| Error::new("OPENAI_API_KEY is not set", false))?;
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
        }
    }

    fn body(&self, req: &Request) -> Result<Value, Error> {
        // Strict mode takes the schema whole (probed against the live API); the engine's validator
        // checks every bound again at submit.
        let schema = crate::schema::for_provider(req.schema_json, crate::schema::OPENAI_DROP)?;
        Ok(json!({
            "model": self.model,
            "messages": [
                {"role": "system", "content": req.system},
                {"role": "user", "content": req.input_json},
            ],
            "response_format": {
                "type": "json_schema",
                "json_schema": {"name": req.schema_id.replace(['/', '-'], "_"), "strict": true, "schema": schema},
            },
            "temperature": 0,
            "max_completion_tokens": self.max_tokens,
        }))
    }
}

impl Extractor for OpenAiExtractor {
    fn id(&self) -> (String, String) {
        (self.model.clone(), "chat-completions".into())
    }

    fn extract(&self, req: &Request) -> Result<Response, Error> {
        let body = self.body(req)?;
        let auth = format!("Bearer {}", self.key);
        let v = self.http.post_json(
            &format!("{}/chat/completions", self.base),
            &[("authorization", auth.as_str())],
            &body,
        )?;
        let choice = v
            .pointer("/choices/0")
            .ok_or_else(|| Error::new("no choice in the response", true))?;
        if choice.pointer("/message/refusal").is_some_and(|r| !r.is_null()) {
            return Err(Error::new("the model refused", false));
        }
        if choice.get("finish_reason").and_then(Value::as_str) == Some("length") {
            return Err(Error::new("the output was cut at the token limit", false));
        }
        let payload = choice
            .pointer("/message/content")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::new("no content in the response", true))?
            .to_string();
        let n = |p: &str| v.pointer(p).and_then(Value::as_u64).unwrap_or(0);
        Ok(Response {
            payload,
            model: v.get("model").and_then(Value::as_str).unwrap_or(&self.model).to_string(),
            version: "chat-completions".into(),
            usage: Usage {
                input_tokens: n("/usage/prompt_tokens"),
                output_tokens: n("/usage/completion_tokens"),
            },
        })
    }
}
