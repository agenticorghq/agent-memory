//! `agent-memory-bench durability`: the durable-commit decision bench (storage §7.3, evaluation §5).
//!
//! The same workloads against design A (`FULL` commits on a commit pool of 16, 32 and 64) and design
//! B (the WAL-sync stage, `files` and `syncfs` modes), through the real writer lanes and SQLite
//! stores on a data root on a real disk:
//!
//! - **one agent**, 16 concurrent writers, closed loop;
//! - **100 agents**, one writer each (one write at a time), closed loop;
//! - **100 agents, open loop** at the nominal 2,000 acks/s (20/s each), latency counted from the
//!   scheduled arrival so queueing shows.
//!
//! B becomes the default only with ≥ 25 % more acks/s within the ack p95 budget (10 ms at 100 agents),
//! or a ≥ 25 % lower ack p95 at the same offered load, in the 100-agent case, with no loss in the
//! one-agent case. **Numbers from a shared VM are provisional** (owner decision D2): A stays the
//! default whatever B measures there.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent_memory_core::model::enums::Kind;
use agent_memory_core::ports::SeqIds;
use agent_memory_core::runtime::commit_pool::CommitPool;
use agent_memory_core::runtime::lanes::{Lanes, Priority};
use agent_memory_core::storage::*;
use agent_memory_store_sqlite::{store_dir_name, Design, SqliteBackend, SqliteConfig, SqliteStore, SyncMode, SyncfsHook};
use agent_memory_testkit::conformance::mem;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Cand {
    A(usize),
    BFiles,
    BSyncfs,
}

impl Cand {
    fn name(self) -> String {
        match self {
            Cand::A(n) => format!("A pool {n}"),
            Cand::BFiles => "B files".into(),
            Cand::BSyncfs => "B syncfs".into(),
        }
    }
}

#[derive(Clone, Copy)]
enum Load {
    /// One agent, this many writers, closed loop.
    OneAgent(usize),
    /// This many agents, one writer each, closed loop.
    Agents(usize),
    /// This many agents at `rate` acks/s in total, open loop.
    Open(usize, f64),
}

impl Load {
    fn name(self) -> String {
        match self {
            Load::OneAgent(w) => format!("1 agent, {w} writers"),
            Load::Agents(n) => format!("{n} agents, closed loop"),
            Load::Open(n, r) => format!("{n} agents, open loop {r:.0}/s"),
        }
    }
}

#[derive(Debug, Clone, Default)]
struct Result1 {
    acks: u64,
    secs: f64,
    p50: f64,
    p95: f64,
    p99: f64,
    batches: u64,
    syncs: u64,
    max_covered: u64,
}

impl Result1 {
    fn rate(&self) -> f64 {
        self.acks as f64 / self.secs
    }
}

fn pct(v: &mut [u64], p: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_unstable();
    v[((v.len() as f64 * p) as usize).min(v.len() - 1)] as f64 / 1000.0
}

/// Empties a data root that is a mount point (its `lost+found` stays).
fn clean_root(root: &Path) {
    if let Ok(rd) = std::fs::read_dir(root) {
        for e in rd.flatten() {
            if e.file_name() != "lost+found" {
                let p = e.path();
                let _ = if p.is_dir() {
                    std::fs::remove_dir_all(&p)
                } else {
                    std::fs::remove_file(&p)
                };
            }
        }
    }
}

fn run_one(dir: &Path, fs_root: bool, cand: Cand, load: Load, secs: u64, syncfs: &SyncfsHook) -> Result<Result1, String> {
    // With `--fs-root` the data root is `dir` itself, a mount point (design B's `syncfs` mode only
    // runs on a data root that is the root of its own file system).
    let root = if fs_root {
        dir.to_path_buf()
    } else {
        dir.join(format!("run-{}", std::process::id()))
    };
    clean_root(&root);
    let mut cfg = SqliteConfig::new(&root);
    let pool = match cand {
        Cand::A(n) => n,
        _ => 64,
    };
    match cand {
        Cand::A(_) => {}
        Cand::BFiles => cfg.design = Design::B(SyncMode::Files),
        Cand::BSyncfs => {
            cfg.design = Design::B(SyncMode::Syncfs);
            cfg.syncfs = Some(syncfs.clone());
        }
    }
    let backend = SqliteBackend::open(cfg.clone()).map_err(|e| e.to_string())?;
    let agents = match load {
        Load::OneAgent(_) => 1,
        Load::Agents(n) | Load::Open(n, _) => n,
    };
    let cfg = Arc::new(cfg);
    let mut stores: Vec<(String, Arc<SqliteStore>)> = Vec::new();
    for i in 0..agents {
        let agent = format!("agt_{i:03}");
        let id = backend
            .create(&NewStore {
                store_id: format!("st-{i}"),
                agent: agent.clone(),
                display_name: agent.clone(),
                settings: vec![],
                created_at: 0,
            })
            .map_err(|e| e.to_string())?;
        let path = root.join("agents").join(store_dir_name(&agent, &agent)).join("memory.db");
        let s = SqliteStore::open(cfg.clone(), path, id, agent.clone(), 0).map_err(|e| e.to_string())?;
        stores.push((agent, Arc::new(s)));
    }
    let lanes = Arc::new(Lanes::new(4096, 64, Arc::new(CommitPool::new(pool))));
    let stop = Arc::new(AtomicBool::new(false));
    let lat: Arc<Mutex<Vec<u64>>> = Arc::new(Mutex::new(Vec::new()));
    let start = Instant::now();
    let mut handles = Vec::new();
    let writers: Vec<(usize, usize)> = match load {
        Load::OneAgent(w) => (0..w).map(|t| (0, t)).collect(),
        Load::Agents(n) | Load::Open(n, _) => (0..n).map(|a| (a, 0)).collect(),
    };
    for (w, (a, t)) in writers.into_iter().enumerate() {
        let (agent, store) = stores[a].clone();
        let (lanes, stop, lat) = (lanes.clone(), stop.clone(), lat.clone());
        handles.push(std::thread::spawn(move || {
            let ids = SeqIds::new(1 + w as u64 * 7919 + t as u64);
            let mut local = Vec::new();
            let mut n = 0u64;
            let period = match load {
                Load::Open(agents, rate) => Some(Duration::from_secs_f64(agents as f64 / rate)),
                _ => None,
            };
            // Open loop: arrivals at fixed times, phase-shifted across agents.
            let mut due = start + period.map(|p| p.mul_f64(a as f64 / 100.0)).unwrap_or_default();
            while !stop.load(Ordering::Relaxed) {
                let began = match period {
                    Some(p) => {
                        let now = Instant::now();
                        if due > now {
                            std::thread::sleep(due - now);
                        }
                        let scheduled = due;
                        due += p;
                        scheduled
                    }
                    None => Instant::now(),
                };
                n += 1;
                let m = mem(&ids, &format!("bench memory {w} {n} the quick brown fox"), Kind::Fact, 0);
                let s: Arc<dyn Store> = store.clone();
                let r = lanes.submit(&agent, s, Priority::Ack, move |txn| {
                    txn.insert_memories(&[m])?;
                    Ok(())
                });
                if r.is_ok() {
                    local.push(began.elapsed().as_micros() as u64);
                }
            }
            lat.lock().unwrap_or_else(|e| e.into_inner()).extend(local);
        }));
    }
    std::thread::sleep(Duration::from_secs(secs));
    stop.store(true, Ordering::Relaxed);
    for h in handles {
        let _ = h.join();
    }
    let elapsed = start.elapsed().as_secs_f64();
    let mut v = std::mem::take(&mut *lat.lock().unwrap_or_else(|e| e.into_inner()));
    let (mut syncs, mut covered) = (0, 0);
    for (_, s) in &stores {
        if let Some(st) = s.wal_stage() {
            syncs += st.stats.syncs.load(Ordering::Relaxed);
            covered = covered.max(st.stats.max_covered.load(Ordering::Relaxed));
        }
    }
    let res = Result1 {
        acks: v.len() as u64,
        secs: elapsed,
        p50: pct(&mut v, 0.50),
        p95: pct(&mut v, 0.95),
        p99: pct(&mut v, 0.99),
        batches: lanes.stats().batches,
        syncs,
        max_covered: covered,
    };
    drop(stores);
    drop(backend);
    clean_root(&root);
    if !fs_root {
        let _ = std::fs::remove_dir_all(&root);
    }
    Ok(res)
}

/// A fresh process' fsync cost on this disk, for the report: the p50/p95 of 200 `fdatasync`s of a
/// 4 KiB append (the bare floor the designs are bounded by).
pub(crate) fn fsync_probe(dir: &Path) -> (f64, f64) {
    use std::io::Write;
    let p = dir.join("fsync-probe");
    let mut f = std::fs::File::create(&p).unwrap();
    let mut v = Vec::new();
    for _ in 0..200 {
        f.write_all(&[7u8; 4096]).unwrap();
        let t = Instant::now();
        f.sync_data().unwrap();
        v.push(t.elapsed().as_micros() as u64);
    }
    let _ = std::fs::remove_file(&p);
    (pct(&mut v.clone(), 0.5), pct(&mut v, 0.95))
}

pub fn run(mut it: std::slice::Iter<'_, String>, usage: &str) -> Result<(), String> {
    let mut dir = PathBuf::from("/home/user/bench-data/durability");
    let mut secs = 8u64;
    let mut with_syncfs = true;
    let mut json_out: Option<PathBuf> = None;
    let mut fs_root = false;
    while let Some(a) = it.next() {
        let mut val = || it.next().cloned().ok_or_else(|| usage.to_string());
        match a.as_str() {
            "--dir" => dir = PathBuf::from(val()?),
            "--secs" => secs = val()?.parse().map_err(|_| usage.to_string())?,
            "--no-syncfs" => with_syncfs = false,
            "--fs-root" => fs_root = true,
            "--json" => json_out = Some(PathBuf::from(val()?)),
            _ => return Err(usage.to_string()),
        }
    }
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let syncfs = SyncfsHook(Arc::new(agent_memory_platform::syncfs));
    let (p50, p95) = fsync_probe(&dir);
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    let mut out = String::new();
    out.push_str(&format!(
        "# Durable-commit decision bench (PROVISIONAL: shared VM, {cores} cores, owner decision D2)\n\ndata root {}; bare fdatasync p50 {p50:.2} ms, p95 {p95:.2} ms; {secs} s per cell\n\n",
        dir.display()
    ));
    let mut cands = vec![Cand::A(16), Cand::A(32), Cand::A(64), Cand::BFiles];
    if with_syncfs {
        cands.push(Cand::BSyncfs);
    }
    let loads = [Load::OneAgent(16), Load::Agents(100), Load::Open(100, 2000.0)];
    let mut table: Vec<(Load, Cand, Option<Result1>, String)> = Vec::new();
    for load in loads {
        out.push_str(&format!(
            "## {}\n\n| design | acks/s | p50 ms | p95 ms | p99 ms | batches | WAL syncs | max batches per sync |\n| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |\n",
            load.name()
        ));
        for c in &cands {
            match run_one(&dir, fs_root, *c, load, secs, &syncfs) {
                Ok(r) => {
                    out.push_str(&format!(
                        "| {} | {:.0} | {:.2} | {:.2} | {:.2} | {} | {} | {} |\n",
                        c.name(),
                        r.rate(),
                        r.p50,
                        r.p95,
                        r.p99,
                        r.batches,
                        r.syncs,
                        r.max_covered
                    ));
                    table.push((load, *c, Some(r), String::new()));
                }
                Err(e) => {
                    out.push_str(&format!("| {} | refused: {e} | | | | | | |\n", c.name()));
                    table.push((load, *c, None, e));
                }
            }
        }
        out.push('\n');
    }
    // The decision rule (storage §7.3).
    let get = |load_idx: usize, pred: &dyn Fn(Cand) -> bool| -> Vec<(Cand, Result1)> {
        table
            .iter()
            .filter(|(l, c, r, _)| {
                r.is_some()
                    && pred(*c)
                    && matches!(
                        (l, loads[load_idx]),
                        (Load::OneAgent(_), Load::OneAgent(_)) | (Load::Agents(_), Load::Agents(_)) | (Load::Open(..), Load::Open(..))
                    )
            })
            .map(|(_, c, r, _)| (*c, r.clone().unwrap_or_default()))
            .collect()
    };
    let is_a = |c: Cand| matches!(c, Cand::A(_));
    let is_b = |c: Cand| !matches!(c, Cand::A(_));
    let best_a_closed = get(1, &is_a).into_iter().map(|x| x.1).max_by(|a, b| a.rate().total_cmp(&b.rate()));
    let best_b_closed = get(1, &is_b).into_iter().max_by(|a, b| a.1.rate().total_cmp(&b.1.rate()));
    let best_a_open = get(2, &is_a).into_iter().map(|x| x.1).min_by(|a, b| a.p95.total_cmp(&b.p95));
    let best_b_open = get(2, &is_b).into_iter().min_by(|a, b| a.1.p95.total_cmp(&b.1.p95));
    let one_a = get(0, &is_a).into_iter().map(|x| x.1).max_by(|a, b| a.rate().total_cmp(&b.rate()));
    let one_b = get(0, &is_b).into_iter().max_by(|a, b| a.1.rate().total_cmp(&b.1.rate()));
    out.push_str("## Decision (storage §7.3)\n\n");
    let mut wins = false;
    if let (Some(a), Some((bc, b))) = (&best_a_closed, &best_b_closed) {
        let gain = b.rate() / a.rate() - 1.0;
        let within = b.p95 <= 10.0;
        out.push_str(&format!(
            "- 100 agents, closed loop: best B ({}) {:.0} acks/s vs best A {:.0}: {:+.0} %, B's ack p95 {:.2} ms (budget 10 ms): {}\n",
            bc.name(),
            b.rate(),
            a.rate(),
            gain * 100.0,
            b.p95,
            if gain >= 0.25 && within {
                "meets the throughput rule"
            } else {
                "does not meet the throughput rule"
            }
        ));
        wins |= gain >= 0.25 && within;
    }
    if let (Some(a), Some((bc, b))) = (&best_a_open, &best_b_open) {
        let drop = 1.0 - b.p95 / a.p95;
        out.push_str(&format!(
            "- 100 agents, open loop 2,000/s: best B ({}) ack p95 {:.2} ms vs best A {:.2} ms: {:+.0} %: {}\n",
            bc.name(),
            b.p95,
            a.p95,
            -drop * 100.0,
            if drop >= 0.25 {
                "meets the latency rule"
            } else {
                "does not meet the latency rule"
            }
        ));
        wins |= drop >= 0.25;
    }
    let mut one_ok = true;
    if let (Some(a), Some((bc, b))) = (&one_a, &one_b) {
        one_ok = b.rate() >= a.rate() * 0.98 && b.p95 <= a.p95 * 1.02;
        out.push_str(&format!(
            "- one agent: best B ({}) {:.0} acks/s, p95 {:.2} ms vs best A {:.0}, {:.2} ms: {}\n",
            bc.name(),
            b.rate(),
            b.p95,
            a.rate(),
            a.p95,
            if one_ok { "no loss" } else { "a loss" }
        ));
    }
    out.push_str(&format!(
        "\n**On this shared VM: {}. These numbers are provisional (owner decision D2: the decision needs the 8-core NVMe reference runner); design A stays the default.**\n",
        if wins && one_ok { "B meets the decision rule" } else { "B does not meet the decision rule" }
    ));
    print!("{out}");
    if let Some(p) = json_out {
        std::fs::write(&p, &out).map_err(|e| e.to_string())?;
    }
    Ok(())
}
