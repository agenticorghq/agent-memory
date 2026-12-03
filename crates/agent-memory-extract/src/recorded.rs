//! `RecordedExtractor`: outputs cached by the hash of (schema, prompt, input), one JSON file per
//! job in a cache directory. In replay mode a miss is an error (tests and CI call no model); in
//! record mode a miss asks the wrapped extractor and writes the file, so a run is done once per
//! input and replayed after.
//!
//! A file: `{"key", "schema", "extractor": {"model", "version"}, "usage": {...}, "payload": ...}`;
//! `payload` is the structured output (a JSON value, or a string when the model's text was not
//! JSON), written by hand for fixtures.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use serde_json::{json, Value};

use crate::{rebase, Error, Extractor, Request, Response, Usage};

pub struct RecordedExtractor {
    dir: PathBuf,
    inner: Option<Arc<dyn Extractor>>,
    /// Reported at submit when replaying (the file's own extractor id wins).
    id: (String, String),
    /// What the wrapped extractor was asked and charged in record mode (cache hits are free).
    live_calls: AtomicU64,
    live_input: AtomicU64,
    live_output: AtomicU64,
}

impl RecordedExtractor {
    /// Replays files from `dir`; a missing file is an error.
    pub fn replay(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            inner: None,
            id: ("recorded".into(), "1".into()),
            live_calls: AtomicU64::new(0),
            live_input: AtomicU64::new(0),
            live_output: AtomicU64::new(0),
        }
    }

    /// Replays files from `dir` and records the misses by asking `inner`.
    pub fn record(dir: impl Into<PathBuf>, inner: Arc<dyn Extractor>) -> Self {
        let id = inner.id();
        Self {
            dir: dir.into(),
            inner: Some(inner),
            id,
            live_calls: AtomicU64::new(0),
            live_input: AtomicU64::new(0),
            live_output: AtomicU64::new(0),
        }
    }

    /// The calls the wrapped extractor answered (cache misses) and the tokens they used.
    pub fn live(&self) -> (u64, Usage) {
        (
            self.live_calls.load(Ordering::SeqCst),
            Usage {
                input_tokens: self.live_input.load(Ordering::SeqCst),
                output_tokens: self.live_output.load(Ordering::SeqCst),
            },
        )
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn path(&self, key: &str) -> PathBuf {
        self.dir.join(format!("{key}.json"))
    }

    /// Writes the file of `req`: how a recorder (and a fixture builder) stores an answer.
    pub fn store(&self, req: &Request, r: &Response) -> Result<(), Error> {
        std::fs::create_dir_all(&self.dir).map_err(|e| Error::new(format!("{}: {e}", self.dir.display()), false))?;
        let payload = serde_json::from_str::<Value>(&r.payload).unwrap_or_else(|_| Value::String(r.payload.clone()));
        let file = json!({
            "key": req.key(),
            "schema": req.schema_id,
            "extractor": {"model": r.model, "version": r.version},
            "usage": {"input_tokens": r.usage.input_tokens, "output_tokens": r.usage.output_tokens},
            "reference_time": rebase::normalise(req.input_json).1.map(agent_memory_core::proto::time::format_ms),
            "payload": payload,
        });
        let key = req.key();
        let tmp = self.dir.join(format!("{key}.tmp"));
        let text = serde_json::to_string_pretty(&file).map_err(|e| Error::new(e.to_string(), false))?;
        std::fs::write(&tmp, text).map_err(|e| Error::new(format!("{}: {e}", tmp.display()), false))?;
        std::fs::rename(&tmp, self.path(&key)).map_err(|e| Error::new(format!("{key}: {e}"), false))
    }

    fn load(&self, req: &Request) -> Result<Option<Response>, Error> {
        let key = req.key();
        let text = match std::fs::read_to_string(self.path(&key)) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(Error::new(format!("{key}: {e}"), false)),
        };
        let v: Value = serde_json::from_str(&text).map_err(|_| Error::new(format!("{key}: the recorded file is not JSON"), false))?;
        let s = |p: &str| v.pointer(p).and_then(Value::as_str).unwrap_or_default().to_string();
        let n = |p: &str| v.pointer(p).and_then(Value::as_u64).unwrap_or(0);
        let payload = match v.get("payload") {
            Some(Value::String(s)) => s.clone(),
            Some(p) => p.to_string(),
            None => return Err(Error::new(format!("{key}: the recorded file has no payload"), false)),
        };
        // Recorded at another reference time than this request's: rebase (see `rebase`).
        let recorded = v
            .get("reference_time")
            .and_then(Value::as_str)
            .and_then(|t| agent_memory_core::proto::time::parse_ms(t).ok());
        let payload = match (recorded, rebase::normalise(req.input_json).1) {
            (Some(from), Some(to)) => rebase::shift_payload(&payload, from, to),
            _ => payload,
        };
        Ok(Some(Response {
            payload,
            model: s("/extractor/model"),
            version: s("/extractor/version"),
            usage: Usage {
                input_tokens: n("/usage/input_tokens"),
                output_tokens: n("/usage/output_tokens"),
            },
        }))
    }
}

impl Extractor for RecordedExtractor {
    fn id(&self) -> (String, String) {
        self.id.clone()
    }

    fn extract(&self, req: &Request) -> Result<Response, Error> {
        if let Some(r) = self.load(req)? {
            return Ok(r);
        }
        let Some(inner) = &self.inner else {
            return Err(Error::new(
                format!("no recorded output for key {} (replay mode calls no model)", req.key()),
                false,
            ));
        };
        let r = inner.extract(req)?;
        self.live_calls.fetch_add(1, Ordering::SeqCst);
        self.live_input.fetch_add(r.usage.input_tokens, Ordering::SeqCst);
        self.live_output.fetch_add(r.usage.output_tokens, Ordering::SeqCst);
        self.store(req, &r)?;
        Ok(r)
    }
}
