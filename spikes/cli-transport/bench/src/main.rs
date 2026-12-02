//! am-bench: the spike's measurement harness.
//!
//!   am-bench lat  --label L [--runs 1000] [--warmup 50] [--out raw.tsv] -- CMD ARGS...
//!       Fresh process per call. Wall time spawn -> wait4, max RSS, and the CLI's own phase
//!       trace (AM_TRACE=1; AM_T0 = Unix ns at spawn gives exec -> main). Prints one TSV line.
//!   am-bench mix [--runs 500] --spec 'LABEL|K=V;K2=V2|CMD;ARG;...' [--spec ...]
//!       The same, interleaved: each round runs every spec once (robust to drift).
//!   am-bench load --label L --procs 16 --calls N --server-pid PID --stats-sock PATH -- CMD ARGS...
//!       N calls from 16 parallel CLI processes: throughput and server CPU per call.
//!   am-bench tls-inproc --config agent-memory.json [--runs 1000]
//!       rustls in one process: full handshake, resumed, resumed + 0-RTT (what rustls could
//!       give if it could persist tickets across processes).
//!   am-bench relay --one-way-ms D --map LISTEN=UPSTREAM [--map ...]
//!       TCP relay that delays every chunk by D ms in each direction: a user-space stand-in
//!       for netem (not available here). TCP connect to the relay itself is not delayed.
//!   am-bench tls-early-write --config agent-memory.json
//!       Negative test: a write forced into 0-RTT must be refused by the server.
//!   am-bench stats --stats-sock PATH
//!
//! `lat` with `--stats-sock` / `--server-pid` also reports the stub's CPU per connection.
//!
//! Before every timing run it waits until the 1-minute load average is below 1.5; `lat` also
//! redoes a batch during which other processes used more than 5 % of the machine's CPU time.

use amc::{cli::Trace, config::Config, frame, pb, tls_rustls};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const LOAD_LIMIT: f64 = 1.5;

fn loadavg() -> f64 {
    std::fs::read_to_string("/proc/loadavg")
        .ok()
        .and_then(|s| s.split_whitespace().next()?.parse().ok())
        .unwrap_or(99.0)
}

/// Wait until the 1-minute load average is below the limit (no timeout: never measure above it).
fn wait_quiet() -> f64 {
    let mut waited = 0;
    loop {
        let l = loadavg();
        if l < LOAD_LIMIT {
            return l;
        }
        if waited % 6 == 0 {
            eprintln!("am-bench: load {l} >= {LOAD_LIMIT}, waiting ({} s so far)", waited * 10);
        }
        waited += 1;
        std::thread::sleep(Duration::from_secs(10));
    }
}

/// CPU time (µs) busy on all CPUs (from /proc/stat), and used by this harness and its children.
fn cpu_sample() -> (f64, f64) {
    let s = std::fs::read_to_string("/proc/stat").unwrap_or_default();
    let v: Vec<f64> = s
        .lines()
        .next()
        .unwrap_or("")
        .split_whitespace()
        .skip(1)
        .filter_map(|x| x.parse().ok())
        .collect();
    let idle = v.get(3).copied().unwrap_or(0.0) + v.get(4).copied().unwrap_or(0.0);
    // SAFETY: sysconf is always safe to call.
    let busy = (v.iter().sum::<f64>() - idle) * 1e6 / unsafe { libc::sysconf(libc::_SC_CLK_TCK) } as f64;
    let mut ours = 0.0;
    for who in [libc::RUSAGE_SELF, libc::RUSAGE_CHILDREN] {
        // SAFETY: getrusage fills the struct.
        let mut ru = unsafe { std::mem::zeroed::<libc::rusage>() };
        unsafe { libc::getrusage(who, &mut ru) };
        ours += (ru.ru_utime.tv_sec + ru.ru_stime.tv_sec) as f64 * 1e6 + (ru.ru_utime.tv_usec + ru.ru_stime.tv_usec) as f64;
    }
    (busy, ours)
}

/// Share of the machine (all CPUs) used by *other* work since `c0`: busy CPU time minus this
/// harness, its children (the CLIs) and the stub server (`server_us`).
fn other_share(c0: (f64, f64), start: Instant, server_us: f64) -> f64 {
    let c1 = cpu_sample();
    // SAFETY: sysconf is always safe to call.
    let cpus = unsafe { libc::sysconf(libc::_SC_NPROCESSORS_ONLN) } as f64;
    ((c1.0 - c0.0) - (c1.1 - c0.1) - server_us).max(0.0) / (start.elapsed().as_micros() as f64 * cpus)
}

const OTHER_LIMIT: f64 = 0.05;

fn pct(v: &mut [f64], q: f64) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let rank = ((q * v.len() as f64).ceil() as usize).clamp(1, v.len());
    v[rank - 1]
}

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn command(args: &[String]) -> Vec<String> {
    let i = args.iter().position(|a| a == "--").expect("missing -- CMD");
    args[i + 1..].to_vec()
}

struct Run {
    wall_us: f64,
    maxrss_kb: i64,
    ok: bool,
    phases: BTreeMap<String, f64>,
}

fn spawn_once(cmd: &[String]) -> Run {
    spawn_env(cmd, &[])
}

#[allow(clippy::zombie_processes)] // reaped by libc::wait4 below, which also returns rusage
fn spawn_env(cmd: &[String], env: &[(String, String)]) -> Run {
    let t0 = amc::cli::unix_ns();
    let start = Instant::now();
    let mut child = Command::new(&cmd[0])
        .args(&cmd[1..])
        .envs(env.iter().map(|(k, v)| (k, v)))
        .env("AM_TRACE", "1")
        .env("AM_T0", t0.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| panic!("spawn {}: {e}", cmd[0]));
    let (mut status, mut ru) = (0i32, unsafe { std::mem::zeroed::<libc::rusage>() });
    // SAFETY: waits for our own child; std's Child is never waited afterwards.
    unsafe { libc::wait4(child.id() as i32, &mut status, 0, &mut ru) };
    let wall_us = start.elapsed().as_nanos() as f64 / 1000.0;
    let mut err = String::new();
    let _ = child.stderr.take().unwrap().read_to_string(&mut err);
    let mut phases = BTreeMap::new();
    for line in err.lines().filter(|l| l.starts_with("trace ") || l.starts_with("tls ")) {
        for kv in line.split_whitespace().skip(1) {
            if let Some((k, v)) = kv.split_once('=') {
                let v = match v {
                    "true" => 1.0,
                    "false" => 0.0,
                    v => v.parse().unwrap_or(f64::NAN),
                };
                phases.insert(k.to_string(), v);
            }
        }
    }
    if let Some(end) = phases.get("end").copied() {
        phases.insert("exit".into(), wall_us - end);
    }
    let ok = libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0;
    Run {
        wall_us,
        maxrss_kb: ru.ru_maxrss,
        ok,
        phases,
    }
}

/// `fail=… p50=… p95=… p99=… mean=… rss_kb=…` and p50/p95 of every traced phase.
fn summary(all: &[Run]) -> String {
    let fails = all.iter().filter(|r| !r.ok).count();
    let mut wall: Vec<f64> = all.iter().map(|r| r.wall_us).collect();
    let mean = wall.iter().sum::<f64>() / wall.len() as f64;
    let mut rss: Vec<f64> = all.iter().map(|r| r.maxrss_kb as f64).collect();
    let mut line = format!(
        "fail={fails}\tp50={:.0}\tp95={:.0}\tp99={:.0}\tmean={mean:.0}\trss_kb={:.0}",
        pct(&mut wall, 0.50),
        pct(&mut wall, 0.95),
        pct(&mut wall, 0.99),
        pct(&mut rss, 0.50)
    );
    let keys: std::collections::BTreeSet<String> = all.iter().flat_map(|r| r.phases.keys().cloned()).collect();
    for k in [
        "main",
        "args",
        "runtime",
        "connect",
        "handshake",
        "rr",
        "save-tickets",
        "print",
        "exit",
        "resumed",
        "early",
    ] {
        if !keys.contains(k) {
            continue;
        }
        let mut v: Vec<f64> = all.iter().filter_map(|r| r.phases.get(k).copied()).collect();
        if k == "resumed" || k == "early" {
            line += &format!("\t{k}={:.2}", v.iter().sum::<f64>() / v.len() as f64);
        } else {
            line += &format!("\t{k}={:.0}/{:.0}", pct(&mut v, 0.50), pct(&mut v, 0.95));
        }
    }
    line
}

/// Interleaved runs: each round runs every spec once, so slow drift of the machine hits all
/// variants alike. `--spec 'LABEL|K=V;K2=V2|CMD;ARG;ARG'` (fields split on `|`, items on `;`).
fn mix(args: &[String]) {
    let runs: usize = arg(args, "--runs").map_or(500, |v| v.parse().unwrap());
    let warmup: usize = arg(args, "--warmup").map_or(20, |v| v.parse().unwrap());
    type Spec = (String, Vec<(String, String)>, Vec<String>);
    let specs: Vec<Spec> = args
        .windows(2)
        .filter(|w| w[0] == "--spec")
        .map(|w| {
            let mut f = w[1].splitn(3, '|');
            let label = f.next().unwrap().to_string();
            let env = f
                .next()
                .unwrap_or("")
                .split(';')
                .filter_map(|kv| kv.split_once('='))
                .map(|(k, v)| (k.into(), v.into()))
                .collect();
            let cmd = f.next().expect("spec needs LABEL|ENV|CMD").split(';').map(String::from).collect();
            (label, env, cmd)
        })
        .collect();
    let mut attempt = 0;
    loop {
        let load_before = wait_quiet();
        for _ in 0..warmup {
            specs.iter().for_each(|(_, env, cmd)| drop(spawn_env(cmd, env)));
        }
        let (c0, start) = (cpu_sample(), Instant::now());
        let srv0 = arg(args, "--server-pid").map(|p| proc_cpu_us(&p));
        let mut all: Vec<Vec<Run>> = specs.iter().map(|_| Vec::with_capacity(runs)).collect();
        for _ in 0..runs {
            for (i, (_, env, cmd)) in specs.iter().enumerate() {
                all[i].push(spawn_env(cmd, env));
            }
        }
        let server_us = match (arg(args, "--server-pid"), srv0) {
            (Some(p), Some(c)) => proc_cpu_us(&p) - c,
            _ => 0.0,
        };
        let other = other_share(c0, start, server_us);
        attempt += 1;
        if other > OTHER_LIMIT {
            eprintln!("am-bench: mix: other work used {:.0}% of the CPUs, redoing", other * 100.0);
            std::thread::sleep(Duration::from_secs(30));
            continue;
        }
        let load_after = loadavg();
        for ((label, _, _), runs_i) in specs.iter().zip(&all) {
            println!(
                "{label}\tn={runs}\tload={load_before:.2}->{load_after:.2}\tother_cpu={:.0}%\tattempts={attempt}\t{}",
                other * 100.0,
                summary(runs_i)
            );
        }
        return;
    }
}

fn lat(args: &[String]) {
    let cmd = command(args);
    let label = arg(args, "--label").unwrap_or_else(|| cmd.join(" "));
    let runs: usize = arg(args, "--runs").map_or(1000, |v| v.parse().unwrap());
    let warmup: usize = arg(args, "--warmup").map_or(50, |v| v.parse().unwrap());
    let (sock, pid) = (arg(args, "--stats-sock"), arg(args, "--server-pid"));
    // Wait for a quiet machine; redo the batch if other work ran during it (no limit).
    let mut attempt = 0;
    let (all, load_before, load_after, other, cpu0) = loop {
        let load_before = wait_quiet();
        for _ in 0..warmup {
            spawn_once(&cmd);
        }
        if let Some(s) = &sock {
            stub_call(s, "spike/Reset");
        }
        let cpu0 = pid.as_deref().map(proc_cpu_us);
        let (c0, start) = (cpu_sample(), Instant::now());
        let all: Vec<Run> = (0..runs).map(|_| spawn_once(&cmd)).collect();
        let server_us = match (pid.as_deref(), cpu0) {
            (Some(p), Some(c)) => proc_cpu_us(p) - c,
            _ => 0.0,
        };
        let other = other_share(c0, start, server_us);
        attempt += 1;
        if other <= OTHER_LIMIT {
            break (all, load_before, loadavg(), other, cpu0);
        }
        eprintln!(
            "am-bench: {label}: other work used {:.0}% of the CPUs during the batch, redoing",
            other * 100.0
        );
        std::thread::sleep(Duration::from_secs(30));
    };
    let mut server = String::new();
    if let (Some(p), Some(c0)) = (pid.as_deref(), cpu0) {
        server += &format!("\tsrv_cpu_us_per_call={:.0}", (proc_cpu_us(p) - c0) / runs as f64);
    }
    if let Some(s) = &sock {
        let st = stats_map(s);
        let g = |k: &str| st.get(k).copied().unwrap_or(0.0);
        let (tls, plain) = (g("conns_tls"), g("conns_uds") + g("conns_tcp"));
        if tls > 0.0 {
            server += &format!(
                "\tsrv_tls_conn_cpu_us={:.0}\tsrv_tls_hs_cpu_us={:.0}\tsrv_resumed={:.2}\tsrv_early={:.2}",
                g("tls_conn_cpu_ns") / tls / 1e3,
                g("tls_handshake_cpu_ns") / tls / 1e3,
                g("tls_resumed") / tls,
                g("tls_early_accepted") / tls
            );
        } else if plain > 0.0 {
            server += &format!("\tsrv_conn_cpu_us={:.0}", g("plain_conn_cpu_ns") / plain / 1e3);
        }
    }
    if let Some(out) = arg(args, "--out") {
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(out).unwrap();
        for r in &all {
            let ph: Vec<String> = r.phases.iter().map(|(k, v)| format!("{k}={v}")).collect();
            writeln!(f, "{label}\t{:.1}\t{}\t{}\t{}", r.wall_us, r.maxrss_kb, r.ok, ph.join(" ")).unwrap();
        }
    }
    let line = format!(
        "{label}\tn={runs}\tload={load_before:.2}->{load_after:.2}\tother_cpu={:.0}%\tattempts={attempt}\t{}",
        other * 100.0,
        summary(&all)
    );
    println!("{line}{server}");
}

/// One frame call on the stub's UDS (stats, reset).
fn stub_call(sock: &str, method: &str) -> String {
    let mut s = std::os::unix::net::UnixStream::connect(sock).expect("stats socket");
    let req = frame::client_request(method, Vec::new(), String::new());
    let r = frame::call(&mut s, &req).expect("stats call");
    String::from_utf8_lossy(&r.rendered).into_owned()
}

fn stats_map(sock: &str) -> BTreeMap<String, f64> {
    stub_call(sock, "spike/Stats")
        .lines()
        .filter_map(|l| l.split_once(' '))
        .map(|(k, v)| (k.to_string(), v.parse().unwrap_or(0.0)))
        .collect()
}

fn proc_cpu_us(pid: &str) -> f64 {
    let s = std::fs::read_to_string(format!("/proc/{pid}/stat")).expect("server pid");
    let f: Vec<&str> = s.rsplit_once(')').unwrap().1.split_whitespace().collect();
    let ticks: f64 = f[11].parse::<f64>().unwrap() + f[12].parse::<f64>().unwrap(); // utime + stime
                                                                                    // SAFETY: sysconf is always safe to call.
    ticks * 1e6 / unsafe { libc::sysconf(libc::_SC_CLK_TCK) } as f64
}

fn load(args: &[String]) {
    let cmd = Arc::new(command(args));
    let label = arg(args, "--label").unwrap_or_else(|| cmd.join(" "));
    let procs: usize = arg(args, "--procs").map_or(16, |v| v.parse().unwrap());
    let calls: usize = arg(args, "--calls").map_or(4000, |v| v.parse().unwrap());
    let pid = arg(args, "--server-pid").expect("--server-pid");
    let sock = arg(args, "--stats-sock").expect("--stats-sock");
    let load_before = wait_quiet();
    stub_call(&sock, "spike/Reset");
    let cpu0 = proc_cpu_us(&pid);
    let next = Arc::new(AtomicUsize::new(0));
    let fails = Arc::new(AtomicUsize::new(0));
    let start = Instant::now();
    let threads: Vec<_> = (0..procs)
        .map(|_| {
            let (cmd, next, fails) = (cmd.clone(), next.clone(), fails.clone());
            std::thread::spawn(move || {
                while next.fetch_add(1, Ordering::Relaxed) < calls {
                    let st = Command::new(&cmd[0])
                        .args(&cmd[1..])
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status();
                    if !st.is_ok_and(|s| s.success()) {
                        fails.fetch_add(1, Ordering::Relaxed);
                    }
                }
            })
        })
        .collect();
    threads.into_iter().for_each(|t| t.join().unwrap());
    let secs = start.elapsed().as_secs_f64();
    let cpu_us = proc_cpu_us(&pid) - cpu0;
    let st = stats_map(&sock);
    let n = calls as f64;
    let g = |k: &str| st.get(k).copied().unwrap_or(0.0);
    let tls = g("conns_tls");
    let per = |ns: f64, c: f64| if c > 0.0 { format!("{:.0}", ns / c / 1000.0) } else { "-".into() };
    println!(
        "{label}\tprocs={procs}\tcalls={calls}\tfail={}\tload_before={load_before:.2}\tcalls_per_s={:.0}\tserver_cpu_us_per_call={:.0}\ttls_conn_cpu_us={}\ttls_handshake_cpu_us={}\tplain_conn_cpu_us={}\tresumed={:.2}\tearly={:.2}",
        fails.load(Ordering::Relaxed),
        n / secs,
        cpu_us / n,
        per(g("tls_conn_cpu_ns"), tls),
        per(g("tls_handshake_cpu_ns"), tls),
        per(g("plain_conn_cpu_ns"), g("conns_uds") + g("conns_tcp")),
        if tls > 0.0 { g("tls_resumed") / tls } else { 0.0 },
        if tls > 0.0 { g("tls_early_accepted") / tls } else { 0.0 },
    );
}

fn tls_inproc(args: &[String]) {
    std::env::set_var("AM_TRACE", "1"); // turn on Trace marks in this process
    let conf = Config::parse(&std::fs::read_to_string(arg(args, "--config").expect("--config")).unwrap());
    let runs: usize = arg(args, "--runs").map_or(1000, |v| v.parse().unwrap());
    let (addr, name, pin) = (
        conf.addr("127.0.0.1:7443"),
        conf.server_name().to_string(),
        conf.pin().expect("pin"),
    );
    let cmd = amc::cli::Cmd {
        op: amc::cli::Op::Recall,
        text: "how are releases cut".into(),
        json: false,
    };
    let req = frame::client_request(cmd.op.method(), amc::cli::request(&cmd), String::new());
    let mut full = tls_rustls::client_config(pin, None);
    full.resumption = rustls::client::Resumption::disabled();
    let mut resumed = tls_rustls::client_config(pin, None); // default: in-memory ticket cache
    resumed.enable_early_data = false;
    let mut zero = tls_rustls::client_config(pin, None);
    zero.enable_early_data = true;
    for (label, cfg, early) in [
        ("rustls-inproc full", full, false),
        ("rustls-inproc resumed", resumed, false),
        ("rustls-inproc 0rtt", zero, true),
    ] {
        let cfg = Arc::new(cfg);
        let load_before = wait_quiet();
        let mut ph: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
        let (mut n_res, mut n_early) = (0, 0);
        for i in 0..runs + 20 {
            let mut t = Trace::start();
            let out = tls_rustls::call(&cfg, &addr, &name, &req, early, &mut t).expect("tls call");
            assert_eq!(out.result.exit, pb::ExitClass::Ok as i32);
            if i < 20 {
                continue; // warm-up, and the first ticket
            }
            n_res += out.resumed as usize;
            n_early += out.early_accepted as usize;
            let mut total = 0.0;
            for (p, d) in t.phases() {
                let us = d.as_nanos() as f64 / 1000.0;
                total += us;
                ph.entry(p).or_default().push(us);
            }
            ph.entry("total").or_default().push(total);
        }
        let mut line = format!(
            "{label}\tn={runs}\tload={load_before:.2}\tresumed={:.2}\tearly={:.2}",
            n_res as f64 / runs as f64,
            n_early as f64 / runs as f64
        );
        for (p, mut v) in ph {
            line += &format!("\t{p}={:.0}/{:.0}/{:.0}", pct(&mut v, 0.5), pct(&mut v, 0.95), pct(&mut v, 0.99));
        }
        println!("{line}");
    }
}

fn relay(args: &[String]) {
    use std::net::{Shutdown, TcpListener, TcpStream};
    let ms: f64 = arg(args, "--one-way-ms").expect("--one-way-ms").parse().unwrap();
    let delay = Duration::from_secs_f64(ms / 1000.0);
    // Forward `from` -> `to`, each chunk delivered `delay` after it was read.
    fn pump(mut from: TcpStream, mut to: TcpStream, delay: Duration) {
        let (tx, rx) = std::sync::mpsc::channel::<(Instant, Vec<u8>)>();
        std::thread::spawn(move || {
            let mut buf = vec![0u8; 64 * 1024];
            while let Ok(n @ 1..) = from.read(&mut buf) {
                if tx.send((Instant::now() + delay, buf[..n].to_vec())).is_err() {
                    break;
                }
            }
        });
        std::thread::spawn(move || {
            for (due, data) in rx {
                std::thread::sleep(due.saturating_duration_since(Instant::now()));
                if to.write_all(&data).is_err() {
                    break;
                }
            }
            let _ = to.shutdown(Shutdown::Write);
        });
    }
    let maps: Vec<(String, String)> = args
        .windows(2)
        .filter(|w| w[0] == "--map")
        .filter_map(|w| w[1].split_once('='))
        .map(|(a, b)| (a.into(), b.into()))
        .collect();
    let threads: Vec<_> = maps
        .into_iter()
        .map(|(listen, up)| {
            let l = TcpListener::bind(&listen).unwrap_or_else(|e| panic!("bind {listen}: {e}"));
            std::thread::spawn(move || {
                for c in l.incoming().flatten() {
                    let Ok(u) = TcpStream::connect(&up) else { continue };
                    let _ = (c.set_nodelay(true), u.set_nodelay(true));
                    pump(c.try_clone().unwrap(), u.try_clone().unwrap(), delay);
                    pump(u, c, delay);
                }
            })
        })
        .collect();
    threads.into_iter().for_each(|t| t.join().unwrap());
}

/// Negative test: force a `Remember` into TLS 0-RTT (the CLI never does) and check that the
/// server refuses it (`unavailable`) instead of executing a replayable write.
fn tls_early_write(args: &[String]) {
    std::env::set_var("AM_TRACE", "1");
    let conf = Config::parse(&std::fs::read_to_string(arg(args, "--config").expect("--config")).unwrap());
    let (addr, name, pin) = (
        conf.addr("127.0.0.1:7443"),
        conf.server_name().to_string(),
        conf.pin().expect("pin"),
    );
    let mut cfg = tls_rustls::client_config(pin, None);
    cfg.enable_early_data = true;
    let cfg = Arc::new(cfg);
    let cmd = amc::cli::Cmd {
        op: amc::cli::Op::Remember,
        text: "a write sent as early data".into(),
        json: false,
    };
    let req = frame::client_request(cmd.op.method(), amc::cli::request(&cmd), String::new());
    for i in 0..3 {
        let out = tls_rustls::call(&cfg, &addr, &name, &req, true, &mut Trace::start()).expect("tls call");
        println!(
            "attempt {i}: resumed={} early_accepted={} exit={} code={} rendered={:?}",
            out.resumed,
            out.early_accepted,
            out.result.exit,
            out.result.code,
            String::from_utf8_lossy(&out.result.rendered).trim_end()
        );
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("lat") => lat(&args),
        Some("mix") => mix(&args),
        Some("load") => load(&args),
        Some("tls-inproc") => tls_inproc(&args),
        Some("relay") => relay(&args),
        Some("tls-early-write") => tls_early_write(&args),
        Some("stats") => print!("{}", stub_call(&arg(&args, "--stats-sock").expect("--stats-sock"), "spike/Stats")),
        _ => {
            eprintln!("usage: am-bench lat|load|tls-inproc|stats ... (see source header)");
            std::process::exit(2)
        }
    }
}
