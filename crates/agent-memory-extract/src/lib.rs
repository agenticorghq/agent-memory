//! Extraction workers (improvement cycle I2; ingestion §7.1). The engine never calls a model:
//! a worker claims `episode-extraction/1` jobs through the engine's worker operations, asks an
//! [`Extractor`] for the structured output, and submits it to the validator.
//!
//! Extractors: [`RecordedExtractor`] replays (or records) outputs by a hash of schema, prompt and
//! input, so tests and CI never call a model; [`AnthropicExtractor`] and [`OpenAiExtractor`]
//! (feature `http`) call the Messages API and Chat Completions over blocking HTTPS. Keys come
//! from the environment only and never reach a file, a log or an error message.
#![forbid(unsafe_code)]

pub mod command;
pub mod curator;
pub mod prompt;
pub mod rebase;
pub mod recorded;
pub mod schema;
pub mod worker;

#[cfg(feature = "http")]
mod anthropic;
#[cfg(feature = "http")]
mod http;
#[cfg(feature = "http")]
mod openai;

#[cfg(feature = "http")]
pub use anthropic::AnthropicExtractor;
pub use command::CommandExtractor;
pub use curator::CommandCurator;
#[cfg(feature = "http")]
pub use curator::OpenAiCurator;
#[cfg(feature = "http")]
pub use openai::OpenAiExtractor;
pub use recorded::RecordedExtractor;
pub use worker::{Worker, WorkerStats};

/// What an extractor is asked: the schema id and text, the system prompt and the job's input.
#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    pub schema_id: &'a str,
    pub schema_json: &'a str,
    pub system: &'a str,
    pub input_json: &'a str,
}

impl Request<'_> {
    /// The cache key: blake3 over schema id, system prompt and input, length-prefixed. The
    /// input's `reference_time` is left out, so one session is one key whatever its date (the
    /// recorded layer rebases the output, see [`rebase`]).
    pub fn key(&self) -> String {
        let mut h = blake3::Hasher::new();
        let (input, _) = rebase::normalise(self.input_json);
        for part in [self.schema_id, self.system, input.as_str()] {
            h.update(&(part.len() as u64).to_be_bytes());
            h.update(part.as_bytes());
        }
        h.finalize().to_hex().to_string()
    }
}

/// Tokens a call used.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
}

/// An extractor's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    /// The structured output as JSON text (the engine's validator parses it).
    pub payload: String,
    pub model: String,
    pub version: String,
    pub usage: Usage,
}

/// A failure; `retryable` failures (network, rate limits, server errors) leave the job to be
/// retried, the others fail it for good. Never carries a key or the input text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub message: String,
    pub retryable: bool,
}

impl Error {
    pub fn new(message: impl Into<String>, retryable: bool) -> Self {
        Self {
            message: message.into(),
            retryable,
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

/// Turns a job's prompt input into the schema's structured output.
pub trait Extractor: Send + Sync {
    /// The model and version this extractor reports at submit (`ExtractorId`).
    fn id(&self) -> (String, String);
    fn extract(&self, req: &Request) -> Result<Response, Error>;
}
