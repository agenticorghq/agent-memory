//! credbench: fresh-process latency for spike S-5 (Linux), in the style of S-1's `am-bench lat`.
//!
//!   credbench lat --runs N [--warm W] [--out FILE] [--trace] --spec 'LABEL|ENV=V ENV2=V|CMD;ARG;ARG' [--spec ...]
//!       Waits until the 1-minute load average is < 1.5, runs W warm-up rounds, then N rounds; each
//!       round runs every spec once (interleaved, so the VM's drift cancels). Measures spawn →
//!       wait4 of each process (stdout to /dev/null). Redoes the batch (up to 5 times) if other
//!       processes used > 5 % of the machine's CPU during it. With --trace, sets AM_TRACE and AM_T0
//!       and reports the p50 of every phase the binary traces. Appends one TSV line per spec to FILE.
//!       --servers swtpm,dbus-daemon,...: CPU of these processes (by comm) is not counted as other work.
//!   credbench verify PUBHEX CHALHEX SIGHEX [asn1|fixed]
//!       Verify a P-256 ECDSA-SHA256 signature over the challenge with ring (exit 0 if valid).

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

struct Spec {
    label: String,
    env: Vec<(String, String)>,
    cmd: String,
    args: Vec<String>,
}

fn parse_spec(s: &str) -> Spec {
    let mut it = s.splitn(3, '|');
    let label = it.next().unwrap().to_string();
    let env = it
        .next()
        .unwrap_or("")
        .split_whitespace()
        .filter_map(|kv| kv.split_once('=').map(|(k, v)| (k.to_string(), v.to_string())))
        .collect();
    let mut parts = it.next().expect("spec: LABEL|ENV|CMD;ARGS").split(';').map(String::from);
    Spec { label, env, cmd: parts.next().unwrap(), args: parts.collect() }
}

fn load1() -> f64 {
    std::fs::read_to_string("/proc/loadavg").ok().and_then(|s| s.split_whitespace().next()?.parse().ok()).unwrap_or(99.0)
}

fn wait_quiet() -> f64 {
    let t = Instant::now();
    loop {
        let l = load1();
        if l < 1.5 {
            return l;
        }
        let max = std::env::var("CREDBENCH_MAX_WAIT").ok().and_then(|v| v.parse().ok()).unwrap_or(7000u64);
        if t.elapsed() > Duration::from_secs(max) {
            // Never time a loaded machine: give up instead (the rule is load < 1.5).
            eprintln!("load stayed >= 1.5 for {max} s (now {l}); not measuring");
            std::process::exit(3);
        }
        eprintln!("load {l} >= 1.5, waiting");
        std::thread::sleep(Duration::from_secs(10));
    }
}

/// (busy, total) jiffies over all CPUs from /proc/stat.
fn cpu_jiffies() -> (u64, u64) {
    let s = std::fs::read_to_string("/proc/stat").unwrap_or_default();
    let v: Vec<u64> = s.lines().next().unwrap_or("").split_whitespace().skip(1).filter_map(|x| x.parse().ok()).collect();
    let total: u64 = v.iter().take(8).sum();
    let idle = v.get(3).copied().unwrap_or(0) + v.get(4).copied().unwrap_or(0);
    (total - idle, total)
}

/// CPU time (user + sys, in jiffies at 100 Hz) of this process and its waited-for children.
fn own_jiffies() -> u64 {
    let mut j = 0;
    for who in [libc::RUSAGE_SELF, libc::RUSAGE_CHILDREN] {
        let mut r: libc::rusage = unsafe { std::mem::zeroed() };
        unsafe { libc::getrusage(who, &mut r) };
        let us = (r.ru_utime.tv_sec + r.ru_stime.tv_sec) as u64 * 1_000_000 + (r.ru_utime.tv_usec + r.ru_stime.tv_usec) as u64;
        j += us / 10_000;
    }
    j
}

/// CPU jiffies (utime + stime) of processes whose comm is in `names`: the keystore servers that do
/// work on behalf of each measured call (swtpm, gnome-keyring-daemon, dbus-daemon). They are not
/// children of the harness, so without this they would count as "other" work.
fn server_jiffies(names: &[String]) -> u64 {
    let mut j = 0;
    if names.is_empty() {
        return 0;
    }
    for e in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        if let Ok(st) = std::fs::read_to_string(e.path().join("stat")) {
            if let (Some(a), Some(b)) = (st.find('('), st.rfind(')')) {
                if names.iter().any(|n| n == &st[a + 1..b]) {
                    let f: Vec<&str> = st[b + 2..].split_whitespace().collect();
                    j += f.get(11).and_then(|x| x.parse::<u64>().ok()).unwrap_or(0) + f.get(12).and_then(|x| x.parse::<u64>().ok()).unwrap_or(0);
                }
            }
        }
    }
    j
}

fn unix_ns() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos() as i64
}

/// Run once; returns (wall µs, exit ok, trace line).
fn run(s: &Spec, trace: bool) -> (f64, bool, Option<String>) {
    let mut c = Command::new(&s.cmd);
    c.args(&s.args).stdin(Stdio::null()).stdout(Stdio::null());
    for (k, v) in &s.env {
        c.env(k, v);
    }
    if trace {
        c.env("AM_TRACE", "1").stderr(Stdio::piped());
        c.env("AM_T0", unix_ns().to_string());
    } else {
        c.stderr(Stdio::null());
    }
    let t0 = Instant::now();
    let mut child = c.spawn().expect("spawn");
    let mut err = String::new();
    if trace {
        let _ = child.stderr.take().unwrap().read_to_string(&mut err);
    }
    let st = child.wait().expect("wait");
    let us = t0.elapsed().as_secs_f64() * 1e6;
    let line = err.lines().find(|l| l.starts_with("trace ")).map(String::from);
    (us, st.success(), line)
}

fn pct(v: &mut [f64], p: f64) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let i = ((p / 100.0) * v.len() as f64).ceil() as usize;
    v[i.clamp(1, v.len()) - 1]
}

fn lat(args: &[String]) {
    let (mut runs, mut warm, mut out, mut trace, mut specs) = (200usize, 20usize, None::<String>, false, Vec::new());
    let mut servers: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--runs" => {
                runs = args[i + 1].parse().unwrap();
                i += 1
            }
            "--warm" => {
                warm = args[i + 1].parse().unwrap();
                i += 1
            }
            "--out" => {
                out = Some(args[i + 1].clone());
                i += 1
            }
            "--trace" => trace = true,
            "--servers" => {
                servers = args[i + 1].split(',').map(String::from).collect();
                i += 1
            }
            "--spec" => {
                specs.push(parse_spec(&args[i + 1]));
                i += 1
            }
            a => panic!("unknown argument {a}"),
        }
        i += 1;
    }
    let ncpu = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1) as f64;
    for attempt in 1..=5 {
        let load_before = wait_quiet();
        for _ in 0..warm {
            for s in &specs {
                let (_, ok, _) = run(s, false);
                if !ok {
                    eprintln!("warm-up run of {} failed", s.label);
                }
            }
        }
        let (b0, t0) = cpu_jiffies();
        let o0 = own_jiffies();
        let s0 = server_jiffies(&servers);
        let mut wall: Vec<Vec<f64>> = vec![Vec::with_capacity(runs); specs.len()];
        let mut fails = vec![0usize; specs.len()];
        let mut phases: Vec<BTreeMap<String, Vec<f64>>> = vec![BTreeMap::new(); specs.len()];
        for _ in 0..runs {
            for (k, s) in specs.iter().enumerate() {
                let (us, ok, line) = run(s, trace);
                wall[k].push(us);
                if !ok {
                    fails[k] += 1;
                }
                if let Some(l) = line {
                    for kv in l.split_whitespace().skip(1) {
                        if let Some((p, v)) = kv.split_once('=') {
                            if let Ok(v) = v.parse::<f64>() {
                                phases[k].entry(p.to_string()).or_default().push(v);
                            }
                        }
                    }
                }
            }
        }
        let (b1, t1) = cpu_jiffies();
        let o1 = own_jiffies();
        let s1 = server_jiffies(&servers);
        let load_after = load1();
        let busy = (b1 - b0) as f64;
        let other = (busy - (o1 - o0) as f64 - (s1 - s0) as f64).max(0.0) / ((t1 - t0) as f64).max(1.0);
        let _ = ncpu;
        if other > 0.05 && attempt < 5 {
            eprintln!("other processes used {:.1}% of the CPU; redoing (attempt {attempt})", other * 100.0);
            continue;
        }
        let mut lines = String::new();
        for (k, s) in specs.iter().enumerate() {
            let w = &mut wall[k];
            let mean = w.iter().sum::<f64>() / w.len() as f64;
            let (p50, p95, p99) = (pct(w, 50.0), pct(w, 95.0), pct(w, 99.0));
            let ph: Vec<String> = phases[k].iter_mut().map(|(p, v)| format!("{p}={:.0}", pct(v, 50.0))).collect();
            let line = format!(
                "{}\t{}\t{:.3}\t{:.3}\t{:.3}\t{:.3}\t{}\t{:.2}->{:.2}\t{:.1}%\t{}\t{}\n",
                s.label,
                w.len(),
                p50 / 1e3,
                p95 / 1e3,
                p99 / 1e3,
                mean / 1e3,
                fails[k],
                load_before,
                load_after,
                other * 100.0,
                attempt,
                ph.join(" ")
            );
            print!("{line}");
            lines += &line;
        }
        if let Some(f) = &out {
            let new = std::fs::metadata(f).map(|m| m.len() == 0).unwrap_or(true);
            let mut fh = std::fs::OpenOptions::new().create(true).append(true).open(f).unwrap();
            if new {
                let _ = fh.write_all(b"label\tn\tp50_ms\tp95_ms\tp99_ms\tmean_ms\tfailures\tload\tother_cpu\tattempt\tphase_p50_us\n");
            }
            let _ = fh.write_all(lines.as_bytes());
        }
        return;
    }
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("hex")).collect()
}

fn verify(args: &[String]) {
    use ring::signature::{UnparsedPublicKey, ECDSA_P256_SHA256_ASN1, ECDSA_P256_SHA256_FIXED};
    let (pk, chal, sig) = (unhex(&args[0]), unhex(&args[1]), unhex(&args[2]));
    let alg = if args.get(3).map(String::as_str) == Some("fixed") { &ECDSA_P256_SHA256_FIXED } else { &ECDSA_P256_SHA256_ASN1 };
    match UnparsedPublicKey::new(alg, &pk).verify(&chal, &sig) {
        Ok(()) => println!("signature valid"),
        Err(_) => {
            println!("signature INVALID");
            std::process::exit(1)
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("lat") => lat(&args[1..]),
        Some("verify") => verify(&args[1..]),
        _ => {
            eprintln!("usage: credbench lat ... | verify PUB CHAL SIG [asn1|fixed]");
            std::process::exit(2)
        }
    }
}
