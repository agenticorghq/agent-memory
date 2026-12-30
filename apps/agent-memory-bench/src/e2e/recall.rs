//! `agent-memory-bench recall-e2e` (A1a-9, RC-72): `recall` end to end from a sandbox. The light
//! CLI runs in its own network namespace (a veth pair to the host) or in a rootless container, a
//! fresh process per call, over `tls://` to an `agent-memoryd` on the same host; calls per
//! query-length class, cache-cold (every query text new) and cache-warm (the same texts again),
//! at each store size, with one sandbox and with several at once. Reports p50 / p95 / p99 / max end
//! to end, the server's share (`meta.elapsed_ms`), what is left (the CLI, the network hop), the
//! network hop itself (the TCP connect from the sandbox) and the `vector_late` rate, and the gate:
//! p95 <= 99 ms and `vector_late` <= 5 % in every class.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use agent_memory_testkit::latency_store::{query_of, vocabulary, Rng};
use serde_json::{json, Value};

use super::netns::{self, Kind, Sandbox};
use super::{load_avg, pct, prepare, AGENT};

/// (label, words): the query-length classes of evaluation §5 (a word is about 1.7 tokens here).
pub const CLASSES: [(&str, usize); 6] = [("<=8", 5), ("16", 10), ("32", 22), ("64", 45), ("128", 100), ("512", 290)];
const GATE_P95_MS: f64 = 99.0;
const GATE_LATE_PCT: f64 = 5.0;

pub struct Options {
    pub sizes: Vec<usize>,
    pub calls: usize,
    pub clients: Vec<u32>,
    pub kinds: Vec<Kind>,
    pub classes: Vec<String>,
    pub work: PathBuf,
    pub daemon: PathBuf,
    pub cli: PathBuf,
    pub model: PathBuf,
    pub json: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct Row {
    pub size: usize,
    pub kind: &'static str,
    pub clients: u32,
    pub class: String,
    pub cache: &'static str,
    pub n: usize,
    pub failed: usize,
    pub e2e: [f64; 4],
    pub srv: [f64; 2],
    pub rest_p50: f64,
    pub late_pct: f64,
    pub no_vector: usize,
}

impl Row {
    fn gate(&self) -> bool {
        self.failed == 0 && self.e2e[1] <= GATE_P95_MS && self.late_pct <= GATE_LATE_PCT
    }
}

/// Runs one worker spec in each sandbox at once and returns every sandbox's JSON lines.
fn run_workers(boxes: &mut [Sandbox], work: &Path, bench: &Path, cli: &Path, specs: Vec<Value>) -> Result<Vec<Vec<Value>>, String> {
    let mut children = Vec::new();
    for (i, (sb, spec)) in boxes.iter_mut().zip(specs).enumerate() {
        let path = work.join(format!("spec{i}.json"));
        std::fs::write(&path, spec.to_string()).map_err(|e| e.to_string())?;
        std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o644)).map_err(|e| e.to_string())?;
        let (b, c, p) = (
            bench.to_string_lossy().into_owned(),
            cli.to_string_lossy().into_owned(),
            path.to_string_lossy().into_owned(),
        );
        let _ = &c;
        let mut cmd = sb.command(work, &[bench, cli, &path], &[&b, "e2e-worker", "--spec", &p])?;
        let child = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("worker: {e}"))?;
        children.push(child);
    }
    let mut all = Vec::new();
    for child in children {
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(format!("worker failed: {}", String::from_utf8_lossy(&out.stderr)));
        }
        all.push(
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                .collect(),
        );
    }
    Ok(all)
}

fn summarize(size: usize, kind: &'static str, clients: u32, class: &str, cache: &'static str, lines: &[Vec<Value>]) -> Row {
    let mut e2e = Vec::new();
    let mut srv = Vec::new();
    let mut rest = Vec::new();
    let (mut late, mut failed, mut no_vector) = (0usize, 0usize, 0usize);
    for l in lines.iter().flatten() {
        if !l["ok"].as_bool().unwrap_or(false) {
            failed += 1;
            continue;
        }
        let ms = l["us"].as_f64().unwrap_or(0.0) / 1000.0;
        let s = l["srv_ms"].as_f64().unwrap_or(0.0);
        e2e.push(ms);
        srv.push(s);
        rest.push(ms - s);
        late += usize::from(l["late"].as_bool().unwrap_or(false));
        no_vector += usize::from(l["no_vector"].as_bool().unwrap_or(false));
    }
    let n = e2e.len();
    Row {
        size,
        kind,
        clients,
        class: class.into(),
        cache,
        n,
        failed,
        e2e: [
            pct(&e2e, 0.5),
            pct(&e2e, 0.95),
            pct(&e2e, 0.99),
            e2e.iter().cloned().fold(0.0, f64::max),
        ],
        srv: [pct(&srv, 0.5), pct(&srv, 0.95)],
        rest_p50: pct(&rest, 0.5),
        late_pct: if n == 0 { 0.0 } else { 100.0 * late as f64 / n as f64 },
        no_vector,
    }
}

fn env_of(m: &super::Machine, host_ip: &str, token: &str) -> Value {
    json!({
        "AGENT_MEMORY_SERVER": format!("tls://{host_ip}:{}", m.port),
        "AGENT_MEMORY_SERVER_PIN": m.pin,
        "AGENT_MEMORY_TOKEN": token,
        "AGENT_MEMORY_AGENT": AGENT,
    })
}

pub fn run(o: &Options) -> Result<(), String> {
    netns::available()?;
    std::fs::create_dir_all(&o.work).map_err(|e| e.to_string())?;
    let bench = std::env::current_exe().map_err(|e| e.to_string())?;
    let vocab = vocabulary();
    let mut rng = Rng(0xfeed_0000_c0de_0001);
    let mut used: HashSet<String> = HashSet::new();
    let mut rows: Vec<Row> = Vec::new();
    let mut hops: Vec<(usize, String, f64, f64, f64, f64)> = Vec::new();
    let started_load = load_avg();
    for &size in &o.sizes {
        eprintln!("== {size} memories (load {})", load_avg());
        let m = prepare(&o.work.join(format!("n{size}")), &o.daemon, &o.cli, size)?;
        let _server = super::Server(m.serve(Some(&o.model))?);
        // Wait for the model: until a recall is not degraded for want of a vector.
        let warm_token = m.token("warm")?;
        let mut ready = false;
        for _ in 0..120 {
            let out = m
                .command(&o.cli)
                .env("AGENT_MEMORY_SERVER", format!("unix:{}", m.socket().display()))
                .env("AGENT_MEMORY_TOKEN", &warm_token)
                .args(["recall", "warming the index with a few words", "--format", "json"])
                .output()
                .map_err(|e| e.to_string())?;
            let body: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
            if !body["meta"]["degraded"].to_string().contains("vector_unavailable") && body["ok"].as_bool() == Some(true) {
                ready = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        if !ready {
            return Err("the server's model did not become ready".into());
        }
        for kind in &o.kinds {
            let kname: &'static str = if *kind == Kind::Netns { "netns" } else { "container" };
            for &clients in &o.clients {
                let mut boxes = Vec::new();
                for i in 1..=clients {
                    boxes.push(Sandbox::create(i, *kind, &o.work).map_err(|e| format!("sandbox {i}: {e}"))?);
                }
                let tokens: Vec<String> = (1..=clients).map(|i| m.token(&format!("sandbox{i}"))).collect::<Result<_, _>>()?;
                let cli_s = o.cli.to_string_lossy().into_owned();
                // The hop (TCP connect from the sandbox) and the exec floor, in the first sandbox.
                let addr = format!("{}:{}", boxes[0].host_ip, m.port);
                let hop = run_workers(
                    &mut boxes[..1],
                    &o.work,
                    &bench,
                    &o.cli,
                    vec![json!({"op": "connect", "addr": addr, "n": 300})],
                )?;
                let hop: Vec<f64> = hop[0].iter().map(|l| l["us"].as_f64().unwrap_or(0.0) / 1000.0).collect();
                let floor = run_workers(
                    &mut boxes[..1],
                    &o.work,
                    &bench,
                    &o.cli,
                    vec![json!({"op": "floor", "cli": cli_s, "n": 300})],
                )?;
                let floor: Vec<f64> = floor[0].iter().map(|l| l["us"].as_f64().unwrap_or(0.0) / 1000.0).collect();
                hops.push((
                    size,
                    format!("{kname} x{clients}"),
                    pct(&hop, 0.5),
                    pct(&hop, 0.95),
                    pct(&floor, 0.5),
                    pct(&floor, 0.95),
                ));
                for (label, words) in CLASSES {
                    if !o.classes.iter().any(|c| c == label || (label == "<=8" && c == "8")) {
                        continue;
                    }
                    // Every sandbox gets its own query texts, none used before in this run.
                    let mut sets: Vec<Vec<Vec<String>>> = Vec::new();
                    for _ in 0..clients {
                        let mut qs = Vec::new();
                        while qs.len() < o.calls {
                            let q = query_of(&vocab, &mut rng, words);
                            if used.insert(q.clone()) {
                                qs.push(vec![q]);
                            }
                        }
                        sets.push(qs);
                    }
                    for cache in ["cold", "warm"] {
                        let specs: Vec<Value> = sets
                            .iter()
                            .zip(&tokens)
                            .zip(&boxes)
                            .map(|((qs, tok), sb)| json!({"op": "calls", "cli": cli_s, "verb": ["recall"], "args": qs, "env": env_of(&m, &sb.host_ip, tok)}))
                            .collect();
                        let lines = run_workers(&mut boxes, &o.work, &bench, &o.cli, specs)?;
                        let mut why: std::collections::BTreeMap<String, usize> = Default::default();
                        for l in lines.iter().flatten().filter(|l| !l["ok"].as_bool().unwrap_or(false)) {
                            let text = l["err"].as_str().unwrap_or("exit 0 but not ok").trim().replace('\n', " ");
                            *why.entry(text.chars().take(120).collect()).or_default() += 1;
                        }
                        if !why.is_empty() {
                            eprintln!("    failed calls: {why:?}");
                        }
                        let row = summarize(size, kname, clients, label, if cache == "cold" { "cold" } else { "warm" }, &lines);
                        eprintln!(
                            "  {kname} x{clients} {label:>4} {cache}: n={} p50 {:.1} p95 {:.1} p99 {:.1} ms, server p50 {:.1}, late {:.1}% (load {})",
                            row.n, row.e2e[0], row.e2e[1], row.e2e[2], row.srv[0], row.late_pct, load_avg()
                        );
                        rows.push(row);
                    }
                }
            }
        }
    }
    let md = markdown(&rows, &hops, &started_load, &load_avg(), o);
    print!("{md}");
    if let Some(p) = &o.json {
        let j: Vec<Value> = rows
            .iter()
            .map(|r| {
                json!({"size": r.size, "sandbox": r.kind, "clients": r.clients, "class": r.class, "cache": r.cache, "n": r.n,
                       "failed": r.failed, "no_vector": r.no_vector, "p50_ms": r.e2e[0], "p95_ms": r.e2e[1], "p99_ms": r.e2e[2], "max_ms": r.e2e[3],
                       "server_p50_ms": r.srv[0], "server_p95_ms": r.srv[1], "rest_p50_ms": r.rest_p50, "vector_late_pct": r.late_pct,
                       "gate": r.gate()})
            })
            .collect();
        std::fs::write(
            p,
            serde_json::to_string_pretty(&json!({"load_start": started_load, "load_end": load_avg(), "rows": j})).unwrap(),
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn markdown(rows: &[Row], hops: &[(usize, String, f64, f64, f64, f64)], load0: &str, load1: &str, o: &Options) -> String {
    let mut s = format!(
        "# recall-e2e: light CLI in a sandbox, fresh process per call, tls:// to agent-memoryd on the same host\n\nLoad average (1/5/15 min) at start: {load0}; at end: {load1}. {} calls per class and cache state.\n\n",
        o.calls
    );
    s.push_str("| size | sandbox | clients | class | cache | n | p50 | p95 | p99 | max | server p50 | server p95 | CLI+hop p50 | vector_late | gate |\n|---|---|---:|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|\n");
    for r in rows {
        s.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {:.1} | {:.1} | {:.1} | {:.1} | {:.1} | {:.1} | {:.1} | {:.1}% | {} |\n",
            r.size,
            r.kind,
            r.clients,
            r.class,
            r.cache,
            r.n,
            r.e2e[0],
            r.e2e[1],
            r.e2e[2],
            r.e2e[3],
            r.srv[0],
            r.srv[1],
            r.rest_p50,
            r.late_pct,
            if r.gate() { "pass" } else { "FAIL" }
        ));
    }
    s.push_str("\nTimes in ms, exec to exit of `agent-memory recall --format json` (one call, one process). `server` is `meta.elapsed_ms` (whole milliseconds); `CLI+hop` is the p50 of end to end minus the server's share.\n\n");
    s.push_str("| size | sandbox | TCP connect p50 | p95 | exec floor (`--version`) p50 | p95 |\n|---|---|---:|---:|---:|---:|\n");
    for (size, label, c50, c95, f50, f95) in hops {
        s.push_str(&format!("| {size} | {label} | {c50:.2} | {c95:.2} | {f50:.2} | {f95:.2} |\n"));
    }
    let failing: Vec<&Row> = rows.iter().filter(|r| !r.gate()).collect();
    s.push_str(&format!(
        "\nGate (p95 <= {GATE_P95_MS} ms and vector_late <= {GATE_LATE_PCT}% in every class): {}\n",
        if failing.is_empty() {
            "PASS".to_string()
        } else {
            format!("FAIL in {} of {} rows", failing.len(), rows.len())
        }
    ));
    s
}
