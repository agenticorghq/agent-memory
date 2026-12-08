//! `agent-memory-bench capacity` (P1b B9; storage §7.3, evaluation §5): the engine's `remember`
//! capacity with the per-agent rate limits raised (the engine default is unlimited; the server's
//! defaults, which deliberately cap one agent far lower, are not applied):
//!
//! - **one agent**, 16 concurrent clients, closed loop: target ≥ 2,000 acks/s;
//! - **100 agents**, one writer each (one write at a time), closed loop: target ≥ 10,000 acks/s,
//!   the case that needs many durable commits in flight.
//!
//! Every call is the full `remember` path through `Engine::handle` (decode, authorise, intake, the
//! writer lane, the durable commit of the configured design, the response), on SQLite stores in a
//! data root on a real disk. The pipeline does not run: this measures the acknowledgement, not the
//! stages. **Numbers from a shared VM are provisional** (owner decision D2): the targets are for the
//! reference runner's NVMe, and the report says so.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent_memory_core::ports::{SeqIds, SystemClock};
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_store_sqlite::{Design, SqliteBackend, SqliteConfig, SyncMode, SyncfsHook};
use serde_json::json;

use crate::e2e::pct;

/// The load of one case.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Case {
    /// One agent, this many concurrent clients.
    OneAgent(usize),
    /// This many agents, one writer each.
    Agents(usize),
}

impl Case {
    fn name(self) -> String {
        match self {
            Case::OneAgent(c) => format!("1 agent, {c} clients"),
            Case::Agents(n) => format!("{n} agents, 1 writer each"),
        }
    }

    /// The target of storage §7.3, acks per second on the reference runner.
    fn target(self) -> f64 {
        match self {
            Case::OneAgent(_) => 2_000.0,
            Case::Agents(_) => 10_000.0,
        }
    }
}

/// One finished case.
#[derive(Debug, Clone, Default)]
pub struct Result1 {
    pub acks: u64,
    pub busy: u64,
    pub failed: u64,
    pub secs: f64,
    pub p50: f64,
    pub p95: f64,
    pub p99: f64,
}

impl Result1 {
    pub fn rate(&self) -> f64 {
        self.acks as f64 / self.secs.max(1e-9)
    }
}

fn request(agent: &str, text: String) -> String {
    json!({"meta": {"agent": agent}, "input": {"text": text}}).to_string()
}

fn clean(dir: &Path) {
    let _ = std::fs::remove_dir_all(dir);
}

/// Runs one case against a fresh data root below `dir`.
pub fn run_case(dir: &Path, design: &str, pool: usize, case: Case, secs: u64) -> Result<Result1, String> {
    let root = dir.join(format!("capacity-{}", std::process::id()));
    clean(&root);
    let mut cfg = SqliteConfig::new(&root);
    match design {
        "a" => {}
        "b-files" => cfg.design = Design::B(SyncMode::Files),
        "b-syncfs" => {
            cfg.design = Design::B(SyncMode::Syncfs);
            cfg.syncfs = Some(SyncfsHook(Arc::new(agent_memory_platform::syncfs)));
        }
        other => return Err(format!("unknown design {other}: a, b-files or b-syncfs")),
    }
    let backend = SqliteBackend::open(cfg).map_err(|e| e.to_string())?;
    let ec = EngineConfig {
        max_open_stores: 256,
        commit_threads: pool,
        // The per-agent limits are raised: the engine default is no limit at all.
        rate_limits: None,
        ..EngineConfig::default()
    };
    let engine = Arc::new(Engine::open(
        ec,
        Arc::new(backend),
        Arc::new(SystemClock),
        Arc::new(SeqIds::new(21)),
    ));
    let agents = match case {
        Case::OneAgent(_) => 1,
        Case::Agents(n) => n,
    };
    for i in 0..agents {
        let made = engine.handle_json(
            &Caller::admin("adm_bench"),
            "AgentCreate",
            &json!({"meta": {}, "input": {"agent_id": format!("agt_cap_{i:04}"), "display_name": format!("capacity {i}")}}).to_string(),
        );
        if !made.ok() {
            return Err(format!("agent create: {:?}", made.raw().error));
        }
    }
    let clients: Vec<usize> = match case {
        Case::OneAgent(c) => (0..c).map(|_| 0).collect(),
        Case::Agents(n) => (0..n).collect(),
    };
    let stop = Arc::new(AtomicBool::new(false));
    let (busy, failed) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
    let lat: Arc<Mutex<Vec<u64>>> = Arc::new(Mutex::new(Vec::new()));
    let start = Instant::now();
    let handles: Vec<_> = clients
        .into_iter()
        .enumerate()
        .map(|(w, a)| {
            let (engine, stop, lat, busy, failed) = (engine.clone(), stop.clone(), lat.clone(), busy.clone(), failed.clone());
            std::thread::spawn(move || {
                let agent = format!("agt_cap_{a:04}");
                let caller = Caller::agent(agent.clone(), format!("dev_cap_{w}"));
                let mut local = Vec::new();
                let mut n = 0u64;
                while !stop.load(Ordering::Relaxed) {
                    n += 1;
                    let req = request(
                        &agent,
                        format!("capacity bench note {w} {n}: the quick brown fox jumps over the lazy dog"),
                    );
                    let t = Instant::now();
                    let r = engine.handle_json(&caller, "Remember", &req);
                    if r.ok() {
                        local.push(t.elapsed().as_micros() as u64);
                    } else if r.code.is_some_and(|c| c.as_str_name().ends_with("BUSY")) {
                        busy.fetch_add(1, Ordering::Relaxed);
                        std::thread::sleep(Duration::from_millis(1));
                    } else {
                        failed.fetch_add(1, Ordering::Relaxed);
                    }
                }
                lat.lock().unwrap_or_else(|e| e.into_inner()).extend(local);
            })
        })
        .collect();
    std::thread::sleep(Duration::from_secs(secs));
    stop.store(true, Ordering::Relaxed);
    for h in handles {
        let _ = h.join();
    }
    let elapsed = start.elapsed().as_secs_f64();
    let micros = std::mem::take(&mut *lat.lock().unwrap_or_else(|e| e.into_inner()));
    let ms: Vec<f64> = micros.iter().map(|u| *u as f64 / 1000.0).collect();
    let res = Result1 {
        acks: micros.len() as u64,
        busy: busy.load(Ordering::Relaxed),
        failed: failed.load(Ordering::Relaxed),
        secs: elapsed,
        p50: pct(&ms, 0.50),
        p95: pct(&ms, 0.95),
        p99: pct(&ms, 0.99),
    };
    drop(engine);
    clean(&root);
    Ok(res)
}

pub fn run(mut it: std::slice::Iter<'_, String>, usage: &str) -> Result<(), String> {
    let mut dir = PathBuf::from("/home/user/bench-data/capacity");
    let (mut secs, mut clients, mut agents, mut pool) = (10u64, 16usize, 100usize, 64usize);
    let mut designs = vec!["a".to_string()];
    let mut cases = vec!["one".to_string(), "many".to_string()];
    while let Some(a) = it.next() {
        let mut val = || it.next().cloned().ok_or_else(|| usage.to_string());
        match a.as_str() {
            "--dir" => dir = PathBuf::from(val()?),
            "--secs" => secs = val()?.parse().map_err(|_| usage.to_string())?,
            "--clients" => clients = val()?.parse().map_err(|_| usage.to_string())?,
            "--agents" => agents = val()?.parse().map_err(|_| usage.to_string())?,
            "--pool" => pool = val()?.parse().map_err(|_| usage.to_string())?,
            "--designs" => designs = val()?.split(',').map(str::to_string).collect(),
            "--cases" => cases = val()?.split(',').map(str::to_string).collect(),
            _ => return Err(usage.to_string()),
        }
    }
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let (p50, p95) = crate::durability::fsync_probe(&dir);
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    println!(
        "# Engine capacity (PROVISIONAL: {cores} cores, bare fdatasync p50 {p50:.2} ms / p95 {p95:.2} ms on this disk; targets are for the reference runner's NVMe, owner decision D2)\n"
    );
    println!(
        "`remember` through `Engine::handle`, rate limits off, commit pool {pool}, {secs} s per cell, data root {}\n",
        dir.display()
    );
    println!("| load | design | acks/s | target | p50 ms | p95 ms | p99 ms | busy | failed |\n| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |");
    for case_name in &cases {
        let case = match case_name.as_str() {
            "one" => Case::OneAgent(clients),
            "many" => Case::Agents(agents),
            other => return Err(format!("unknown case {other}: one or many")),
        };
        for d in &designs {
            match run_case(&dir, d, pool, case, secs) {
                Ok(r) => println!(
                    "| {} | {} | {:.0} | {:.0} | {:.2} | {:.2} | {:.2} | {} | {} |",
                    case.name(),
                    d,
                    r.rate(),
                    case.target(),
                    r.p50,
                    r.p95,
                    r.p99,
                    r.busy,
                    r.failed
                ),
                Err(e) => println!("| {} | {} | refused: {e} | | | | | | |", case.name(), d),
            }
        }
    }
    println!(
        "\nThe disk here is virtual and shared: rates below the target on this VM say what this disk allows (a bare fdatasync of {p50:.2} ms bounds one writer), not what the reference runner will. Re-run there before any budget is accepted."
    );
    Ok(())
}
