//! P1a A2 through the server: the stages run on the worker pool after the acknowledgement, with
//! the stage timings of ingestion §3.3 at nominal load; the agent's write bucket answers `busy`
//! over the wire with the time to retry; lanes stay responsive while the pipeline works.
#![forbid(unsafe_code)]

mod support;

use std::time::{Duration, Instant};

use support::*;

fn stage_of(w: &World, r: &str) -> String {
    let got = w.cli(&["get", r, "--format", "json"]);
    let text = got.out;
    let at = text.find("\"stage\":\"").map(|i| i + 9).unwrap_or(0);
    text[at..].split('"').next().unwrap_or("").to_string()
}

#[test]
fn memories_reach_consolidated_within_the_stage_budget_at_nominal_load() {
    let w = World::start(Opts {
        backend: agent_memory_server::runtime::BackendChoice::Sqlite,
        ..Opts::default()
    });
    w.init_agent("nominal");
    // Nominal load is 20 memories/s per agent: 60 memories in about 3 s. The CLI in process is
    // slower than that, so this is at or above nominal.
    let started = Instant::now();
    let mut last = String::new();
    let mut acked = Vec::new();
    for i in 0..60 {
        let t = Instant::now();
        let r = w.cli(&["remember", &format!("Nominal load memory number {i} about the nightly build")]);
        assert_eq!(r.code, 0, "{}", r.all());
        acked.push(t.elapsed());
        last = r.written_ref();
    }
    let written_in = started.elapsed();
    // The last one settles within the budget of ingestion §3.3 (consolidated ≤ 10 s after ack).
    let ack_at = Instant::now();
    let mut stage = String::new();
    while ack_at.elapsed() < Duration::from_secs(10) {
        stage = stage_of(&w, &last);
        if stage == "consolidated" {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(stage, "consolidated", "after {:?}", ack_at.elapsed());
    println!(
        "60 acks in {written_in:?}; the last memory consolidated {:?} after its ack",
        ack_at.elapsed()
    );
    acked.sort();
    println!("ack (CLI in process, SQLite): p50 {:?} p95 {:?}", acked[30], acked[56]);
}

#[test]
fn the_write_bucket_answers_busy_over_the_wire_with_the_time_to_retry() {
    let w = World::new();
    w.init_agent("limited");
    // The agent bucket holds a burst of 200 writes and refills at 20 a second (ingestion §3.5); the
    // light CLI sends no session, so the agent's bucket is the one that runs out.
    let mut busy_at = None;
    for i in 0..600 {
        let r = w.cli(&["remember", &format!("A burst memory number {i} for the bucket")]);
        if r.code != 0 {
            busy_at = Some((i, r));
            break;
        }
    }
    let (i, r) = busy_at.expect("the agent bucket ran out");
    assert!((195..=400).contains(&i), "the burst of 200 ended at {i}");
    let text = r.all();
    assert!(text.contains("busy"), "{text}");
    assert!(text.contains("retry"), "the answer says when to come back: {text}");
}

fn rss_kb() -> u64 {
    let s = std::fs::read_to_string("/proc/self/status").unwrap();
    s.lines()
        .find(|l| l.starts_with("VmRSS:"))
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|n| n.parse().ok())
        .unwrap()
}

/// Audit finding 2: calls that are not authorized for an agent queue no pipeline work and leave
/// nothing behind, however long the agent names they send.
#[test]
fn unauthenticated_calls_with_huge_agent_names_are_not_retained() {
    use agent_memory_proto::v1;
    let w = World::new();
    let before = rss_kb();
    let mut c = Raw::connect(&w.sock);
    c.send(&[preface(), hello(None)].concat());
    let _ = c.recv(Duration::from_secs(10)).unwrap();
    for i in 1..=100u64 {
        let meta = v1::RequestMeta {
            agent: format!("{i:08}{}", "x".repeat(1 << 20)),
            render: Some(v1::Render::None as i32),
            ..Default::default()
        };
        c.send(&call_frame(i, &method("Recall"), request(meta, &v1::RecallInput::default())));
        let r = c.recv(Duration::from_secs(10)).unwrap();
        assert_ne!(result_of(&r).code, 0);
    }
    drop(c);
    std::thread::sleep(Duration::from_millis(500));
    let grown = rss_kb().saturating_sub(before) / 1024;
    assert!(grown < 60, "100 MiB of agent names left {grown} MB resident");
}

/// SC-8: a graceful shutdown under load loses no acknowledged write, leaves no job leased and
/// checkpoints every open store (the WAL is empty).
#[test]
fn graceful_shutdown_under_load_loses_nothing_and_checkpoints() {
    use agent_memory_core::storage::{Backend, MemoryFilter, MemoryQuery};
    use agent_memory_store_sqlite::{SqliteBackend, SqliteConfig};
    let mut w = World::start(Opts {
        backend: agent_memory_server::runtime::BackendChoice::Sqlite,
        ..Opts::default()
    });
    w.init_agent("shutdown");
    let mut refs = Vec::new();
    for i in 0..80 {
        let r = w.cli(&["remember", &format!("Shutdown load memory number {i} about the release train")]);
        assert_eq!(r.code, 0, "{}", r.all());
        refs.push(r.written_ref());
    }
    // Stop with the pipeline mid-flight: the workers finish their rounds, leases are released.
    w.stop();
    let wal_bytes: u64 = std::fs::read_dir(w.layout.root.join("agents"))
        .unwrap()
        .flatten()
        .flat_map(|d| std::fs::read_dir(d.path()).unwrap().flatten())
        .filter(|f| f.file_name().to_string_lossy().ends_with("-wal"))
        .map(|f| f.metadata().unwrap().len())
        .sum();
    assert_eq!(wal_bytes, 0, "every open store was checkpointed (TRUNCATE)");
    let backend = SqliteBackend::open(SqliteConfig::new(w.layout.root.clone())).unwrap();
    let rec = backend
        .registry()
        .stores(None, 10)
        .unwrap()
        .into_iter()
        .find(|r| r.display_name.contains("shutdown"))
        .unwrap();
    let store = backend.open(&rec.id).unwrap();
    let r = store.read().unwrap();
    for x in &refs {
        assert_eq!(r.by_ref(x).unwrap().len(), 1, "{x} survived");
    }
    let depth = r.pipeline_depth().unwrap();
    assert_eq!(depth.leased_jobs, 0, "no lease is left: {depth:?}");
    let mut q = MemoryQuery::new(MemoryFilter::current(i64::MAX / 2));
    q.limit = 1000;
    assert_eq!(r.query(&q).unwrap().total, 80);
}
