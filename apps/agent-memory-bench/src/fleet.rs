//! `agent-memory-bench fleet` (P1b B9; storage §7.2, evaluation §5): many agent stores on one
//! server with a bounded set open.
//!
//! The reference run is 2,000 stores of 10,000 memories with `max_open = 256`, a request mix over
//! the agents with a Zipf distribution at exponents 0.8, 1.0 and 1.2 (S-7 measured hit rates of
//! 45 / 66 / 82 %), and the cost of opening a store measured **cold** (the store's files dropped
//! from the OS page cache with `posix_fadvise(DONTNEED)`) and **warm** separately; it also reports
//! reader opens on hits, descriptors and RSS. It needs about 30 GB of disk without vectors, so the
//! sizes are flags: this VM runs it scaled down, and the report says what it ran.
//!
//! The stores are written through the real engine (agents by `AgentCreate`, memories in batches),
//! lexical only: no model is needed, so vectors are not part of this run (evaluation §5 gives them
//! about 60 GB). The request mix is 90 % `recall` and 10 % `remember`. **Numbers from a shared VM
//! are provisional** (owner decision D2).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use agent_memory_core::model::enums::{Kind, Stage};
use agent_memory_core::ports::{SeqIds, SystemClock};
use agent_memory_core::storage::*;
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_store_sqlite::{store_dir_name, SqliteBackend, SqliteConfig};
use agent_memory_testkit::conformance::mem;
use agent_memory_testkit::latency_store::{query_of, vocabulary, Rng};
use serde_json::json;

use crate::e2e::pct;

/// Sizes and options of a run.
#[derive(Clone)]
pub struct Options {
    pub root: PathBuf,
    pub agents: usize,
    pub memories: usize,
    pub max_open: usize,
    pub requests: usize,
    pub clients: usize,
    pub zipf: Vec<f64>,
    pub cold_sample: usize,
}

fn agent_id(i: usize) -> String {
    format!("agt_fleet_{i:05}")
}

fn display(i: usize) -> String {
    format!("fleet {i}")
}

/// A cumulative distribution of `1 / (rank + 1)^s` over `n` ranks, for sampling.
pub struct Zipf {
    cdf: Vec<f64>,
}

impl Zipf {
    pub fn new(n: usize, s: f64) -> Zipf {
        let mut cdf = Vec::with_capacity(n);
        let mut sum = 0.0;
        for i in 0..n {
            sum += 1.0 / ((i + 1) as f64).powf(s);
            cdf.push(sum);
        }
        for c in &mut cdf {
            *c /= sum;
        }
        Zipf { cdf }
    }

    /// The rank for a uniform `u` in `[0, 1)`.
    pub fn rank(&self, u: f64) -> usize {
        if self.cdf.is_empty() {
            return 0;
        }
        self.cdf.partition_point(|c| *c < u).min(self.cdf.len() - 1)
    }

    /// The hit rate an LRU of `slots` entries would have on an independent-reference stream of
    /// this distribution (Che's approximation: the characteristic time `T` solves
    /// `sum(1 - e^{-p_i T}) = slots`). The measured rate is compared with it.
    pub fn lru_hit_rate(&self, slots: usize) -> f64 {
        let n = self.cdf.len();
        let p: Vec<f64> = (0..n).map(|i| self.cdf[i] - if i == 0 { 0.0 } else { self.cdf[i - 1] }).collect();
        if slots >= n {
            return 1.0;
        }
        let (mut lo, mut hi) = (0.0f64, 1.0f64);
        while p.iter().map(|x| 1.0 - (-x * hi).exp()).sum::<f64>() < slots as f64 {
            hi *= 2.0;
        }
        for _ in 0..80 {
            let mid = (lo + hi) / 2.0;
            if p.iter().map(|x| 1.0 - (-x * mid).exp()).sum::<f64>() < slots as f64 {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        p.iter().map(|x| x * (1.0 - (-x * lo).exp())).sum()
    }
}

/// The backend the engine opens stores through, counting and timing every open (the store
/// manager's misses).
struct Counting {
    inner: Arc<SqliteBackend>,
    opens: AtomicU64,
    open_us: Mutex<Vec<u64>>,
}

impl Backend for Counting {
    fn capabilities(&self) -> Capabilities {
        self.inner.capabilities()
    }

    fn registry(&self) -> &dyn Registry {
        self.inner.registry()
    }

    fn open(&self, id: &StoreId) -> Result<Arc<dyn Store>, StoreError> {
        let t = Instant::now();
        let r = self.inner.open(id);
        self.opens.fetch_add(1, Ordering::Relaxed);
        self.open_us
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(t.elapsed().as_micros() as u64);
        r
    }

    fn create(&self, spec: &NewStore) -> Result<StoreId, StoreError> {
        self.inner.create(spec)
    }

    fn archive(&self, id: &StoreId, mode: ArchiveMode) -> Result<(), StoreError> {
        self.inner.archive(id, mode)
    }

    fn pending_migrations(&self, after: Option<&AgentId>, limit: u32) -> Result<Vec<AgentId>, StoreError> {
        self.inner.pending_migrations(after, limit)
    }
}

impl Counting {
    fn reset(&self) {
        self.opens.store(0, Ordering::Relaxed);
        self.open_us.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

fn open_files() -> usize {
    std::fs::read_dir("/proc/self/fd").map(|d| d.count()).unwrap_or(0)
}

fn rss_mib() -> f64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| s.lines().find_map(|l| l.strip_prefix("VmRSS:").map(str::to_string)))
        .and_then(|l| l.split_whitespace().next().and_then(|n| n.parse::<f64>().ok()))
        .map_or(0.0, |kb| kb / 1024.0)
}

fn data_root(o: &Options) -> PathBuf {
    o.root.join("data")
}

fn engine_over(o: &Options, populate: bool) -> Result<(Arc<Engine>, Arc<Counting>), String> {
    let mut cfg = SqliteConfig::new(data_root(o));
    cfg.anon_temp = Some(agent_memory_store_sqlite::AnonTempHook(Arc::new(
        agent_memory_platform::open_anonymous_temp,
    )));
    if populate {
        // Population is a load, not the measurement: no fsync per batch.
        cfg.durability = agent_memory_store_sqlite::Durability::Normal;
    }
    let inner = Arc::new(SqliteBackend::open(cfg).map_err(|e| e.to_string())?);
    let counting = Arc::new(Counting {
        inner,
        opens: AtomicU64::new(0),
        open_us: Mutex::new(Vec::new()),
    });
    let ec = EngineConfig {
        max_open_stores: if populate { 32 } else { o.max_open },
        rate_limits: None,
        ..EngineConfig::default()
    };
    let engine = Engine::open(ec, counting.clone(), Arc::new(SystemClock), Arc::new(SeqIds::new(31)));
    Ok((Arc::new(engine), counting))
}

/// Writes the fleet once (a marker says it is there).
fn populate(o: &Options, reuse: bool) -> Result<(), String> {
    let marker = o.root.join(format!("populated-{}x{}", o.agents, o.memories));
    if marker.exists() && reuse {
        println!("reusing the populated fleet at {}\n", o.root.display());
        return Ok(());
    }
    let _ = std::fs::remove_dir_all(&o.root);
    std::fs::create_dir_all(&o.root).map_err(|e| e.to_string())?;
    let (engine, _) = engine_over(o, true)?;
    let vocab = vocabulary();
    let t = Instant::now();
    for i in 0..o.agents {
        let made = engine.handle_json(
            &Caller::admin("adm_bench"),
            "AgentCreate",
            &json!({"meta": {}, "input": {"agent_id": agent_id(i), "display_name": display(i)}}).to_string(),
        );
        if !made.ok() {
            return Err(format!("agent create: {:?}", made.raw().error));
        }
        let store = engine
            .store(&agent_id(i))
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("no store for {}", agent_id(i)))?;
        let ids = SeqIds::new(1000 + i as u64);
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15 ^ (i as u64 + 1).wrapping_mul(0x100_0000_01b3));
        let mut done = 0;
        while done < o.memories {
            let end = (done + 2_000).min(o.memories);
            let mut w = store.write(WriteOpts { background: true }).map_err(|e| e.to_string())?;
            let rows: Vec<_> = (done..end)
                .map(|k| {
                    let words: Vec<&str> = (0..12).map(|_| vocab[rng.zipf(vocab.len())].as_str()).collect();
                    let mut m = mem(&ids, &words.join(" "), Kind::Fact, 1_000 + k as i64);
                    m.memory.stage = Stage::Consolidated;
                    m
                })
                .collect();
            w.insert_memories(&rows).map_err(|e| e.to_string())?;
            // C7a: indexed as the pipeline's round would (the store queues new memories).
            w.index_pending(u32::MAX).map_err(|e| e.to_string())?;
            w.commit().map_err(|e| e.to_string())?;
            done = end;
        }
        if (i + 1) % 50 == 0 || i + 1 == o.agents {
            println!("  populated {} of {} stores ({:?})", i + 1, o.agents, t.elapsed());
        }
    }
    engine.store_manager().close_all();
    drop(engine);
    std::fs::write(&marker, "ok").map_err(|e| e.to_string())?;
    Ok(())
}

fn store_files(o: &Options, i: usize) -> Vec<PathBuf> {
    let dir = data_root(o).join("agents").join(store_dir_name(&agent_id(i), &display(i)));
    ["memory.db", "memory.db-wal", "memory.db-shm"]
        .iter()
        .map(|f| dir.join(f))
        .filter(|p| p.exists())
        .collect()
}

fn recall(engine: &Engine, agent: &str, query: String) -> bool {
    let req = json!({"meta": {"agent": agent}, "input": {"query": query}}).to_string();
    engine
        .handle_json(&Caller::agent(agent.to_string(), "dev_fleet"), "Recall", &req)
        .ok()
}

fn remember(engine: &Engine, agent: &str, n: u64) -> bool {
    let text = format!("fleet bench note {n} the quick brown fox jumps over the lazy dog");
    let req = json!({"meta": {"agent": agent}, "input": {"text": text}}).to_string();
    engine
        .handle_json(&Caller::agent(agent.to_string(), "dev_fleet"), "Remember", &req)
        .ok()
}

/// One Zipf run: `requests` over `clients` threads after an unmeasured warm-up of two cache fills.
fn zipf_run(o: &Options, s: f64) -> Result<String, String> {
    let (engine, counting) = engine_over(o, false)?;
    let z = Arc::new(Zipf::new(o.agents, s));
    let vocab = Arc::new(vocabulary());
    let go = |count: usize, record: bool| -> (Vec<f64>, u64) {
        let lat = Arc::new(Mutex::new(Vec::new()));
        let failed = Arc::new(AtomicU64::new(0));
        let next = Arc::new(AtomicU64::new(0));
        let hs: Vec<_> = (0..o.clients)
            .map(|c| {
                let (engine, z, vocab, lat, failed, next) =
                    (engine.clone(), z.clone(), vocab.clone(), lat.clone(), failed.clone(), next.clone());
                std::thread::spawn(move || {
                    let mut rng = Rng(0xdead_beef_cafe_f00d ^ (c as u64 + 1).wrapping_mul(0x9e37_79b9));
                    let mut local = Vec::new();
                    loop {
                        let n = next.fetch_add(1, Ordering::Relaxed);
                        if n as usize >= count {
                            break;
                        }
                        let u = (rng.step() >> 11) as f64 / (1u64 << 53) as f64;
                        let agent = agent_id(z.rank(u));
                        let t = Instant::now();
                        let ok = if rng.below(10) == 0 {
                            remember(&engine, &agent, n)
                        } else {
                            recall(&engine, &agent, query_of(&vocab, &mut rng, 3))
                        };
                        if ok {
                            local.push(t.elapsed().as_secs_f64() * 1000.0);
                        } else {
                            failed.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    if record {
                        lat.lock().unwrap_or_else(|e| e.into_inner()).extend(local);
                    }
                })
            })
            .collect();
        for h in hs {
            let _ = h.join();
        }
        let v = std::mem::take(&mut *lat.lock().unwrap_or_else(|e| e.into_inner()));
        (v, failed.load(Ordering::Relaxed))
    };
    go(o.max_open * 2, false);
    counting.reset();
    let t = Instant::now();
    let (lat, failed) = go(o.requests, true);
    let secs = t.elapsed().as_secs_f64();
    let opens = counting.opens.load(Ordering::Relaxed);
    let mut opens_us: Vec<f64> = counting
        .open_us
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .map(|u| *u as f64 / 1000.0)
        .collect();
    opens_us.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let hit = 1.0 - opens as f64 / o.requests as f64;
    let line = format!(
        "| {s:.1} | {:.0} % | {:.0} % | {opens} | {:.2} | {:.2} | {:.2} | {:.2} | {:.0} | {:.1} | {} | {} |",
        hit * 100.0,
        z.lru_hit_rate(o.max_open) * 100.0,
        pct(&opens_us, 0.5),
        pct(&opens_us, 0.95),
        pct(&lat, 0.5),
        pct(&lat, 0.95),
        o.requests as f64 / secs,
        rss_mib(),
        open_files(),
        failed
    );
    engine.store_manager().close_all();
    Ok(line)
}

/// Cold and warm opens of `sample` stores spread over the fleet.
fn cold_warm(o: &Options) -> Result<String, String> {
    let (engine, _) = engine_over(o, false)?;
    let vocab = vocabulary();
    let mut rng = Rng(0x5eed);
    let n = o.cold_sample.min(o.agents);
    if n == 0 {
        return Ok("cold_sample=0 (skipped)\n".into());
    }
    let picks: Vec<usize> = (0..n).map(|k| k * o.agents / n).collect();
    let (mut cold, mut warm, mut cold_q, mut warm_q) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut dropped = 0;
    for &i in &picks {
        let agent = agent_id(i);
        // Warm: the files were just read, so they are in the page cache; only the handle is new.
        let files = store_files(o, i);
        for f in &files {
            let _ = std::fs::read(f);
        }
        engine.store_manager().forget(&agent);
        let t = Instant::now();
        engine.store(&agent).map_err(|e| e.to_string())?;
        warm.push(t.elapsed().as_secs_f64() * 1000.0);
        let t = Instant::now();
        recall(&engine, &agent, query_of(&vocab, &mut rng, 3));
        warm_q.push(t.elapsed().as_secs_f64() * 1000.0);
        // Cold: closed, every file dropped from the page cache, then the open and a first query.
        engine.store_manager().forget(&agent);
        dropped += files.iter().filter(|f| agent_memory_platform::fadvise_dontneed(f)).count();
        let t = Instant::now();
        engine.store(&agent).map_err(|e| e.to_string())?;
        cold.push(t.elapsed().as_secs_f64() * 1000.0);
        let t = Instant::now();
        recall(&engine, &agent, query_of(&vocab, &mut rng, 3));
        cold_q.push(t.elapsed().as_secs_f64() * 1000.0);
        engine.store_manager().forget(&agent);
    }
    let row = |name: &str, v: &[f64], q: &[f64]| {
        format!(
            "| {name} | {} | {:.2} | {:.2} | {:.2} | {:.2} | {:.2} |",
            v.len(),
            pct(v, 0.5),
            pct(v, 0.95),
            v.iter().cloned().fold(0.0, f64::max),
            pct(q, 0.5),
            pct(q, 0.95)
        )
    };
    let mut out = String::from("| open | n | open p50 ms | open p95 ms | open max ms | first recall p50 ms | first recall p95 ms |\n| --- | ---: | ---: | ---: | ---: | ---: | ---: |\n");
    out.push_str(&row("warm (files in the page cache)", &warm, &warm_q));
    out.push('\n');
    out.push_str(&row("cold (files dropped, DONTNEED)", &cold, &cold_q));
    out.push_str(&format!(
        "\n\n{dropped} file drops took effect of {} attempted (a drop that cannot be made leaves the open warm; see the cold/warm gap).\n",
        picks.len() * 3
    ));
    Ok(out)
}

pub fn run(mut it: std::slice::Iter<'_, String>, usage: &str) -> Result<(), String> {
    let mut o = Options {
        root: PathBuf::from("/home/user/bench-data/fleet"),
        agents: 2_000,
        memories: 10_000,
        max_open: 256,
        requests: 20_000,
        clients: 4,
        zipf: vec![0.8, 1.0, 1.2],
        cold_sample: 100,
    };
    let (mut reuse, mut keep) = (false, false);
    while let Some(a) = it.next() {
        let mut val = || it.next().cloned().ok_or_else(|| usage.to_string());
        match a.as_str() {
            "--root" => o.root = PathBuf::from(val()?),
            "--agents" => o.agents = val()?.parse().map_err(|_| usage.to_string())?,
            "--memories" => o.memories = val()?.parse().map_err(|_| usage.to_string())?,
            "--max-open" => o.max_open = val()?.parse().map_err(|_| usage.to_string())?,
            "--requests" => o.requests = val()?.parse().map_err(|_| usage.to_string())?,
            "--clients" => o.clients = val()?.parse().map_err(|_| usage.to_string())?,
            "--cold" => o.cold_sample = val()?.parse().map_err(|_| usage.to_string())?,
            "--zipf" => {
                o.zipf = val()?
                    .split(',')
                    .map(|s| s.parse().map_err(|_| usage.to_string()))
                    .collect::<Result<_, _>>()?
            }
            "--reuse" => reuse = true,
            "--keep" => keep = true,
            _ => return Err(usage.to_string()),
        }
    }
    if o.agents == 0 || o.memories == 0 || o.max_open == 0 || o.requests == 0 || o.clients == 0 {
        return Err(usage.to_string());
    }
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    let est_gb = o.agents as f64 * o.memories as f64 * 1.5e3 / 1e9;
    println!(
        "# Fleet bench (PROVISIONAL: shared VM, {cores} cores, owner decision D2)\n\n{} stores of {} memories, max_open {}, {} requests per exponent over {} clients (90 % recall, 10 % remember), lexical only, data root {} (about {est_gb:.1} GB of store files at this size; the reference run needs 30 GB)\n",
        o.agents,
        o.memories,
        o.max_open,
        o.requests,
        o.clients,
        o.root.display()
    );
    populate(&o, reuse)?;
    println!("## Request mix by Zipf exponent\n");
    println!("| s | hit rate | LRU model | opens | open p50 ms | open p95 ms | request p50 ms | request p95 ms | req/s | RSS MiB | open fds | failed |\n| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |");
    for &s in &o.zipf {
        println!("{}", zipf_run(&o, s)?);
    }
    println!("\nThe LRU model column is the hit rate an LRU of max_open entries has on this distribution (Che's approximation); S-7 measured 45 / 66 / 82 % at 0.8 / 1.0 / 1.2 over 2,000 stores and 256 slots.\n");
    println!(
        "## Cold and warm opens ({} stores spread over the fleet)\n",
        o.cold_sample.min(o.agents)
    );
    println!("{}", cold_warm(&o)?);
    if !keep && !reuse {
        let _ = std::fs::remove_dir_all(Path::new(&o.root));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zipf_ranks_follow_the_exponent_and_the_model_matches_s7() {
        let z = Zipf::new(2_000, 1.0);
        assert_eq!(z.rank(0.0), 0);
        assert_eq!(z.rank(0.999_999), 1_999);
        // S-7 measured 45 / 66 / 82 % at 0.8 / 1.0 / 1.2 over 2,000 stores and 256 slots.
        for (s, want) in [(0.8, 0.45), (1.0, 0.66), (1.2, 0.82)] {
            let got = Zipf::new(2_000, s).lru_hit_rate(256);
            assert!((got - want).abs() < 0.08, "s={s}: model {got:.3}, S-7 {want}");
        }
        assert_eq!(Zipf::new(10, 1.0).lru_hit_rate(10), 1.0);
    }
}
