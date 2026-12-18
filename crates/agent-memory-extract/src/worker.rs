//! The worker loop (interfaces §8.17): claim jobs, renew their lease, ask the extractor, submit
//! the payload (or fail the job). It talks to the engine only through `Engine::handle`, so the
//! same loop would run against a server over the wire.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use agent_memory_core::dispatch::reply::RawResponse;
use agent_memory_core::{Caller, Engine};
use agent_memory_proto::v1::{
    ExtractClaimInput, ExtractClaimOutput, ExtractClaimRequest, ExtractFailInput, ExtractFailRequest, ExtractRenewInput,
    ExtractRenewRequest, ExtractSubmitInput, ExtractSubmitOutput, ExtractSubmitRequest, ExtractorId, Job, RequestMeta,
};
use prost::Message;

use crate::{prompt, Error, Extractor, Request, Usage};

/// What one job came to.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct JobReport {
    pub job: String,
    pub agent: String,
    pub key: String,
    pub usage: Usage,
    pub memories: u32,
    pub entities: u32,
    pub superseded: u32,
    /// `(path, reason)` of what the validator dropped (V15).
    pub rejected: Vec<(String, String)>,
    /// The extractor's or the protocol's failure, when the job did not end in a submit.
    pub error: Option<String>,
    /// The payload was refused whole (V1).
    pub invalid_payload: bool,
    pub elapsed_ms: u64,
    /// Memories the payload proposed (before validation).
    pub proposed: u32,
}

/// Totals over a run.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WorkerStats {
    pub jobs: u64,
    pub submitted: u64,
    pub failed: u64,
    pub invalid_payloads: u64,
    pub memories: u64,
    pub entities: u64,
    pub superseded: u64,
    pub rejected: u64,
    pub usage: Usage,
}

impl WorkerStats {
    fn add(&mut self, r: &JobReport) {
        self.jobs += 1;
        self.memories += u64::from(r.memories);
        self.entities += u64::from(r.entities);
        self.superseded += u64::from(r.superseded);
        self.rejected += r.rejected.len() as u64;
        self.usage.input_tokens += r.usage.input_tokens;
        self.usage.output_tokens += r.usage.output_tokens;
        if r.invalid_payload {
            self.invalid_payloads += 1;
        }
        if r.error.is_some() || r.invalid_payload {
            self.failed += 1;
        } else {
            self.submitted += 1;
        }
    }
}

/// C4c: the most chunk text a projection prompt carries.
const MODEL_TEXT_MAX: usize = 24 * 1024;

pub struct Worker<'a> {
    pub engine: &'a Engine,
    pub extractor: &'a dyn Extractor,
    pub caller: Caller,
    pub name: String,
    /// The lease asked for at claim (renewed before a long call).
    pub lease_ms: u32,
    /// The prompt profile (`prompt_profile`): the agent prompt of §7.3 unless asked otherwise.
    pub profile: prompt::Profile,
    /// C4c: with a workspace the worker also claims `projection` jobs and reads their documents
    /// through it (only `file:` and `repo:` URIs under its roots).
    pub workspace: Option<std::sync::Arc<dyn agent_memory_core::workspace::Workspace>>,
}

impl<'a> Worker<'a> {
    pub fn new(engine: &'a Engine, extractor: &'a dyn Extractor, name: &str) -> Self {
        Self {
            engine,
            extractor,
            caller: Caller::admin(format!("wrk_{name}")),
            name: name.to_string(),
            lease_ms: 300_000,
            profile: prompt::Profile::Agent,
            workspace: None,
        }
    }

    fn call<O: Message + Default>(&self, method: &str, request: Vec<u8>) -> Result<O, Error> {
        let reply = self.engine.handle(&self.caller, method, &request);
        let raw: RawResponse = reply.raw();
        if let Some(e) = raw.error {
            return Err(Error::new(format!("{method}: {} {}", e.code, e.message), false));
        }
        O::decode(raw.data.unwrap_or_default().as_slice()).map_err(|_| Error::new(format!("{method}: undecodable response"), false))
    }

    /// Claims up to `max` jobs (1 to 8) of the given agents (none: all).
    pub fn claim(&self, max: u32, agents: &[String]) -> Result<Vec<Job>, Error> {
        let req = ExtractClaimRequest {
            meta: Some(RequestMeta::default()),
            input: Some(ExtractClaimInput {
                worker: self.name.clone(),
                kinds: if self.workspace.is_some() {
                    vec!["episode".into(), "workspace".into(), "reflect".into()]
                } else {
                    vec!["episode".into(), "reflect".into()]
                },
                agents: agents.to_vec(),
                max: Some(max),
                lease_ms: Some(self.lease_ms),
            }),
        };
        let out: ExtractClaimOutput = self.call("ExtractClaim", req.encode_to_vec())?;
        Ok(out.jobs)
    }

    /// Runs one claimed job to its submit or its failure.
    pub fn process(&self, job: &Job) -> JobReport {
        let t0 = Instant::now();
        let mut r = JobReport {
            job: job.job.clone(),
            agent: job.agent_id.clone(),
            ..Default::default()
        };
        let result = self.run_job(job, &mut r);
        if let Err(e) = result {
            r.error = Some(e.message.clone());
            let fail = ExtractFailRequest {
                meta: Some(RequestMeta::default()),
                input: Some(ExtractFailInput {
                    job: job.job.clone(),
                    lease: job.lease.clone(),
                    error: e.message,
                    retryable: e.retryable,
                }),
            };
            // A lost lease is nobody's failure to report.
            let _: Result<agent_memory_proto::v1::ExtractFailOutput, Error> = self.call("ExtractFail", fail.encode_to_vec());
        }
        r.elapsed_ms = t0.elapsed().as_millis() as u64;
        r
    }

    fn run_job(&self, job: &Job, r: &mut JobReport) -> Result<(), Error> {
        let system = prompt::system_for(&job.schema, self.profile)
            .ok_or_else(|| Error::new(format!("no prompt for schema {}", job.schema), false))?;
        let schema_json = agent_memory_core::ingest::schema::text_of(&job.schema).unwrap_or_default();
        let (input_json, chunks) = if job.schema == agent_memory_core::ingest::projection::PROJECTION_1 {
            self.with_chunk(&job.input_json)?
        } else {
            (job.input_json.clone(), vec![])
        };
        let req = Request {
            schema_id: &job.schema,
            schema_json,
            system,
            input_json: &input_json,
        };
        r.key = req.key();
        let renew = |_: ()| {
            let q = ExtractRenewRequest {
                meta: Some(RequestMeta::default()),
                input: Some(ExtractRenewInput {
                    job: job.job.clone(),
                    lease: job.lease.clone(),
                    lease_ms: Some(self.lease_ms),
                }),
            };
            self.call::<agent_memory_proto::v1::ExtractRenewOutput>("ExtractRenew", q.encode_to_vec())
        };
        renew(())?;
        let t = Instant::now();
        let resp = self.extractor.extract(&req)?;
        // The call used tokens even when the lease expires before any assertion can be accepted.
        r.usage = resp.usage;
        if t.elapsed() > Duration::from_millis(u64::from(self.lease_ms) / 3) {
            renew(())?;
        }
        r.proposed = serde_json::from_str::<serde_json::Value>(&resp.payload)
            .ok()
            .and_then(|v| {
                let key = if job.schema == agent_memory_core::ingest::reflection::REFLECTION_1 {
                    "insights"
                } else {
                    "memories"
                };
                v.get(key).and_then(|m| m.as_array()).map(|a| a.len() as u32)
            })
            .unwrap_or(0);
        let q = ExtractSubmitRequest {
            meta: Some(RequestMeta::default()),
            input: Some(ExtractSubmitInput {
                job: job.job.clone(),
                lease: job.lease.clone(),
                payload_json: resp.payload,
                extractor: Some(ExtractorId {
                    model: resp.model,
                    version: resp.version,
                }),
                chunks,
            }),
        };
        let out: ExtractSubmitOutput = self.call("ExtractSubmit", q.encode_to_vec())?;
        r.memories = out.memories;
        r.entities = out.entities;
        r.superseded = out.superseded;
        r.rejected = out.rejected.into_iter().map(|x| (x.path, x.reason)).collect();
        r.invalid_payload = r.rejected.iter().any(|(_, why)| why.starts_with("invalid_payload"));
        Ok(())
    }

    /// C4c: a projection job's input with its chunk's text, read through the workspace and checked
    /// against the registered hash (a document changed since `source read` fails the job for good:
    /// the next `source read` registers the new sections).
    fn with_chunk(&self, input_json: &str) -> Result<(String, Vec<agent_memory_proto::v1::ChunkText>), Error> {
        use agent_memory_core::workspace;
        let ws = self
            .workspace
            .as_ref()
            .ok_or_else(|| Error::new("a projection job needs a workspace", false))?;
        let mut v: serde_json::Value = serde_json::from_str(input_json).map_err(|_| Error::new("an unreadable projection input", false))?;
        let uri = v["source"]["uri"].as_str().unwrap_or("").to_string();
        let anchor = v["chunks"][0]["anchor"].as_str().unwrap_or("").to_string();
        let want = v["chunks"][0]["hash"].as_str().unwrap_or("").to_string();
        let text = ws
            .read(&uri)
            .map_err(|e| Error::new(format!("workspace: {}", e.message), e.retryable))?
            .ok_or_else(|| Error::new("the workspace does not serve this document", false))?;
        let chunk = if anchor == "#" {
            text
        } else {
            workspace::sections(&uri, &text)
                .into_iter()
                .find(|(a, _)| *a == anchor)
                .map(|(_, t)| t)
                .ok_or_else(|| Error::new(format!("the section {anchor} is gone; read the document again"), false))?
        };
        if !agent_memory_core::ingest::projection::hash_matches(&want, &chunk) {
            return Err(Error::new(
                format!("the section {anchor} changed since it was read; read the document again"),
                false,
            ));
        }
        // The model reads at most the first 24 KiB; the submit carries the whole verified text.
        let mut cut = chunk.len().min(MODEL_TEXT_MAX);
        while !chunk.is_char_boundary(cut) {
            cut -= 1;
        }
        v["chunks"][0]["text"] = serde_json::Value::from(&chunk[..cut]);
        Ok((v.to_string(), vec![agent_memory_proto::v1::ChunkText { anchor, text: chunk }]))
    }

    /// Runs jobs with `threads` workers until a claim finds none; returns every job's report.
    pub fn run(&self, threads: usize, agents: &[String]) -> (WorkerStats, Vec<JobReport>) {
        let reports = Mutex::new(Vec::new());
        std::thread::scope(|s| {
            for _ in 0..threads.max(1) {
                s.spawn(|| {
                    while let Ok(jobs) = self.claim(1, agents) {
                        if jobs.is_empty() {
                            break;
                        }
                        for j in &jobs {
                            let r = self.process(j);
                            if let Ok(mut v) = reports.lock() {
                                v.push(r);
                            }
                        }
                    }
                });
            }
        });
        let reports = reports.into_inner().unwrap_or_default();
        let mut stats = WorkerStats::default();
        for r in &reports {
            stats.add(r);
        }
        (stats, reports)
    }
}
