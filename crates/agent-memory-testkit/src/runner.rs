//! Runs a trace through `Engine::handle` (AMP-JSON requests, `handle_json`) on a VirtualClock,
//! in each of its read-after-write modes, binding labels and applying the expectations
//! (fixtures/README.md "How the harness runs a trace").

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_memory_core::pipeline::PipelineControl;
use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::proto::catalogue::{self, MethodSpec};
use agent_memory_core::proto::time::{parse_duration_ms, parse_ms};
use agent_memory_core::proto::v1::{ErrorCode, Role};
use agent_memory_core::{Caller, Engine, EngineConfig};
use serde_json::{json, Map, Value};

use crate::expect::{evaluate, EvalCtx};
use crate::matchers::{at_path, refs_in, substitute, Labels};
use crate::metrics::StepMetrics;

use crate::trace::{phase_rank, Trace};

/// A credential of a step: an engine caller, or an access token issued earlier in the trace
/// (only a server layer understands a token, `meta.layer: "server"`).
#[derive(Debug, Clone)]
pub enum Cred {
    Caller(Caller),
    Token(String),
}

impl Cred {
    /// The caller the engine-side metrics use (a token has none: anonymous).
    pub fn engine_caller(&self) -> Caller {
        match self {
            Cred::Caller(c) => c.clone(),
            Cred::Token(_) => Caller::anonymous(),
        }
    }
}

/// The server layer of the harness: one call with a credential, an operation and AMP-JSON text,
/// through the server's authentication (tokens, revocation, expiry on the virtual clock) into
/// `Engine::handle`. `agent-memory-server` provides it; the testkit knows only this shape.
pub type ServerCall = Arc<dyn Fn(&Cred, &str, &str) -> agent_memory_core::Reply + Send + Sync>;

/// Builds a [`ServerCall`] over the run's engine and virtual clock.
pub type ServerFactory = Arc<dyn Fn(Arc<Engine>, Arc<VirtualClock>) -> ServerCall + Send + Sync>;

/// The phase this harness gates: steps of later phases are skipped.
pub const HARNESS_PHASE: &str = "P1a";

/// The phase a run gates: `HARNESS_PHASE`, or `AGENT_MEMORY_TRACE_PHASE` (`P1b`, ...) so that a
/// package can run its own later-phase steps before the phase's exit moves the constant.
pub fn harness_phase() -> String {
    if let Some(p) = PHASE_OVERRIDE.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        return p;
    }
    std::env::var("AGENT_MEMORY_TRACE_PHASE")
        .ok()
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| HARNESS_PHASE.to_string())
}

static PHASE_OVERRIDE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Gates `phase` (or the default again) for the rest of this process: a test binary that runs a
/// package's later-phase steps sets it once, before running, and leaves it.
pub fn set_harness_phase(phase: Option<&str>) {
    *PHASE_OVERRIDE.lock().unwrap_or_else(|e| e.into_inner()) = phase.map(str::to_string);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Pass,
    Fail,
    /// The operation (or what the step needs) is not built yet: not a failure.
    Unsupported,
    /// A step of a later phase.
    Skipped,
}

impl Status {
    pub fn word(self) -> &'static str {
        match self {
            Status::Pass => "pass",
            Status::Fail => "fail",
            Status::Unsupported => "unsupported",
            Status::Skipped => "skipped",
        }
    }
}

/// The outcome of one step.
#[derive(Debug, Clone)]
pub struct StepResult {
    pub line: usize,
    pub id: Option<String>,
    pub t: String,
    pub op: String,
    pub status: Status,
    pub reason: Option<String>,
}

/// One mode of one file.
#[derive(Debug, Clone)]
pub struct ModeResult {
    pub mode: String,
    pub steps: Vec<StepResult>,
    pub metrics: Vec<StepMetrics>,
}

const READS: &[&str] = &["recall", "about", "relations", "check", "context", "get", "list"];

fn method_of(t: &str, step: &Value) -> Option<&'static MethodSpec> {
    let cli = match t {
        "agent" => "agent create",
        "rule" => "rule add",
        "expect_tier" | "expect_appraisal" => "get",
        "op" => step.get("op")?.as_str()?,
        other => other,
    };
    catalogue::by_cli(cli)
}

/// Runs one trace in one mode on a fresh engine and backend.
pub struct Runner<'a> {
    trace: &'a Trace,
    /// Keeps a SQLite data root alive for the run (dropped last).
    _backend: Option<crate::backends::TempDir>,
    settle: bool,
    engine: Arc<Engine>,
    server: Option<ServerCall>,
    clock: Arc<VirtualClock>,
    labels: Labels,
    /// Labels left unbound, with the status of the step that should have bound them.
    dead: HashMap<String, Status>,
    responses: HashMap<String, Value>,
    /// `fx:<label>` tags by (agent, idempotency key): a retry carries the original's tag.
    idem_tags: HashMap<(String, String), String>,
    pub result: ModeResult,
}

impl<'a> Runner<'a> {
    pub fn new(trace: &'a Trace, mode: &str) -> Self {
        Self::on(trace, mode, crate::BackendKind::Memory)
    }

    /// On a fresh backend of the given kind.
    pub fn on(trace: &'a Trace, mode: &str, kind: crate::BackendKind) -> Self {
        Self::with(trace, mode, &crate::RunOptions::new(kind))
    }

    /// On a fresh backend, with the options' embedder when there is one. A trace whose layer is
    /// `server` runs through the server layer (tokens, revocation and expiry on the virtual clock).
    pub fn with(trace: &'a Trace, mode: &str, opts: &crate::RunOptions) -> Self {
        let factory = if opts.server {
            crate::server_layer::forced_factory()
        } else {
            crate::server_layer::factory()
        };
        Self::build(trace, mode, opts, Some(&factory))
    }

    fn build(trace: &'a Trace, mode: &str, opts: &crate::RunOptions, factory: Option<&ServerFactory>) -> Self {
        let kind = opts.backend;
        let instance = kind
            .make()
            .unwrap_or_else(|e| panic!("cannot create the {} backend: {e}", kind.name()));
        let clock = Arc::new(VirtualClock::new(0));
        let seed = trace
            .name
            .bytes()
            .fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
        let mut cfg = EngineConfig::default();
        // The harness waits for the vector branch so that an answer never depends on timing.
        cfg.recall.graph_waits_for_vector = true;
        // ... and has no deadline: a debug build's embedding is slower than the server's cut-off.
        cfg.recall.deadline_ms = 10_000;
        if let Some(f) = opts.fusion {
            cfg.fusion = f;
        }
        if let Some(t) = opts.tuning {
            cfg.tuning = t;
        }
        let mut engine = Engine::open(cfg, instance.backend, clock.clone(), Arc::new(SeqIds::new(seed)));
        if let Some(e) = &opts.embedder {
            engine = engine.with_embedder(e.clone());
        }
        if let Some(v) = &opts.verifier {
            engine = engine.with_verifier(v.clone());
        }
        if let Some(c) = &opts.curator {
            engine = engine.with_curator(c.clone());
        }
        let settle = mode == "settle";
        if !settle {
            engine.pause(None);
        }
        let engine = Arc::new(engine);
        let server = factory
            .filter(|_| trace.layer() == "server" || opts.server)
            .map(|f| f(engine.clone(), clock.clone()));
        let result = ModeResult {
            mode: mode.to_string(),
            steps: vec![],
            metrics: vec![],
        };
        Self {
            trace,
            _backend: instance.dir,
            settle,
            engine,
            server,
            clock,
            labels: Labels::new(),
            dead: HashMap::new(),
            responses: HashMap::new(),
            idem_tags: HashMap::new(),
            result,
        }
    }

    pub fn run(mut self) -> ModeResult {
        for (line, step) in &self.trace.steps {
            self.step(*line, step);
        }
        self.result
    }

    fn record(&mut self, line: usize, step: &Value, op: &str, status: Status, reason: Option<String>) {
        let t = step.get("t").and_then(Value::as_str).unwrap_or("?").to_string();
        let id = step.get("id").and_then(Value::as_str).map(str::to_string);
        self.result.steps.push(StepResult {
            line,
            id,
            t,
            op: op.to_string(),
            status,
            reason,
        });
    }

    fn drain(&self, agent: Option<&str>) -> Result<(), String> {
        let agent = agent.map(str::to_string);
        self.engine
            .drain(agent.as_ref(), Instant::now() + Duration::from_secs(30))
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// Labels a step defines (they stay unbound when the step does not succeed).
    fn defined_labels(step: &Value) -> Vec<String> {
        let mut out: Vec<String> = step
            .get("label")
            .and_then(Value::as_str)
            .map(|l| vec![l.to_string()])
            .unwrap_or_default();
        if let Some(ls) = step.get("labels").and_then(Value::as_array) {
            out.extend(ls.iter().filter_map(Value::as_str).map(str::to_string));
        }
        if let Some(b) = step.get("bind").and_then(Value::as_object) {
            out.extend(b.keys().cloned());
        }
        out
    }

    fn kill_labels(&mut self, step: &Value, why: Status) {
        for l in Self::defined_labels(step) {
            self.dead.insert(l, why);
        }
    }

    fn step(&mut self, line: usize, step: &Value) {
        let t = step.get("t").and_then(Value::as_str).unwrap_or("");
        if let Some(m) = step.get("mode").and_then(Value::as_str) {
            if (m == "settle") != self.settle {
                return;
            }
        }
        if let Some(p) = step.get("phase").and_then(Value::as_str) {
            // A step of a later phase than the run gates is skipped; a test opts in to a later phase
            // with `set_harness_phase` (or `AGENT_MEMORY_TRACE_PHASE`), never by the file's own phase.
            if phase_rank(p) > phase_rank(&harness_phase()) {
                self.kill_labels(step, Status::Skipped);
                let op = method_of(t, step).map(|m| m.cli).unwrap_or(t);
                self.record(line, step, op, Status::Skipped, Some(format!("phase {p}")));
                return;
            }
        }
        match t {
            "meta" => {}
            "clock" => {
                let r = step
                    .get("at")
                    .and_then(Value::as_str)
                    .ok_or("no at".to_string())
                    .and_then(parse_ms)
                    .and_then(|ms| self.clock.set(ms));
                if let Err(e) = r {
                    self.record(line, step, "clock", Status::Fail, Some(e));
                }
            }
            "advance" => {
                let r = step
                    .get("by")
                    .and_then(Value::as_str)
                    .and_then(parse_duration_ms)
                    .ok_or("bad duration".to_string())
                    .and_then(|d| self.clock.advance(d));
                if let Err(e) = r {
                    self.record(line, step, "advance", Status::Fail, Some(e));
                }
                // The sleep cycle of a P1b file runs as the clock moves: the decay sweep and the
                // read side effects waiting in the buffer (model §6, ingestion §3.8, §12).
                if phase_rank(self.trace.phase()) >= phase_rank("P1b") {
                    if let Err(e) = self.engine.sleep(None) {
                        self.record(line, step, "advance", Status::Fail, Some(format!("sleep: {e:?}")));
                    }
                }
            }
            _ if crate::label_checks::is_label_read(t) => self.label_read(line, step, t),
            "settle" => {
                if let Err(e) = self.drain(step.get("agent").and_then(Value::as_str)) {
                    self.record(line, step, "settle", Status::Fail, Some(e));
                }
            }
            _ => self.call(line, step, t),
        }
    }

    /// `expect_tier` and `expect_appraisal`: the labelled memories read from the store, not through
    /// `get` (which would open them).
    fn label_read(&mut self, line: usize, step: &Value, t: &str) {
        let agent = step.get("agent").and_then(Value::as_str).unwrap_or("").to_string();
        if self.settle {
            if let Err(e) = self.drain(Some(&agent)) {
                self.record(line, step, "get", Status::Fail, Some(format!("settle: {e}")));
                return;
            }
        }
        let unbound: Vec<String> = step
            .get("labels")
            .and_then(Value::as_object)
            .map(|o| o.keys().filter(|l| !self.labels.contains_key(*l)).cloned().collect())
            .unwrap_or_default();
        if !unbound.is_empty() {
            let status = if unbound
                .iter()
                .all(|l| matches!(self.dead.get(l), Some(Status::Unsupported | Status::Skipped)))
            {
                Status::Unsupported
            } else {
                Status::Fail
            };
            self.record(line, step, "get", status, Some(format!("depends on unbound labels {unbound:?}")));
            return;
        }
        let store = match self.engine.store(&agent) {
            Ok(Some(s)) => s,
            _ => {
                self.record(line, step, "get", Status::Fail, Some(format!("no store for agent {agent}")));
                return;
            }
        };
        let read = |r: &str| {
            let txn = store.read().ok()?;
            let rid = txn.by_ref(r).ok()?.into_iter().next()?;
            txn.memories(&[rid]).ok()?.into_iter().next()
        };
        let fails = crate::label_checks::check(step, t, &self.labels, &read);
        let (status, reason) = if fails.is_empty() {
            (Status::Pass, None)
        } else {
            (Status::Fail, Some(fails.join("; ")))
        };
        self.record(line, step, "get", status, reason);
    }

    fn caller(&self, step: &Value, spec: &MethodSpec, agent: &str) -> Result<Cred, (Status, String)> {
        let agent_cred = |a: &str| Cred::Caller(Caller::agent(a, format!("dev_{a}")));
        match step.get("cred") {
            None => Ok(match spec.role {
                Role::Agent => agent_cred(agent),
                Role::Admin => Cred::Caller(Caller::admin("adm_bench")),
                _ => Cred::Caller(Caller::anonymous()),
            }),
            Some(Value::String(s)) => match s.as_str() {
                "agent" => Ok(agent_cred(agent)),
                "admin" => Ok(Cred::Caller(Caller::admin("adm_bench"))),
                "none" => Ok(Cred::Caller(Caller::anonymous())),
                other => Err((Status::Fail, format!("unknown cred {other}"))),
            },
            Some(Value::Object(o)) => {
                if let Some(a) = o.get("agent").and_then(Value::as_str) {
                    Ok(agent_cred(a))
                } else if let Some(label) = o.get("token").and_then(Value::as_str) {
                    if self.server.is_none() {
                        return Err((
                            Status::Unsupported,
                            "token credentials go through agent-memory-server (layer server), not built in E0".into(),
                        ));
                    }
                    match self.labels.get(label) {
                        Some(token) => Ok(Cred::Token(token.clone())),
                        None => Err((
                            self.dead.get(label).copied().unwrap_or(Status::Fail),
                            format!("the token label {label} is not bound"),
                        )),
                    }
                } else {
                    Err((Status::Fail, "unknown cred".into()))
                }
            }
            _ => Err((Status::Fail, "unknown cred".into())),
        }
    }

    fn input(&self, step: &Value, t: &str, agent: &str) -> Value {
        match t {
            "agent" => {
                let mut i = json!({"agent_id": step.get("create").cloned().unwrap_or(Value::Null), "display_name": step.get("display_name").cloned().unwrap_or(json!("fixture agent"))});
                if let Some(s) = step.get("settings") {
                    i["settings"] = s.clone();
                }
                i
            }
            "rule" => json!({"rule": step.get("rule").cloned().unwrap_or(Value::Null)}),
            "expect_tier" | "expect_appraisal" => {
                let refs: Vec<Value> = step
                    .get("labels")
                    .and_then(Value::as_object)
                    .map(|o| o.keys().map(|l| json!({"$ref": l})).collect())
                    .unwrap_or_default();
                json!({"refs": refs})
            }
            _ => {
                let mut input = step.get("input").cloned().unwrap_or_else(|| json!({}));
                if t == "remember" {
                    let key = step
                        .get("meta")
                        .and_then(|m| m.get("idempotency_key"))
                        .and_then(Value::as_str)
                        .map(|k| (agent.to_string(), k.to_string()));
                    let tag = match step.get("label").and_then(Value::as_str) {
                        Some(l) => Some(format!("fx:{l}")),
                        // Decided in round 13 (was a SPEC note of E0): fixtures/README — a retry under an earlier step's idempotency key
                        // carries that step's `fx:` tag, so the retry repeats the same input.
                        None => key.as_ref().and_then(|k| self.idem_tags.get(k).cloned()),
                    };
                    if let Some(tag) = tag {
                        let tags = input.as_object_mut().map(|o| o.entry("tags").or_insert_with(|| json!([])));
                        if let Some(Value::Array(a)) = tags {
                            a.push(Value::String(tag));
                        }
                    }
                }
                input
            }
        }
    }

    fn meta(&self, step: &Value, t: &str, agent: &str) -> Value {
        let mut meta: Map<String, Value> = step.get("meta").and_then(Value::as_object).cloned().unwrap_or_default();
        if !agent.is_empty() {
            meta.insert("agent".into(), Value::String(agent.to_string()));
        }
        meta.entry("session").or_insert_with(|| json!({"id": format!("fx-{agent}")}));
        if READS.contains(&t) || crate::label_checks::is_label_read(t) {
            meta.entry("render").or_insert_with(|| json!("text"));
        }
        Value::Object(meta)
    }

    fn call(&mut self, line: usize, step: &Value, t: &str) {
        let Some(spec) = method_of(t, step) else {
            self.record(line, step, t, Status::Fail, Some(format!("unknown operation for step {t}")));
            self.kill_labels(step, Status::Fail);
            return;
        };
        let agent = step.get("agent").and_then(Value::as_str).unwrap_or("").to_string();
        let caller = match self.caller(step, spec, &agent) {
            Ok(c) => c,
            Err((status, why)) => {
                self.kill_labels(step, status);
                self.record(line, step, spec.cli, status, Some(why));
                return;
            }
        };
        let raw_input = self.input(step, t, &agent);
        let raw_meta = self.meta(step, t, &agent);
        let mut missing = Vec::new();
        let input = substitute(&raw_input, &self.labels, &mut missing);
        let meta = substitute(&raw_meta, &self.labels, &mut missing);
        let exp = step.get("expect").cloned().unwrap_or(Value::Null);
        let mut exp_refs = Vec::new();
        refs_in(&exp, &mut exp_refs);
        // Labels named anywhere in the shorthand expectations (keys or values).
        collect_words(&exp, &mut exp_refs);
        exp_refs.retain(|w| self.dead.contains_key(w) || refs_in_contains(&exp, w));
        missing.extend(exp_refs.into_iter().filter(|l| !self.labels.contains_key(l)));
        if !missing.is_empty() {
            let status = if missing
                .iter()
                .all(|l| matches!(self.dead.get(l), Some(Status::Unsupported | Status::Skipped)))
            {
                Status::Unsupported
            } else {
                Status::Fail
            };
            self.kill_labels(step, status);
            self.record(line, step, spec.cli, status, Some(format!("depends on unbound labels {missing:?}")));
            return;
        }
        if self.settle
            && (READS.contains(&t) || crate::label_checks::is_label_read(t))
            && !agent.is_empty()
            && self.engine.store_revision(&agent).is_some()
        {
            if let Err(e) = self.drain(Some(&agent)) {
                self.record(line, step, spec.cli, Status::Fail, Some(format!("settle: {e}")));
                return;
            }
        }
        let before = self.engine.store_revision(&agent);
        let request = json!({"meta": meta, "input": input}).to_string();
        let reply = match (&self.server, &caller) {
            (Some(server), c) => server(c, spec.name, &request),
            (None, Cred::Caller(c)) => self.engine.handle_json(c, spec.name, &request),
            (None, Cred::Token(_)) => unreachable!("a token credential needs the server layer"),
        };
        let env = reply.to_amp_json().to_value();
        let after = self.engine.store_revision(&agent);
        let code = env
            .get("error")
            .and_then(|e| e.get("code"))
            .and_then(Value::as_str)
            .map(str::to_string);
        let want_error = exp.get("error").and_then(Value::as_str);
        let (status, reason, metrics) = self.judge(step, t, &env, code.as_deref(), want_error, before != after);
        self.collect(step, t, &caller.engine_caller(), spec, &request, &env, status, metrics);
        // A step that expected its error binds from it too (`error.candidates.0.ref`, S11).
        if status == Status::Pass && (code.is_none() || want_error.is_some()) {
            self.bind(step, t, &env, &agent);
        } else {
            self.kill_labels(step, status);
        }
        if let Some(id) = step.get("id").and_then(Value::as_str) {
            self.responses.insert(id.to_string(), env.clone());
        }
        if code.is_none() && step.get("settle").and_then(Value::as_bool) == Some(true) {
            let _ = self.drain(Some(&agent));
        }
        self.record(line, step, spec.cli, status, reason);
    }

    /// The step's outcome and the metrics its data allows (also for a refused or failed call,
    /// so resolution counts its misses).
    fn judge(
        &mut self,
        step: &Value,
        t: &str,
        env: &Value,
        code: Option<&str>,
        want_error: Option<&str>,
        wrote: bool,
    ) -> (Status, Option<String>, Option<StepMetrics>) {
        let msg = env
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if code == Some("unsupported") && want_error != Some("unsupported") {
            return (Status::Unsupported, Some(msg.to_string()), None);
        }
        let early = |why: String| {
            let mut m = StepMetrics::default();
            if let (Some(exp), "about") = (step.get("expect").and_then(Value::as_object), t) {
                crate::expect::resolution(exp, env, &mut m);
            }
            (Status::Fail, Some(why), Some(m))
        };
        match (want_error, code) {
            (Some(w), Some(c)) if w == c => {
                if wrote {
                    return early(format!("refused with {c} but wrote to the store"));
                }
            }
            (Some(w), Some(c)) => return early(format!("expected {w}, got {c}: {msg}")),
            (Some(w), None) => return early(format!("expected {w}, the call succeeded")),
            (None, Some(c)) => return early(format!("expected success, got {c}: {msg}")),
            (None, None) => {}
        }
        let as_of = step.get("input").and_then(|i| i.get("as_of")).is_some();
        let cx = EvalCtx {
            t,
            labels: &self.labels,
            responses: &self.responses,
            k: self.trace.k(),
            as_of,
            settle: self.settle,
        };
        let (fails, metrics) = evaluate(step.get("expect").unwrap_or(&Value::Null), env, &cx);
        if fails.is_empty() {
            (Status::Pass, None, Some(metrics))
        } else {
            (Status::Fail, Some(fails.join("; ")), Some(metrics))
        }
    }

    /// Completes a step's metrics: subset and id; whether recall ran its vector generator; S3's
    /// ablations; check completeness on a high-fan-out fixture.
    #[allow(clippy::too_many_arguments)]
    fn collect(
        &mut self,
        step: &Value,
        t: &str,
        caller: &Caller,
        spec: &MethodSpec,
        request: &str,
        env: &Value,
        status: Status,
        metrics: Option<StepMetrics>,
    ) {
        let Some(mut m) = metrics else { return };
        m.id = step.get("id").and_then(Value::as_str).map(str::to_string);
        m.subset = step.get("subset").and_then(Value::as_str).map(str::to_string);
        let ok = env.get("error").is_none_or(Value::is_null);
        if t == "recall" && ok {
            m.vector_ran = Some(crate::ablation::vector_ran(env));
            if self.trace.suite() == "S3" {
                if let Some(want) = step.get("expect").and_then(|e| e.get("active")) {
                    let k = self.trace.k();
                    m.rankings.extend(crate::ablation::ranking("hybrid", env, want, &self.labels, k));
                    m.rankings.extend(crate::ablation::run(
                        &self.engine,
                        caller,
                        spec.name,
                        request,
                        want,
                        &self.labels,
                        k,
                    ));
                }
            }
        }
        if t == "check" && self.trace.name.contains("high_fanout") {
            m.check_complete = Some(status == Status::Pass);
        }
        self.result.metrics.push(m);
    }

    fn bind(&mut self, step: &Value, t: &str, env: &Value, agent: &str) {
        let path = match t {
            "remember" => Some("data.written.0.ref"),
            "rule" => Some("data.rule.ref"),
            "revise" => Some("data.replacement.ref"),
            _ => None,
        };
        if let (Some(label), Some(path)) = (step.get("label").and_then(Value::as_str), path) {
            if let Some(r) = at_path(env, path).and_then(Value::as_str) {
                self.labels.insert(label.to_string(), r.to_string());
                if let Some(k) = step.get("meta").and_then(|m| m.get("idempotency_key")).and_then(Value::as_str) {
                    self.idem_tags.insert((agent.to_string(), k.to_string()), format!("fx:{label}"));
                }
            }
        }
        if let Some(ls) = step.get("labels").and_then(Value::as_array) {
            for (i, l) in ls.iter().filter_map(Value::as_str).enumerate() {
                if let Some(r) = at_path(env, &format!("data.accepted.{i}.ref")).and_then(Value::as_str) {
                    self.labels.insert(l.to_string(), r.to_string());
                }
            }
        }
        for (l, p) in step.get("bind").and_then(Value::as_object).into_iter().flatten() {
            match p.as_str().and_then(|p| at_path(env, p)).and_then(Value::as_str) {
                Some(v) => {
                    self.labels.insert(l.clone(), v.to_string());
                }
                None => {
                    self.dead.insert(l.clone(), Status::Fail);
                }
            }
        }
    }
}

fn collect_words(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) => out.push(s.clone()),
        Value::Array(a) => a.iter().for_each(|x| collect_words(x, out)),
        Value::Object(o) => {
            for (k, x) in o {
                out.push(k.clone());
                collect_words(x, out);
            }
        }
        _ => {}
    }
}

fn refs_in_contains(exp: &Value, w: &str) -> bool {
    let mut r = Vec::new();
    refs_in(exp, &mut r);
    r.iter().any(|x| x == w)
}

/// Whether an error code word is one of the closed set (for reports).
pub fn known_code(c: &str) -> bool {
    (1..=17).any(|n| ErrorCode::try_from(n).is_ok_and(|e| e.as_str_name().trim_start_matches("ERROR_CODE_").eq_ignore_ascii_case(c)))
}
