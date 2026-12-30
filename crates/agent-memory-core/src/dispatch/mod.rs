//! The dispatcher (plan §2.1): the one entry every door calls. Decode, limits, authorize (role,
//! agent binding, content trust, `act_as`), idempotency, route; then the response envelope.

pub mod authorize;
pub mod idempotency;
pub mod limits;
pub mod reply;
mod route;

use std::sync::Arc;
use std::time::Instant;

use agent_memory_proto::catalogue::{self, MethodSpec};
use agent_memory_proto::v1::{ErrorCode, Render, RequestMeta, ResponseMeta, ResponseStatus};
use prost::Message;

pub use authorize::{Caller, CallerRole, Effective, Grant};
pub use reply::Reply;

use crate::engine::Engine;
use crate::error::ApiError;
use crate::storage::{AgentId, Millis, Store};

/// The context of one call, handed to the operation's handler.
pub struct Ctx<'a> {
    pub engine: &'a Engine,
    pub caller: &'a Caller,
    pub spec: &'static MethodSpec,
    pub meta: RequestMeta,
    pub grant: Grant,
    /// The bound agent store (store-scoped operations).
    pub store: Option<crate::runtime::store_manager::OpenStore>,
    /// Captured before binding an open store so lifecycle changes fence earlier recalls.
    pub(crate) query_cache_ticket: Option<crate::runtime::query_pool::QueryCacheTicket>,
    /// The engine clock at receipt: every write of the call happens at this time.
    pub now: Millis,
    /// When the call was read (monotonic): recall's deadline counts from here.
    pub started: Instant,
    /// blake3 of the operation, its canonical input and the write-shaping metadata.
    pub input_hash: Option<String>,
}

impl Ctx<'_> {
    pub fn agent(&self) -> Result<&AgentId, ApiError> {
        self.grant
            .agent
            .as_ref()
            .ok_or_else(|| ApiError::invalid("meta.agent", "no agent named"))
    }

    pub fn store(&self) -> Result<&Arc<dyn Store>, ApiError> {
        self.store
            .as_ref()
            .map(|(_, s)| s)
            .ok_or_else(|| ApiError::not_found("no such agent"))
    }

    pub fn is_admin(&self) -> bool {
        self.grant.role == Effective::Admin
    }

    /// The model label calibration statistics are kept under (model §4.3): the session's `model`,
    /// honoured only on an admin connection (interfaces §3.1), at most 64 bytes.
    pub fn calibration_model(&self) -> Option<String> {
        let m = self.meta.session.as_ref()?.model.as_deref()?.trim();
        (self.is_admin() && !m.is_empty() && m.len() <= 64).then(|| m.to_string())
    }

    pub fn render_text(&self) -> bool {
        self.meta.render == Some(Render::Text as i32)
    }

    pub fn session_id(&self) -> Option<String> {
        self.meta.session.as_ref().map(|s| s.id.clone()).filter(|s| !s.is_empty())
    }

    /// The session upsert of the call (T1: with its thread fields, validated); `None` without one.
    pub fn session_write(&self) -> Result<Option<crate::storage::SessionWrite>, crate::error::ApiError> {
        let Some(s) = self.meta.session.as_ref().filter(|s| !s.id.is_empty()) else {
            return Ok(None);
        };
        Ok(Some(crate::storage::SessionWrite {
            id: s.id.clone(),
            parent: s.parent.clone(),
            label: s.label.clone(),
            model: s.model.clone(),
            thread: crate::model::thread::ThreadMeta::from_wire(s)?,
            now: self.now,
        }))
    }

    /// Records the decoded input for idempotency (its canonical re-encoding is hashed only when
    /// an idempotency key is actually present).
    pub fn set_input<M: Message>(&mut self, input: &M) {
        if !self.meta.idempotency_key.is_empty() && !self.meta.dry_run {
            self.input_hash = Some(idempotency::input_hash(self.spec.name, &input.encode_to_vec(), &self.meta));
        }
    }
}

/// What a handler returns: the encoded `XOutput` and the response metadata it decides.
#[derive(Debug, Clone, Default)]
pub struct Output {
    pub data: Vec<u8>,
    /// Rendered text (`render: text`), already in `data.text` when the output has that field.
    pub text: Option<String>,
    pub status: Option<ResponseStatus>,
    pub revision: Option<u64>,
    pub next_cursor: Option<String>,
    pub total: Option<u64>,
    pub truncated: bool,
    pub warnings: Vec<String>,
    /// Generators or features skipped (`meta.degraded`, a closed list, interfaces §3.2).
    pub degraded: Vec<String>,
    /// Items cut by the budget (`meta.dropped`).
    pub dropped: u32,
    /// The estimated tokens of the selection (`meta.tokens`), when the handler measured it;
    /// otherwise the estimate of `text`.
    pub tokens: Option<u32>,
    /// Why Recall abstained (`recall::abstain`); for the server's log, never on the wire.
    pub abstain_reason: Option<&'static str>,
}

impl Output {
    pub fn new<M: Message>(m: &M) -> Self {
        Self {
            data: m.encode_to_vec(),
            ..Default::default()
        }
    }

    /// Notes in both `warnings` and rendered `text` when redaction replaced one or more values.
    pub fn note_redactions(&mut self, redactions: u32) {
        if redactions == 0 {
            return;
        }
        let msg = crate::redact::notice(redactions);
        self.warnings.push(msg.clone());
        if let Some(text) = &mut self.text {
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(&msg);
            text.push('\n');
        }
    }
}

/// The largest request (interfaces §5: 413 beyond 4 MiB on HTTP).
pub const MAX_REQUEST: usize = 4 << 20;

/// Handles one call end to end.
pub fn handle(engine: &Engine, caller: &Caller, method: &str, request: &[u8]) -> Reply {
    let started = Instant::now();
    let operation_id = engine.next_operation_id();
    let Some(spec) = catalogue::by_method(method) else {
        let e = ApiError::unsupported("unknown operation");
        let meta = ResponseMeta {
            status: ResponseStatus::Completed as i32,
            operation_id,
            ..Default::default()
        };
        return reply::build(None, meta, Some(e.to_wire()), None, None);
    };
    let mut meta = ResponseMeta {
        status: ResponseStatus::Completed as i32,
        operation_id,
        ..Default::default()
    };
    let mut render: Option<i32> = None;
    let mut authorized: Option<String> = None;
    let mut passive = false;
    let result = run(
        engine,
        caller,
        spec,
        request,
        &mut meta,
        &mut render,
        &mut authorized,
        &mut passive,
        started,
    );
    let elapsed_f64 = started.elapsed().as_secs_f64() * 1e3;
    meta.elapsed_ms = started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32;
    match result {
        Ok(out) => {
            if !passive {
                record_ok_telemetry(engine, spec.name, authorized.as_deref(), request, &out.data, elapsed_f64);
            }
            meta.status = out.status.unwrap_or(ResponseStatus::Completed) as i32;
            if let Some(r) = out.revision {
                meta.revision = r;
            }
            meta.next_cursor = out.next_cursor.clone();
            meta.total = out.total;
            meta.truncated = out.truncated;
            meta.warnings.extend(out.warnings.iter().cloned());
            meta.degraded = out.degraded.clone();
            meta.dropped = out.dropped;
            if let Some(t) = &out.text {
                meta.tokens = crate::text::estimate_tokens(t);
            }
            if let Some(t) = out.tokens {
                meta.tokens = t;
            }
            let rendered = match render.and_then(|r| Render::try_from(r).ok()) {
                Some(Render::Text) => Some(out.text.clone().unwrap_or_else(|| "ok".into())),
                _ => None,
            };
            let mut reply = reply::build(Some(spec), meta, None, Some(out.data), rendered);
            render_json(&mut reply, render);
            reply.agent = authorized;
            reply.abstain_reason = out.abstain_reason;
            reply
        }
        Err(e) => {
            let code_word = e.code.as_str_name().trim_start_matches("ERROR_CODE_").to_ascii_lowercase();
            if !passive {
                engine
                    .telemetry()
                    .record_verb(authorized.as_deref(), spec.name, elapsed_f64, Some(&code_word));
            }
            let rendered = (render == Some(Render::Text as i32)).then(|| format!("error {code_word}: {}\n", e.message));
            let mut reply = reply::build(Some(spec), meta, Some(e.to_wire()), None, rendered);
            render_json(&mut reply, render);
            reply.agent = authorized;
            reply
        }
    }
}

fn record_ok_telemetry(engine: &Engine, verb: &str, agent: Option<&str>, request: &[u8], data: &[u8], elapsed_ms: f64) {
    use agent_memory_proto::v1::{FeedbackInput, RecallOutput, ReconcileOutput, ReflectInput, UseVerdict};
    let t = engine.telemetry();
    t.record_verb(agent, verb, elapsed_ms, None);
    let Some(agent) = agent else { return };
    match verb {
        "Recall" => {
            if let Ok(o) = RecallOutput::decode(data) {
                t.record_recall(agent, !o.memories.is_empty(), o.answer_status.as_deref());
            }
        }
        "Reflect" => {
            if let Ok(raw) = reply::RawRequest::decode(request) {
                if let Some(inp) = raw.input.and_then(|b| ReflectInput::decode(b.as_slice()).ok()) {
                    t.record_feedback(agent, inp.helped.len() as u64, (inp.misled.len() + inp.irrelevant.len()) as u64);
                }
            }
        }
        "Feedback" => {
            if let Ok(raw) = reply::RawRequest::decode(request) {
                if let Some(inp) = raw.input.and_then(|b| FeedbackInput::decode(b.as_slice()).ok()) {
                    let n = inp.refs.len().max(1) as u64;
                    match UseVerdict::try_from(inp.verdict).unwrap_or(UseVerdict::Unspecified) {
                        UseVerdict::Helpful => t.record_feedback(agent, n, 0),
                        UseVerdict::Harmful | UseVerdict::Irrelevant => t.record_feedback(agent, 0, n),
                        UseVerdict::Unspecified => {}
                    }
                }
            }
        }
        "Reconcile" => {
            if let Ok(o) = ReconcileOutput::decode(data) {
                t.record_curation(agent, u64::from(o.conflicts_flagged), u64::from(o.superseded));
            }
        }
        _ => {}
    }
}

#[cfg(feature = "json")]
fn render_json(reply: &mut Reply, render: Option<i32>) {
    if render == Some(Render::Json as i32) {
        reply.rendered = Some(reply.to_amp_json().to_compact());
    }
}

#[cfg(not(feature = "json"))]
fn render_json(_reply: &mut Reply, _render: Option<i32>) {}

#[allow(clippy::too_many_arguments)]
fn run(
    engine: &Engine,
    caller: &Caller,
    spec: &'static MethodSpec,
    request: &[u8],
    meta_out: &mut ResponseMeta,
    render: &mut Option<i32>,
    authorized: &mut Option<String>,
    passive: &mut bool,
    started: Instant,
) -> Result<Output, ApiError> {
    // decode
    if request.len() > MAX_REQUEST {
        return Err(ApiError::too_large("the request is over 4 MiB"));
    }
    let raw = reply::RawRequest::decode(request).map_err(|_| ApiError::invalid("input", "the request does not decode"))?;
    let meta = raw.meta.unwrap_or_default();
    *render = meta.render;
    // A read has nothing to write but its traces (use events, metrics), so `dry_run` leaves none.
    *passive = meta.dry_run && !spec.writes;
    // limits
    limits::check_meta(&meta)?;
    // authorize
    let grant = authorize::authorize(caller, spec, &meta)?;
    let query_cache_ticket = if spec.name == "Recall" && engine.embedder.is_some() && engine.recall_generators().vector {
        engine.query_vectors.lock().ok().map(|cache| cache.ticket())
    } else {
        None
    };
    let store = match &grant.agent {
        Some(agent) => Some(engine.stores.active(agent)?.ok_or_else(|| ApiError::not_found("no such agent"))?),
        None => None,
    };
    *authorized = grant.agent.clone().filter(|_| store.is_some());
    let mut ctx = Ctx {
        engine,
        caller,
        spec,
        meta,
        grant,
        store,
        query_cache_ticket,
        now: engine.now(),
        started,
        input_hash: None,
    };
    if let Some(agent) = ctx.grant.agent.clone().filter(|_| !*passive) {
        engine.stores.touch(&agent, ctx.now);
    }
    // rate limits on agent writes (ingestion §3.5)
    let input = raw.input.unwrap_or_default();
    rate_limit(&ctx, &input)?;
    // route (idempotency is applied inside the agent's lane by the write helper)
    let mut out = route::route(&mut ctx, &input)?;
    if let Some(store) = ctx.store.as_ref().map(|(_, s)| s.clone()) {
        // The write is committed: a busy or failing read for `pending` and `revision` must not
        // turn it into an error, so it becomes a warning.
        let post = (|| -> Result<(), ApiError> {
            let depth = crate::storage::PipelineDepth {
                pending_memories: store.pending_memories()?,
                ..Default::default()
            };
            meta_out.pending = depth.pending_memories.min(u64::from(u32::MAX)) as u32;
            if crate::runtime::backpressure::backlog(&depth, &engine.cfg.backpressure) {
                meta_out.warnings.push("pipeline_backlog".into());
            }
            // `recall` and `about` add the line themselves: their data carries the text too.
            if ctx.spec.name == "Remember" {
                if let Some(text) = out.text.as_mut() {
                    text.push_str(indexing_line(&ctx)?);
                }
            }
            if out.revision.is_none() {
                meta_out.revision = store.read()?.revision()?.0;
            }
            Ok(())
        })();
        if post.is_err() {
            if ctx.spec.writes {
                meta_out.warnings.push("status_unavailable".into());
            } else {
                post?;
            }
        }
    }
    Ok(out)
}

/// The line that ends the text answer of a save, and of the reads that would otherwise look as if they
/// had missed it, while the newest memories are not fully indexed. Empty otherwise, and for other renders.
pub(crate) fn indexing_line(ctx: &Ctx) -> Result<&'static str, ApiError> {
    if !ctx.render_text() {
        return Ok("");
    }
    let Some((_, store)) = &ctx.store else { return Ok("") };
    // Every job not dead, leased or waiting for a retry included.
    let indexing = store.pending_memories()? > 0 && store.read()?.has_claimable_jobs(&crate::pipeline::INDEX_KINDS, i64::MAX)?;
    Ok(if indexing {
        "indexing: the newest memories are found by their words, not yet fully by meaning or subject\n"
    } else {
        ""
    })
}

/// The operations that spend the agent's write budget (ingestion §3.5: agent writes, per session,
/// host capture); reads, admin and credential operations never do.
const RATE_LIMITED: &[&str] = &[
    "Remember",
    "Reflect",
    "Forget",
    "Capture",
    "Revise",
    "RuleAdd",
    "RuleRetract",
    "NoteSet",
    "NoteAppend",
    "NoteClear",
    "NoteCommit",
    "WatchAdd",
    "WatchDone",
];

fn rate_limit(ctx: &Ctx, input: &[u8]) -> Result<(), ApiError> {
    let Some(rates) = ctx.engine.rates.as_ref() else {
        return Ok(());
    };
    if !RATE_LIMITED.contains(&ctx.spec.name) || ctx.meta.dry_run {
        return Ok(());
    }
    // C5: `reflect` with nothing to record is the reflection prompt, a read.
    if ctx.spec.name == "Reflect" {
        use prost::Message;
        let r = agent_memory_proto::v1::ReflectInput::decode(input).unwrap_or_default();
        if !crate::write::reflect::records(&r) {
            return Ok(());
        }
    }
    let Some(agent) = ctx.grant.agent.as_ref() else {
        return Ok(());
    };
    let busy = |after: u32| {
        let mut e = ApiError::new(ErrorCode::Busy, "the write rate limit is reached; retry later");
        e.retry_after_ms = Some(after.max(1));
        e
    };
    rates
        .admit_write(agent, ctx.meta.session.as_ref().map(|s| s.id.as_str()), ctx.now)
        .map_err(busy)
}

/// `unsupported` for an operation this build does not have yet.
pub fn not_built(spec: &MethodSpec) -> ApiError {
    ApiError::new(
        ErrorCode::Unsupported,
        format!("{} (phase {}) is not built in this engine milestone (E1)", spec.cli, spec.phase),
    )
}

/// Decodes an operation's `XInput`; a malformed input is `invalid_input`.
pub fn decode_input<M: Message + Default>(input: &[u8]) -> Result<M, ApiError> {
    M::decode(input).map_err(|_| ApiError::invalid("input", "the input does not decode"))
}

/// One grammar for agent and server ids (AM-ADR-79): `[A-Za-z0-9_-]`, 1 to 128 bytes.
pub fn check_id_grammar(field: &str, id: &str) -> Result<(), ApiError> {
    check_len(field, id, 1, 128)?;
    if !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
        return Err(ApiError::invalid(
            field,
            format!("{field} is letters, digits, _ and - only (1 to 128 bytes)"),
        ));
    }
    Ok(())
}

/// Checks a string's byte length: `min..=max`.
pub fn check_len(field: &str, value: &str, min: usize, max: usize) -> Result<(), ApiError> {
    if value.len() < min || value.len() > max {
        let msg = if min > 0 {
            format!("{field} must be {min} to {max} bytes")
        } else {
            format!("{field} must be at most {max} bytes")
        };
        return Err(ApiError::invalid(field, msg));
    }
    Ok(())
}
