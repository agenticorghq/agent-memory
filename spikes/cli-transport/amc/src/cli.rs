//! The CLI surface shared by every variant: `agent-memory [--json] remember TEXT | recall QUERY`,
//! the request built from it, printing the server-rendered result, and the timing trace.

use crate::pb;
use prost::Message;
use std::io::Write;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Op {
    Remember,
    Recall,
}

impl Op {
    pub fn method(self) -> &'static str {
        match self {
            Op::Remember => "agentmemory.v1.AgentMemory/Remember",
            Op::Recall => "agentmemory.v1.AgentMemory/Recall",
        }
    }
    /// Reads are idempotent and may go in TLS 0-RTT; writes never do.
    pub fn idempotent(self) -> bool {
        self == Op::Recall
    }
}

#[derive(Debug)]
pub struct Cmd {
    pub op: Op,
    pub text: String,
    pub json: bool,
}

pub const USAGE: &str = "usage: agent-memory [--json] (remember TEXT | recall QUERY)\n";

/// Parse the command line; exit 2 on an unusable one (interfaces §3.2).
pub fn parse() -> Cmd {
    match parse_args() {
        Ok(cmd) => cmd,
        Err(e) => {
            eprint!("agent-memory: {e}\n{USAGE}");
            std::process::exit(2)
        }
    }
}

fn json_from_env() -> bool {
    std::env::var("AGENT_MEMORY_FORMAT").is_ok_and(|v| v == "json")
}

#[cfg(not(feature = "clap"))]
fn parse_args() -> Result<Cmd, lexopt::Error> {
    use lexopt::prelude::*;
    let mut p = lexopt::Parser::from_env();
    let (mut op, mut text, mut json) = (None, None, json_from_env());
    while let Some(arg) = p.next()? {
        match arg {
            Long("json") => json = true,
            Long("format") => json = p.value()?.string()? == "json",
            Short('V') | Long("version") => {
                println!("agent-memory {}", env!("CARGO_PKG_VERSION"));
                std::process::exit(0)
            }
            Short('h') | Long("help") => {
                print!("{USAGE}");
                std::process::exit(0)
            }
            Value(v) if op.is_none() => {
                op = Some(match v.to_str() {
                    Some("remember") => Op::Remember,
                    Some("recall") => Op::Recall,
                    _ => return Err(format!("unknown command {v:?}").into()),
                })
            }
            Value(v) if text.is_none() => text = Some(v.string()?),
            _ => return Err(arg.unexpected()),
        }
    }
    let op = op.ok_or("missing command")?;
    let text = text.ok_or("missing text")?;
    Ok(Cmd { op, text, json })
}

#[cfg(feature = "clap")]
fn parse_args() -> Result<Cmd, String> {
    use clap::{Parser, Subcommand};
    #[derive(Parser)]
    #[command(name = "agent-memory", version, about = "agent-memory light CLI (spike S-1)")]
    struct Args {
        /// Print AMP-JSON instead of compact text
        #[arg(long, global = true)]
        json: bool,
        /// Output format: text or json
        #[arg(long, global = true)]
        format: Option<String>,
        #[command(subcommand)]
        cmd: Sub,
    }
    #[derive(Subcommand)]
    enum Sub {
        /// Save a memory
        Remember { text: String },
        /// Recall memories relevant to a query
        Recall { query: String },
    }
    let a = Args::parse(); // clap prints its own errors and exits 2
    let json = a.json || a.format.as_deref() == Some("json") || json_from_env();
    Ok(match a.cmd {
        Sub::Remember { text } => Cmd {
            op: Op::Remember,
            text,
            json,
        },
        Sub::Recall { query } => Cmd {
            op: Op::Recall,
            text: query,
            json,
        },
    })
}

/// The configured agent id (server and CLI §5.3). The spike falls back to a fixed id.
pub fn agent() -> String {
    std::env::var("AGENT_MEMORY_AGENT").unwrap_or_else(|_| "local:spike".into())
}

/// `AGENT_MEMORY_TOKEN`: a session or bearer token, sent in `Hello`.
pub fn token() -> String {
    std::env::var("AGENT_MEMORY_TOKEN").unwrap_or_default()
}

/// The encoded `XRequest` for the command. Asks the server to render TEXT or JSON.
pub fn request(cmd: &Cmd) -> Vec<u8> {
    let render = if cmd.json { pb::Render::Json } else { pb::Render::Text };
    let meta = Some(pb::RequestMeta {
        render: Some(render as i32),
        agent: agent(),
        session: std::env::var("AGENT_MEMORY_SESSION")
            .ok()
            .map(|id| pb::Session { id, ..Default::default() }),
        ..Default::default()
    });
    match cmd.op {
        Op::Remember => {
            let input = pb::RememberInput {
                text: cmd.text.clone(),
                ..Default::default()
            };
            pb::RememberRequest { meta, input: Some(input) }.encode_to_vec()
        }
        Op::Recall => {
            let input = pb::RecallInput {
                query: Some(cmd.text.clone()),
                ..Default::default()
            };
            pb::RecallRequest { meta, input: Some(input) }.encode_to_vec()
        }
    }
}

/// Print `Result.rendered` unchanged, in one write; return the exit code (0 ok, 1 refused, 2 usage).
pub fn finish(res: &pb::Result) -> i32 {
    print_bytes(&res.rendered);
    match pb::ExitClass::try_from(res.exit) {
        Ok(pb::ExitClass::Ok) => 0,
        Ok(pb::ExitClass::Usage) => 2,
        _ => 1,
    }
}

pub fn print_bytes(b: &[u8]) {
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(b);
    let _ = out.flush();
}

/// Connection failures exit 1. (The real CLI spools writes here, server and CLI §7.)
pub fn die(ctx: &str, e: impl std::fmt::Display) -> ! {
    eprintln!("agent-memory: {ctx}: {e}");
    std::process::exit(1)
}

/// Phase timing, on when `AM_TRACE` is set. `AM_T0` (Unix ns, set by the harness just
/// before spawning) gives exec-to-main. One stderr line at the end:
/// `trace main=<us> <phase>=<us>... end=<us since T0>`.
pub struct Trace {
    on: bool,
    start: Instant,
    main_us: i64,
    marks: Vec<(&'static str, Instant)>,
}

impl Trace {
    pub fn start() -> Trace {
        let start = Instant::now();
        let on = std::env::var_os("AM_TRACE").is_some();
        let main_us = match std::env::var("AM_T0").ok().and_then(|v| v.parse::<i64>().ok()) {
            Some(t0) if on => (unix_ns() - t0) / 1000,
            _ => 0,
        };
        Trace {
            on,
            start,
            main_us,
            marks: Vec::with_capacity(8),
        }
    }
    pub fn mark(&mut self, phase: &'static str) {
        if self.on {
            self.marks.push((phase, Instant::now()));
        }
    }
    /// Record a phase that ended at `at` (measured elsewhere, e.g. inside an async connector).
    pub fn mark_at(&mut self, phase: &'static str, at: Instant) {
        if self.on {
            self.marks.push((phase, at));
        }
    }
    /// (phase, duration since the previous mark), for in-process measurements.
    pub fn phases(&self) -> Vec<(&'static str, std::time::Duration)> {
        let mut prev = self.start;
        self.marks
            .iter()
            .map(|(p, t)| {
                let d = *t - prev;
                prev = *t;
                (*p, d)
            })
            .collect()
    }
    pub fn done(&self) {
        if !self.on {
            return;
        }
        let mut line = format!("trace main={}", self.main_us);
        let mut prev = self.start;
        for (phase, t) in &self.marks {
            line += &format!(" {phase}={}", (*t - prev).as_micros());
            prev = *t;
        }
        line += &format!(" end={}\n", self.main_us + self.start.elapsed().as_micros() as i64);
        let _ = std::io::stderr().write_all(line.as_bytes());
    }
}

pub fn unix_ns() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0)
}
