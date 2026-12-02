//! Part 3: write concurrency through writer lanes with group commit (storage §7.3).
//!
//! A lane is a queue per open store; a shared pool of writer threads runs lanes, at most one thread
//! per lane at a time. A lane thread drains up to 64 operations (256 KiB), runs them in one
//! transaction with a SAVEPOINT each (the full `remember` write path of ingestion §3.1), commits
//! once (synchronous = FULL: one WAL fsync) and then acknowledges every operation.
//!
//!   lanes --root data/fleet --agents 1   --pool 4 --clients 16 --secs 20            (a) one agent, 16 writers
//!   lanes --root data/fleet --agents 100 --pool 4 --clients 100 --secs 20           (b) closed loop, 1 writer per agent
//!   lanes --root data/fleet --agents 100 --pool 4 --rate 5000 --secs 20             (b) open loop (Poisson), aggregate rate
//!   options: --window-ms 2 (wait for more ops when a batch is not full and more than one op was
//!            queued), --sync-mode lane|syncfs (syncfs: lanes commit with NORMAL and a global
//!            syncer thread makes all pending batches durable with one syncfs() before acking)

use fleet_durability_spike::*;
use rusqlite::Connection;
use std::collections::VecDeque;
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

static FAILED: AtomicU64 = AtomicU64::new(0);

struct Op {
    submit: Instant,
    rid: i64,
    text: String,
    session: String,
    reply: Option<Sender<()>>,
}

struct LaneState {
    q: VecDeque<Op>,
    scheduled: bool,
}

struct Lane {
    st: Mutex<LaneState>,
    conn: Mutex<Connection>,
}

struct Pool {
    lanes: Vec<Lane>,
    ready: Mutex<VecDeque<usize>>,
    cv: Condvar,
    stop: AtomicBool,
    lat: Mutex<Vec<Duration>>,
    commit_lat: Mutex<Vec<Duration>>,
    batch_sizes: Mutex<Vec<usize>>,
    acks: AtomicU64,
    window: Duration,
    syncfs: bool,
    sync_q: Mutex<Vec<(Vec<Op>, Instant)>>,
    sync_cv: Condvar,
    syncfs_lat: Mutex<Vec<Duration>>,
}

impl Pool {
    fn submit(&self, lane: usize, op: Op) {
        let l = &self.lanes[lane];
        let mut st = l.st.lock().unwrap();
        st.q.push_back(op);
        if !st.scheduled {
            st.scheduled = true;
            drop(st);
            self.ready.lock().unwrap().push_back(lane);
            self.cv.notify_one();
        }
    }

    fn ack(&self, ops: Vec<Op>) {
        let now = Instant::now();
        let mut lat = self.lat.lock().unwrap();
        for op in ops {
            lat.push(now - op.submit);
            if let Some(r) = op.reply {
                let _ = r.send(());
            }
        }
    }

    fn run_lane(&self, lane: usize) {
        let l = &self.lanes[lane];
        let mut batch: Vec<Op> = vec![];
        {
            let mut st = l.st.lock().unwrap();
            let mut bytes = 0;
            while batch.len() < 64 && bytes < 256 * 1024 {
                match st.q.pop_front() {
                    Some(op) => {
                        bytes += op.text.len();
                        batch.push(op)
                    }
                    None => break,
                }
            }
        }
        if !self.window.is_zero() && batch.len() > 1 && batch.len() < 64 {
            let deadline = Instant::now() + self.window;
            while batch.len() < 64 && Instant::now() < deadline {
                let got = l.st.lock().unwrap().q.pop_front();
                match got {
                    Some(op) => batch.push(op),
                    None => std::thread::sleep(Duration::from_micros(100)),
                }
            }
        }
        if !batch.is_empty() {
            let c = l.conn.lock().unwrap();
            c.execute_batch("BEGIN IMMEDIATE").unwrap();
            for op in &batch {
                let r = RememberOp {
                    rid: op.rid,
                    text: op.text.clone(),
                    detail: None,
                    session: op.session.clone(),
                    caller: "dev_lanes".into(),
                    idem: format!("lanes-{}", op.rid),
                    now: now_ms(),
                    poison: false,
                };
                c.execute_batch("SAVEPOINT op").unwrap();
                match remember(&c, &r) {
                    Ok(()) => c.execute_batch("RELEASE op").unwrap(),
                    Err(x) => {
                        eprintln!("op failed: {x}");
                    FAILED.fetch_add(1, Ordering::Relaxed);
                        c.execute_batch("ROLLBACK TO op; RELEASE op").unwrap()
                    }
                }
            }
            let t = Instant::now();
            c.execute_batch("COMMIT").unwrap();
            self.commit_lat.lock().unwrap().push(t.elapsed());
            drop(c);
            self.batch_sizes.lock().unwrap().push(batch.len());
            self.acks.fetch_add(batch.len() as u64, Ordering::Relaxed);
            if self.syncfs {
                self.sync_q.lock().unwrap().push((batch, Instant::now()));
                self.sync_cv.notify_one();
            } else {
                self.ack(batch);
            }
        }
        let mut st = l.st.lock().unwrap();
        if st.q.is_empty() {
            st.scheduled = false;
        } else {
            drop(st);
            self.ready.lock().unwrap().push_back(lane);
            self.cv.notify_one();
        }
    }

    fn worker(self: Arc<Self>) {
        loop {
            let lane = {
                let mut r = self.ready.lock().unwrap();
                loop {
                    if let Some(l) = r.pop_front() {
                        break l;
                    }
                    if self.stop.load(Ordering::Relaxed) {
                        return;
                    }
                    r = self.cv.wait_timeout(r, Duration::from_millis(50)).unwrap().0;
                }
            };
            self.run_lane(lane);
        }
    }

    /// Global syncer: one syncfs() makes every batch committed (with synchronous = NORMAL) so far
    /// durable, then acknowledges them.
    fn syncer(self: Arc<Self>, fd: i32) {
        loop {
            let pending = {
                let mut q = self.sync_q.lock().unwrap();
                while q.is_empty() {
                    if self.stop.load(Ordering::Relaxed) {
                        return;
                    }
                    q = self.sync_cv.wait_timeout(q, Duration::from_millis(50)).unwrap().0;
                }
                std::mem::take(&mut *q)
            };
            let t = Instant::now();
            unsafe {
                libc::syncfs(fd);
            }
            self.syncfs_lat.lock().unwrap().push(t.elapsed());
            for (b, _) in pending {
                self.ack(b);
            }
        }
    }
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let root: String = arg(&a, "--root", "data/fleet".into());
    let agents: usize = arg(&a, "--agents", 1);
    let pool_n: usize = arg(&a, "--pool", 4);
    let clients: usize = arg(&a, "--clients", 0);
    let rate: f64 = arg(&a, "--rate", 0.0);
    let secs: f64 = arg(&a, "--secs", 20.0);
    let window_ms: f64 = arg(&a, "--window-ms", 0.0);
    let sync_mode: String = arg(&a, "--sync-mode", "lane".into());
    let label: String = arg(&a, "--label", String::new());
    let syncfs = sync_mode == "syncfs";
    let mut lanes = vec![];
    for i in 0..agents {
        let p = format!("{root}/agents/{}/memory.db", agent_dir(i));
        let c = open_writer(&p, if syncfs { Sync::Normal } else { Sync::Full }, 8192, 0, Some(&agent_id(i))).unwrap();
        // Warm the indexes this write path touches.
        c.query_row("SELECT count(*) FROM memories", [], |r| r.get::<_, i64>(0)).unwrap();
        lanes.push(Lane { st: Mutex::new(LaneState { q: VecDeque::new(), scheduled: false }), conn: Mutex::new(c) });
    }
    let pool = Arc::new(Pool {
        lanes,
        ready: Mutex::new(VecDeque::new()),
        cv: Condvar::new(),
        stop: AtomicBool::new(false),
        lat: Mutex::new(vec![]),
        commit_lat: Mutex::new(vec![]),
        batch_sizes: Mutex::new(vec![]),
        acks: AtomicU64::new(0),
        window: Duration::from_secs_f64(window_ms / 1e3),
        syncfs,
        sync_q: Mutex::new(vec![]),
        sync_cv: Condvar::new(),
        syncfs_lat: Mutex::new(vec![]),
    });
    let mut threads = vec![];
    for _ in 0..pool_n {
        let p = pool.clone();
        threads.push(std::thread::spawn(move || p.worker()));
    }
    let syncfs_file = std::fs::File::open(&root).unwrap();
    if syncfs {
        let p = pool.clone();
        let fd = syncfs_file.as_raw_fd();
        threads.push(std::thread::spawn(move || p.syncer(fd)));
    }
    let load = wait_for_quiet(1.5, &format!("lanes agents={agents} pool={pool_n} clients={clients} rate={rate} {sync_mode}"));
    let next_rid = Arc::new(AtomicU64::new(0));
    // Unique across runs on the same stores (rows of earlier runs stay in the files).
    let rid_base = now_ms() * 1000;
    let warm = Duration::from_secs(2);
    let start = Instant::now();
    let end = start + warm + Duration::from_secs_f64(secs);
    let mut cl = vec![];
    if clients > 0 {
        // Closed loop: each client sends the next operation after the previous acknowledgement.
        for k in 0..clients {
            let p = pool.clone();
            let nr = next_rid.clone();
            cl.push(std::thread::spawn(move || {
                let g = TextGen::new();
                let mut r = Rng::new(100 + k as u64);
                let lane = k % agents;
                while Instant::now() < end {
                    let (tx, rx) = channel();
                    let rid = rid_base + nr.fetch_add(1, Ordering::Relaxed) as i64;
                    p.submit(lane, Op { submit: Instant::now(), rid, text: g.gist(&mut r), session: format!("sess-{}", k % 20 + 1), reply: Some(tx) });
                    rx.recv().unwrap();
                }
            }));
        }
    } else {
        // Open loop: Poisson arrivals at the aggregate rate, uniformly over the agents.
        let p = pool.clone();
        let nr = next_rid.clone();
        cl.push(std::thread::spawn(move || {
            let g = TextGen::new();
            let mut r = Rng::new(7);
            let mut t = Instant::now();
            while t < end {
                t += Duration::from_secs_f64(r.exp_secs(rate));
                let now = Instant::now();
                if t > now {
                    std::thread::sleep(t - now);
                }
                let lane = r.below(agents as u64) as usize;
                let rid = rid_base + nr.fetch_add(1, Ordering::Relaxed) as i64;
                p.submit(lane, Op { submit: t, rid, text: g.gist(&mut r), session: format!("sess-{}", r.below(20) + 1), reply: None });
            }
        }));
    }
    // Discard the warm-up.
    std::thread::sleep(warm);
    pool.lat.lock().unwrap().clear();
    pool.commit_lat.lock().unwrap().clear();
    pool.batch_sizes.lock().unwrap().clear();
    pool.syncfs_lat.lock().unwrap().clear();
    let a0 = pool.acks.load(Ordering::Relaxed);
    let t0 = Instant::now();
    for h in cl {
        h.join().unwrap();
    }
    let measured = t0.elapsed();
    let a1 = pool.acks.load(Ordering::Relaxed);
    // Let queued operations finish (their latency counts), then stop.
    let drain_start = Instant::now();
    loop {
        let busy = pool.lanes.iter().any(|l| { let s = l.st.lock().unwrap(); !s.q.is_empty() || s.scheduled });
        if !busy && pool.sync_q.lock().unwrap().is_empty() {
            break;
        }
        if drain_start.elapsed() > Duration::from_secs(60) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(100));
    pool.stop.store(true, Ordering::Relaxed);
    pool.cv.notify_all();
    pool.sync_cv.notify_all();
    for h in threads {
        h.join().unwrap();
    }
    let mut lat = pool.lat.lock().unwrap().clone();
    let mut cl = pool.commit_lat.lock().unwrap().clone();
    let bs = pool.batch_sizes.lock().unwrap().clone();
    let mut sl = pool.syncfs_lat.lock().unwrap().clone();
    let mean_batch = bs.iter().sum::<usize>() as f64 / bs.len().max(1) as f64;
    let acks_per_s = (a1 - a0) as f64 / measured.as_secs_f64();
    let commits_per_s = bs.len() as f64 / measured.as_secs_f64();
    let j = serde_json::json!({
        "label": label, "agents": agents, "pool": pool_n, "clients": clients, "offered_rate": rate, "window_ms": window_ms, "sync_mode": sync_mode,
        "load1_before": load, "load1_after": loadavg().0, "measured_s": measured.as_secs_f64(),
        "acks_per_s": acks_per_s, "failed_ops": FAILED.load(Ordering::Relaxed), "commits_per_s": commits_per_s, "mean_batch": mean_batch,
        "ack_latency": stats(&mut lat).json(), "commit_call": stats(&mut cl).json(), "syncfs_call": stats(&mut sl).json(),
    });
    println!("{}", j);
    eprintln!("{label}: {acks_per_s:.0} acks/s, commits {commits_per_s:.0}/s, mean batch {mean_batch:.1}, ack {}", stats(&mut lat).ms());
}
