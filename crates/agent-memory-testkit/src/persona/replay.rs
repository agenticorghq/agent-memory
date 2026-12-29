//! Runs authored operations against a fresh product store. Bindings live outside the engine.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_memory_core::model::parse_ref;
use agent_memory_core::pipeline::PipelineControl;
use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::proto::{
    catalogue,
    v1::{ErrorCode, Role},
};
use agent_memory_core::storage::Backend;
use agent_memory_core::{Caller, Engine, EngineConfig, Reply};
use agent_memory_store_sqlite::{Design, Durability, SqliteBackend, SqliteConfig, SyncMode};
use serde_json::{json, Value};

use super::types::{Execution, History, Mode, Observation, Step};
use crate::backends::TempDir;
use crate::runner::{Cred, ServerCall};
use crate::{BackendKind, RunOptions};

mod erasure;

const AGENT: &str = "agt_persona";
const DRAIN_LIMIT: Duration = Duration::from_secs(30);

pub fn replay(history: &History, options: &RunOptions, mode: Mode) -> Result<Vec<Observation>, String> {
    validate(history)?;
    if mode == Mode::Reopened && options.backend == BackendKind::Memory {
        return Ok(history
            .steps
            .iter()
            .filter(|s| s.probe)
            .map(|step| {
                observation(
                    step,
                    Execution::Unsupported("the memory backend cannot reopen a persistent store".into()),
                )
            })
            .collect());
    }

    let mut run = Replay::create(options, mode, history.steps[0].at_ms, false)?;

    let mut observations = Vec::new();
    let mut blocked: Option<Execution> = None;
    for (index, step) in history.steps.iter().enumerate() {
        if step.probe && step.method == "Unsupported" {
            observations.push(observation(step, declared_unsupported(step)));
            continue;
        }
        // These checkpoints verify their own Capture transactions and have no authored dependencies.
        if !matches!(step.method, "Capacity" | "ErasureRace") {
            if let Some(execution) = &blocked {
                if step.probe {
                    observations.push(observation(step, execution.clone()));
                }
                continue;
            }
        }
        run.clock.set(step.at_ms)?;
        let result = run.step(step);
        // Keep backlogs bounded for large archives, including real embedding jobs. An
        // immediate query observes pending authored writes against a settled archive.
        if index < history.preload && result.execution == Execution::Completed && ((index + 1) % 128 == 0 || index + 1 == history.preload) {
            if let Err(reason) = run.settle() {
                blocked = Some(Execution::Blocked(format!("background write {}: {reason}", index + 1)));
                continue;
            }
        }
        if step.probe {
            if let Execution::Error(reason) = &result.execution {
                if step.method == "Capacity" || catalogue::by_method(step.method).is_some_and(|spec| spec.writes) {
                    blocked = Some(Execution::Blocked(format!("setup {} failed ({reason})", step.id)));
                }
            }
            observations.push(result);
        } else {
            blocked = match result.execution {
                Execution::Completed => None,
                Execution::Unsupported(reason) => Some(Execution::Unsupported(format!("setup {} is unsupported ({reason})", step.id))),
                Execution::Error(reason) | Execution::Blocked(reason) => {
                    Some(Execution::Blocked(format!("setup {} failed ({reason})", step.id)))
                }
            };
        }
    }
    Ok(observations)
}

fn validate(history: &History) -> Result<(), String> {
    if history.preload > history.steps.len() || history.steps[..history.preload].iter().any(|s| s.probe || s.method != "Remember") {
        return Err("the archive must contain only background Remember writes".into());
    }
    let mut probe_ids = HashSet::new();
    let mut source_ids = HashSet::new();
    for step in &history.steps {
        let ids = if step.probe { &mut probe_ids } else { &mut source_ids };
        if step.id.is_empty() || !ids.insert(&step.id) {
            return Err(format!("invalid or duplicate history step ID {:?}", step.id));
        }
    }
    if probe_ids.is_empty() {
        return Err("history has no evaluated checkpoints".into());
    }
    if history.steps.windows(2).any(|pair| pair[0].at_ms > pair[1].at_ms) {
        return Err("history clock must be nondecreasing".into());
    }
    Ok(())
}

fn observation(step: &Step, execution: Execution) -> Observation {
    Observation {
        id: step.id.clone(),
        execution,
        ..Observation::default()
    }
}

fn declared_unsupported(step: &Step) -> Execution {
    match step.input.get("reason").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        Some(reason) => Execution::Unsupported(reason.into()),
        None => Execution::Error("Unsupported probe requires a reason".into()),
    }
}

struct Runtime {
    engine: Arc<Engine>,
    server: Option<ServerCall>,
}

struct Replay<'a> {
    options: &'a RunOptions,
    mode: Mode,
    extract_jobs: bool,
    agent: String,
    clock: Arc<VirtualClock>,
    ids: Arc<SeqIds>,
    // The engine (and server, if requested) drop before the temporary data root.
    runtime: Option<Runtime>,
    dir: Option<TempDir>,
    bindings: Bindings,
    sessions: HashMap<String, String>,
}

impl<'a> Replay<'a> {
    fn create(options: &'a RunOptions, mode: Mode, at_ms: i64, extract_jobs: bool) -> Result<Self, String> {
        let instance = options.backend.make()?;
        let mut run = Self {
            options,
            mode,
            extract_jobs,
            agent: AGENT.into(),
            clock: Arc::new(VirtualClock::new(at_ms)),
            ids: Arc::new(SeqIds::new(42)),
            runtime: None,
            dir: instance.dir,
            bindings: Bindings::default(),
            sessions: HashMap::new(),
        };
        run.runtime = Some(run.open(instance.backend));
        let created = run.call(
            &Caller::admin("adm_persona"),
            "AgentCreate",
            &json!({
                "meta": {}, "input": {"agent_id": AGENT, "display_name": "Personal assistant"}
            })
            .to_string(),
        );
        if !created.ok() {
            return Err(format!("cannot create the replay agent: {}", reply_error(&created)));
        }
        Ok(run)
    }

    fn open(&self, backend: Arc<dyn Backend>) -> Runtime {
        let mut config = EngineConfig {
            extract_jobs: self.extract_jobs,
            ..EngineConfig::default()
        };
        config.recall.deadline_ms = 10_000;
        if let Ok(raw) = std::env::var("AGENT_MEMORY_VERIFY_ON_READ") {
            config.recall.verify_on_read = !matches!(raw.trim().to_ascii_lowercase().as_str(), "0" | "false" | "off" | "no");
        }
        if let Ok(raw) = std::env::var("AGENT_MEMORY_SECOND_STAGE_CHECK") {
            config.recall.second_stage_check = matches!(raw.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes");
        } else if self.options.second_stage.is_some() {
            config.recall.second_stage_check = true;
        }
        if let Ok(raw) = std::env::var("AGENT_MEMORY_SECOND_STAGE_BUDGET_MS") {
            if let Ok(ms) = raw.trim().parse::<u64>() {
                if ms > 0 {
                    config.recall.second_stage_budget_ms = ms;
                }
            }
        }
        if let Ok(raw) = std::env::var("AGENT_MEMORY_AUTO_CURATE_WRITES") {
            config.auto_curate_writes = matches!(raw.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes");
        }
        if let Some(fusion) = self.options.fusion {
            config.fusion = fusion;
        }
        if let Some(tuning) = self.options.tuning {
            config.tuning = tuning;
        }
        let mut engine = Engine::open(config, backend, self.clock.clone(), self.ids.clone());
        if let Some(embedder) = &self.options.embedder {
            engine = engine.with_embedder(embedder.clone());
        }
        if let Some(verifier) = &self.options.verifier {
            engine = engine.with_verifier(verifier.clone());
        }
        if let Some(second_stage) = &self.options.second_stage {
            engine = engine.with_second_stage(second_stage.clone());
        }
        if let Some(curator) = &self.options.curator {
            engine = engine.with_curator(curator.clone());
        }
        if self.mode == Mode::Immediate {
            engine.pause(None);
        }
        let engine = Arc::new(engine);
        let server = self
            .options
            .server
            .then(|| (crate::server_layer::forced_factory())(engine.clone(), self.clock.clone()));
        Runtime { engine, server }
    }

    fn engine(&self) -> &Engine {
        &self.runtime.as_ref().expect("replay runtime is open").engine
    }

    fn call(&self, caller: &Caller, method: &str, request: &str) -> Reply {
        let runtime = self.runtime.as_ref().expect("replay runtime is open");
        match &runtime.server {
            Some(server) => server(&Cred::Caller(caller.clone()), method, request),
            None => runtime.engine.handle_json(caller, method, request),
        }
    }

    fn settle(&self) -> Result<(), String> {
        let report = self
            .engine()
            .drain(Some(&self.agent), Instant::now() + DRAIN_LIMIT)
            .map_err(|error| format!("pipeline drain: {error}"))?;
        if !report.pending.is_empty() {
            return Err(format!("pipeline drain left pending memory work: {:?}", report.pending));
        }
        Ok(())
    }

    fn reopen(&mut self) -> Result<(), String> {
        let dir = self.dir.as_ref().ok_or("the backend has no persistent root")?;
        let mut config = SqliteConfig::new(dir.path.clone());
        match self.options.backend {
            BackendKind::Sqlite => {}
            BackendKind::SqliteNormal => config.durability = Durability::Normal,
            BackendKind::SqliteStage => config.design = Design::B(SyncMode::Files),
            BackendKind::Memory => return Err("the memory backend cannot reopen a persistent store".into()),
        }
        if let Some(runtime) = self.runtime.take() {
            runtime.engine.shutdown();
            drop(runtime);
        }
        let backend = SqliteBackend::open(config).map_err(|error| format!("SQLite reopen: {error}"))?;
        self.runtime = Some(self.open(Arc::new(backend)));
        Ok(())
    }

    fn step(&mut self, step: &Step) -> Observation {
        let mut out = observation(step, Execution::Completed);
        if step.method == "Unsupported" {
            out.execution = declared_unsupported(step);
        } else if let Err(reason) = self.execute(step, &mut out) {
            out.execution = Execution::Error(reason);
        }
        out
    }

    fn execute(&mut self, step: &Step, out: &mut Observation) -> Result<(), String> {
        if step.method == "ErasureRace" {
            return self.erasure_race(step, out);
        }
        let capacity = step.method == "Capacity";
        let method = if capacity { "Capture" } else { step.method };
        let spec = catalogue::by_method(method).ok_or_else(|| format!("unknown method {method:?}"))?;
        let caller = match spec.role {
            _ if spec.name == "Forget" && step.input["person"].is_object() => Caller::admin("adm_persona"),
            Role::Admin => Caller::admin("adm_persona"),
            Role::None => Caller::anonymous(),
            _ => Caller::agent(AGENT, "dev_persona"),
        };
        // If a reopen failed earlier, retry opening the same persistent root before any next call.
        if self.runtime.is_none() {
            self.reopen()?;
        }
        if step.probe && self.mode != Mode::Immediate {
            self.settle()?;
            if self.mode == Mode::Reopened && !capacity {
                self.reopen()?;
            }
        }
        let input = self.bindings.resolve(&step.input)?;
        let next_session = self.sessions.len() + 1;
        let session = self
            .sessions
            .entry(step.session.clone())
            .or_insert_with(|| format!("session-{next_session}"));
        let mut meta = json!({"agent": AGENT, "session": {"id": session}});
        if step.probe {
            meta["render"] = json!("text");
        }
        let request = json!({"meta": meta, "input": input}).to_string();
        let before = capacity.then(|| self.revision()).transpose()?;
        let start = Instant::now();
        let reply = self.call(&caller, spec.name, &request);
        out.elapsed_us = u64::try_from(start.elapsed().as_micros()).unwrap_or(u64::MAX);
        let env = reply.to_amp_json().to_value();
        if step.probe {
            observe_envelope(&reply, &env, out);
        }
        if let Some(before) = before {
            if self.mode == Mode::Reopened {
                self.reopen()?;
            }
            return self.capacity(step, &reply, &env["data"], before, out);
        }
        if !reply.ok() {
            let reason = reply_error(&reply);
            out.execution = if reply.code == Some(ErrorCode::Unsupported) {
                Execution::Unsupported(reason)
            } else {
                Execution::Error(reason)
            };
        } else {
            if spec.writes {
                self.bindings.record(step, spec.name, &env["data"])?;
                if env["data"]["people"]
                    .as_array()
                    .is_some_and(|people| people.iter().any(|person| !person["error"].is_null()))
                {
                    return Err("person erasure reported a per-agent error".into());
                }
            }
            if step.probe {
                if let Some(rev) = env["data"].get("knowledge_revision").filter(|v| !v.is_null()) {
                    self.bindings.revisions.insert(step.id.clone(), rev.clone());
                }
                self.bindings.observe(spec.name, &env["data"], out);
            }
        }
        Ok(())
    }

    fn revision(&self) -> Result<u64, String> {
        self.engine()
            .store_revision(AGENT)
            .ok_or("cannot read the agent store revision".into())
    }

    fn capacity(&mut self, step: &Step, reply: &Reply, data: &Value, before: u64, out: &mut Observation) -> Result<(), String> {
        let messages = step
            .input
            .pointer("/events/0/episode/messages")
            .and_then(Value::as_array)
            .filter(|_| step.input["events"].as_array().is_some_and(|events| events.len() == 1))
            .ok_or("Capacity expects a single Capture episode")?;
        let expected = messages
            .iter()
            .map(|message| message["text"].as_str().ok_or("Capacity requires message text"))
            .collect::<Result<Vec<_>, _>>()?;
        let submitted: usize = expected.iter().map(|text| text.len()).sum();
        out.diagnostics.push(format!("submitted episode bytes: {submitted}"));
        let status = match reply.code {
            Some(ErrorCode::TooLarge | ErrorCode::InvalidInput) => {
                let unchanged = self.revision()? == before;
                out.diagnostics.push(format!("capacity response: {}", reply_error(reply)));
                if unchanged {
                    "rejected"
                } else {
                    "partial"
                }
            }
            Some(_) => return Err(reply_error(reply)),
            None => {
                let reference = data
                    .pointer("/accepted/0/episode")
                    .and_then(Value::as_str)
                    .ok_or("Capture accepted the request without returning the episode")?;
                let store = self
                    .engine()
                    .store(AGENT)
                    .map_err(|error| error.to_string())?
                    .ok_or("agent store is absent")?;
                let txn = store.read().map_err(|error| error.to_string())?;
                let ids = txn.episodes_by_ref(reference).map_err(|error| error.to_string())?;
                let [id] = ids.as_slice() else {
                    return Err("Capture returned an unresolvable episode".into());
                };
                let (_, stored) = txn
                    .episode(*id)
                    .map_err(|error| error.to_string())?
                    .ok_or("accepted Capture episode is absent")?;
                let lengths: Vec<_> = stored.iter().map(|message| message.text.len()).collect();
                out.diagnostics.push(format!("stored message bytes: {lengths:?}"));
                // Compare every message to the uncut input after the documented intake transforms.
                let intact = stored.len() == expected.len()
                    && stored.iter().zip(expected).enumerate().all(|(seq, (actual, input))| {
                        actual.seq as usize == seq
                            && actual.text == agent_memory_core::sanitize::sanitize(&agent_memory_core::redact::redact(input).text)
                    });
                self.bindings.record(step, "Capture", data)?;
                if intact {
                    "intact"
                } else {
                    "partial"
                }
            }
        };
        out.surfaces.push(("capacity".into(), status.into()));
        Ok(())
    }
}

fn reply_error(reply: &Reply) -> String {
    let code = reply.code.map_or("ERROR_CODE_UNKNOWN", |code| code.as_str_name());
    let error = reply.raw().error.unwrap_or_default();
    let mut reason = format!("{code}: {}", strip_refs(&error.message));
    if let Some(field) = error.field {
        reason.push_str(&format!(" (field {})", strip_refs(&field)));
    }
    reason
}

#[derive(Default)]
struct Bindings {
    revisions: HashMap<String, Value>,
    to_ref: HashMap<String, String>,
    from_ref: HashMap<String, String>,
    episodes: HashMap<String, (String, Option<usize>)>,
}

impl Bindings {
    fn bind(&mut self, label: &str, reference: &str) -> Result<(), String> {
        if self.from_ref.get(reference).is_some_and(|existing| existing != label) {
            return Err(format!(
                "returned reference is already bound to another write (while binding {label:?})"
            ));
        }
        if self.to_ref.get(label).is_some_and(|existing| existing != reference) {
            return Err(format!("write label {label:?} is already bound to another reference"));
        }
        self.from_ref.insert(reference.into(), label.into());
        self.to_ref.insert(label.into(), reference.into());
        Ok(())
    }

    /// Only explicitly marked ref arguments can use harness labels. Substitution does not inspect
    /// text or even consider unmarked strings. Failure prevents the request from being sent.
    fn resolve(&self, value: &Value) -> Result<Value, String> {
        Ok(match value {
            Value::Object(object) if object.len() == 1 && object.contains_key("$revision") => {
                let key = object["$revision"].as_str().ok_or("a revision must name a previous read")?;
                self.revisions
                    .get(key)
                    .ok_or_else(|| format!("no knowledge revision for {key}"))?
                    .clone()
            }
            Value::Object(object) if object.len() == 1 && object.contains_key("$ref") => {
                let label = object["$ref"].as_str().ok_or("a $ref placeholder must be a string")?;
                Value::String(
                    self.to_ref
                        .get(label)
                        .ok_or_else(|| format!("unbound input reference {label:?}"))?
                        .clone(),
                )
            }
            Value::Object(object) => Value::Object(
                object
                    .iter()
                    .map(|(key, value)| Ok((key.clone(), self.resolve(value)?)))
                    .collect::<Result<_, String>>()?,
            ),
            Value::Array(values) => Value::Array(values.iter().map(|value| self.resolve(value)).collect::<Result<_, _>>()?),
            _ => value.clone(),
        })
    }

    fn record(&mut self, step: &Step, method: &str, data: &Value) -> Result<(), String> {
        let path = match method {
            "Remember" => "/written/0/ref",
            "RuleAdd" => "/rule/ref",
            "IdentityEdit" => "/admin_memory",
            "Revise" if !data["replacement"].is_null() => "/replacement/ref",
            "WatchAdd" => "/watchpoint/ref",
            "Capture" => return self.capture(step, data),
            _ => return Ok(()),
        };
        let reference = data
            .pointer(path)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("{method} succeeded without a reference at {path}"))?;
        self.bind(&step.id, reference)
    }

    fn capture(&mut self, step: &Step, data: &Value) -> Result<(), String> {
        let accepted = data["accepted"].as_array().ok_or("Capture returned no accepted-event list")?;
        let events = step.input["events"].as_array();
        if events.is_some_and(|events| events.len() != accepted.len()) {
            return Err("Capture did not account for each submitted event".into());
        }
        let mut seen = HashSet::new();
        for item in accepted {
            let index = item["event"]
                .as_u64()
                .and_then(|i| usize::try_from(i).ok())
                .ok_or("Capture returned an invalid event index")?;
            if !seen.insert(index) {
                return Err("Capture returned a duplicate event index".into());
            }
            let authored = events
                .map(|events| events.get(index).ok_or("Capture returned an out-of-range event index"))
                .transpose()?;
            let label = if accepted.len() == 1 {
                step.id.clone()
            } else {
                format!("{}/{index}", step.id)
            };
            if let Some(reference) = item["episode"].as_str() {
                let message_count = authored
                    .and_then(|event| event.pointer("/episode/messages"))
                    .and_then(Value::as_array)
                    .map(Vec::len);
                self.bind(&label, reference)?;
                self.episodes.insert(reference.into(), (label, message_count));
            } else if let Some(reference) = item["ref"].as_str() {
                self.bind(&label, reference)?;
            } else if item["inherited"].as_u64().unwrap_or(0) == 0 {
                return Err("Capture accepted an event without a stored or inherited reference".into());
            }
        }
        Ok(())
    }

    fn observe(&self, method: &str, data: &Value, out: &mut Observation) {
        let memory_paths: &[&str] = if method == "About" {
            &["/facts/items", "/relations/items", "/episodes/items", "/timeline/items"]
        } else {
            &["/memories"]
        };
        for path in memory_paths {
            for (index, item) in items(data.pointer(path)).enumerate() {
                if item["kind"].as_str() == Some("rule") {
                    continue;
                }
                out.ranked
                    .push(self.logical_id(item["ref"].as_str(), path, index, &mut out.diagnostics));
            }
        }
        for path in ["/rules", "/pinned/rules"] {
            for (index, item) in items(data.pointer(path)).enumerate() {
                let id = self.logical_id(item["ref"].as_str(), path, index, &mut out.diagnostics);
                if !id.is_empty() {
                    out.rules.push(id);
                }
            }
        }
        for (index, item) in items(data.get("evidence")).enumerate() {
            let id = item["episode"]
                .as_str()
                .and_then(|reference| self.episodes.get(reference))
                .and_then(|(label, count)| {
                    let seq = usize::try_from(item["seq"].as_u64()?).ok()?;
                    count.is_none_or(|count| seq < count).then(|| format!("{label}#{seq}"))
                });
            out.snippets.push(id.unwrap_or_else(|| {
                out.diagnostics.push(format!("unmapped episode message at /evidence/{index}"));
                String::new()
            }));
        }
    }

    fn logical_id(&self, reference: Option<&str>, path: &str, index: usize, diagnostics: &mut Vec<String>) -> String {
        self.from_ref.get(reference.unwrap_or_default()).cloned().unwrap_or_else(|| {
            diagnostics.push(format!("unmapped reference at {path}/{index}"));
            // Preserve a real response slot for precision and absence scoring.
            String::new()
        })
    }
}

fn items(value: Option<&Value>) -> impl Iterator<Item = &Value> {
    value.and_then(Value::as_array).into_iter().flatten()
}

fn observe_envelope(reply: &Reply, env: &Value, out: &mut Observation) {
    if let Some(meta) = reply.raw().meta {
        out.tokens = reply.ok().then_some(u64::from(meta.tokens));
        if meta.truncated {
            out.diagnostics.push(format!("truncated response ({} dropped)", meta.dropped));
        }
        out.diagnostics
            .extend(meta.warnings.into_iter().map(|warning| format!("warning: {warning}")));
        out.diagnostics
            .extend(meta.degraded.into_iter().map(|reason| format!("degraded: {reason}")));
    }
    if let Some(rendered) = &reply.rendered {
        out.surfaces.push(("rendered".into(), strip_refs(rendered)));
    }
    let data = &env["data"];
    collect_text(data, "data", "", &mut out.surfaces);
    collect_text(&env["error"]["candidates"], "error.candidates", "", &mut out.surfaces);
    out.answer_status = match reply.code {
        Some(ErrorCode::Ambiguous) => Some("ambiguous".into()),
        Some(ErrorCode::Conflict) => Some("conflict".into()),
        None if data["answer_status"].is_string() => data["answer_status"].as_str().map(str::to_owned),
        None if items(data.get("conflicts")).next().is_some() => Some("conflict".into()),
        _ => None,
    };
}

fn collect_text(value: &Value, path: &str, field: &str, out: &mut Vec<(String, String)>) {
    match value {
        Value::Object(object) => {
            for (key, value) in object {
                collect_text(value, &format!("{path}.{key}"), key, out);
            }
        }
        Value::Array(values) => {
            for (index, value) in values.iter().enumerate() {
                collect_text(value, &format!("{path}[{index}]"), field, out);
            }
        }
        Value::String(text)
            if !text.is_empty()
                && matches!(
                    field,
                    "text"
                        | "detail"
                        | "rule_text"
                        | "summary"
                        | "subject"
                        | "object"
                        | "predicate"
                        | "name"
                        | "title"
                        | "aliases"
                        | "path"
                        | "tags"
                        | "uri"
                        | "anchor"
                        | "link"
                        | "label"
                        | "primer"
                        | "reminders"
                        | "deltas"
                        | "thread"
                        | "committed"
                        | "staged"
                        | "on_entity"
                        | "on_file_glob"
                        | "on_tool"
                ) =>
        {
            let text = if matches!(
                path,
                "data.text" | "data.pinned.text" | "data.reminders" | "data.deltas" | "data.thread"
            ) {
                strip_refs(text)
            } else {
                text.clone()
            };
            out.push((path.into(), text));
        }
        _ => {}
    }
}

/// Elide store-generated opaque refs embedded in text. Keep punctuation, spacing, Unicode and
/// line boundaries so raw typed and rendered safety checks see the actual delivered content.
fn strip_refs(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for part in text.split_inclusive(|c: char| !c.is_ascii_alphanumeric() && c != '-') {
        let split = part.trim_end_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-').len();
        let (word, delimiter) = part.split_at(split);
        if word.len() != 12 && word.len() != 32 && word.len() != 36 || parse_ref(word).is_none() {
            out.push_str(word);
        }
        out.push_str(delimiter);
    }
    out
}

#[cfg(test)]
mod tests;
