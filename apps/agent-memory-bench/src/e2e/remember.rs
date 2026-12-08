//! `agent-memory-bench remember-e2e` (A1a-4): `remember` end to end, CLI exec to durable
//! acknowledgement, over the Unix socket and over loopback `tls://`, against a real
//! `agent-memoryd` holding a store of 10k or 100k memories (server and CLI §11: p95 <= 10 ms on
//! Linux NVMe; architecture §8: the acknowledgement alone <= 5 ms). The server's share is
//! `meta.elapsed_ms`, in whole milliseconds. The two transports are interleaved block by block, and
//! calls are paced at 80 ms: the per-agent write limit is 20 a second (ingestion §3.5), which a
//! closed loop would hit and be answered `busy`.

use std::path::PathBuf;

use serde_json::{json, Value};

use super::{load_avg, pct, prepare, AGENT};

pub struct Options {
    pub sizes: Vec<usize>,
    pub calls: usize,
    pub work: PathBuf,
    pub daemon: PathBuf,
    pub cli: PathBuf,
    pub model: PathBuf,
}

fn lines(spec: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    super::worker::calls(spec, &mut out).expect("worker");
    String::from_utf8_lossy(&out)
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

pub fn run(o: &Options) -> Result<(), String> {
    println!("# remember-e2e: CLI exec to acknowledgement (load at start {})\n", load_avg());
    println!("| memories | transport | n | p50 | p95 | p99 | max | server p50 | server p95 | failed |\n|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|");
    let mut floors = Vec::new();
    let cli = o.cli.to_string_lossy().into_owned();
    for &size in &o.sizes {
        let m = prepare(&o.work.join(format!("n{size}")), &o.daemon, &o.cli, size)?;
        let _server = super::Server(m.serve(Some(&o.model))?);
        let token = m.token("remember-e2e")?;
        let base = |url: String| json!({"AGENT_MEMORY_SERVER": url, "AGENT_MEMORY_SERVER_PIN": m.pin, "AGENT_MEMORY_TOKEN": token, "AGENT_MEMORY_AGENT": AGENT});
        let transports = [
            ("unix socket", base(format!("unix:{}", m.socket().display()))),
            ("loopback tls", base(format!("tls://127.0.0.1:{}", m.port))),
        ];
        let mut got: Vec<Vec<Value>> = vec![Vec::new(), Vec::new()];
        // A few unmeasured calls first: the store's first open, the caches.
        for (_, env) in &transports {
            let args: Vec<Vec<String>> = (0..10)
                .map(|i| {
                    vec![format!(
                        "warm-up note {i} of the acknowledgement bench at {size} memories {}",
                        std::process::id()
                    )]
                })
                .collect();
            lines(&json!({"cli": cli, "verb": ["remember"], "env": env, "args": args, "pace_ms": 80}));
        }
        // Interleaved in blocks of 25 so that drift in load hits both.
        let block = 25;
        let mut done = 0;
        while done < o.calls {
            let n = block.min(o.calls - done);
            for (t, (_, env)) in transports.iter().enumerate() {
                let args: Vec<Vec<String>> = (0..n)
                    .map(|i| {
                        vec![format!(
                            "The acknowledgement bench wrote note {} on transport {t} at {size} memories (run {}): billing export retries after a timeout",
                            done + i,
                            std::process::id()
                        )]
                    })
                    .collect();
                got[t].extend(lines(
                    &json!({"cli": cli, "verb": ["remember"], "env": env, "args": args, "pace_ms": 80}),
                ));
            }
            done += n;
        }
        for (t, (name, _)) in transports.iter().enumerate() {
            let ok: Vec<&Value> = got[t].iter().filter(|l| l["ok"].as_bool() == Some(true)).collect();
            let e2e: Vec<f64> = ok.iter().map(|l| l["us"].as_f64().unwrap_or(0.0) / 1000.0).collect();
            let srv: Vec<f64> = ok.iter().map(|l| l["srv_ms"].as_f64().unwrap_or(0.0)).collect();
            println!(
                "| {size} | {name} | {} | {:.2} | {:.2} | {:.2} | {:.2} | {:.1} | {:.1} | {} |",
                e2e.len(),
                pct(&e2e, 0.5),
                pct(&e2e, 0.95),
                pct(&e2e, 0.99),
                e2e.iter().cloned().fold(0.0, f64::max),
                pct(&srv, 0.5),
                pct(&srv, 0.95),
                got[t].len() - ok.len()
            );
        }
        floors.push((size, floor(&o.cli)));
    }
    for (size, fl) in floors {
        println!(
            "\nexec floor (`agent-memory --version`) next to the {size}-memory run: p50 {:.2} ms, p95 {:.2} ms",
            fl.0, fl.1
        );
    }
    println!(
        "\nload at end {}. Times in ms. The VM's disk is virtual: fsync-bound numbers are provisional until the reference runner (D2).",
        load_avg()
    );
    Ok(())
}

fn floor(cli: &std::path::Path) -> (f64, f64) {
    let mut v = Vec::new();
    for _ in 0..300 {
        let t = std::time::Instant::now();
        let _ = std::process::Command::new(cli)
            .arg("--version")
            .stdout(std::process::Stdio::null())
            .status();
        v.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    (pct(&v, 0.5), pct(&v, 0.95))
}
