//! Query latency with one, two and four threads, on an idle CPU and on a saturated one:
//! `cargo run --release -p agent-memory-embed --example contention -- <model dir> [verifier dir]`.
//! The load is one spinning process per CPU, like a parallel build. `LOAD_NICE=10` runs it at that
//! niceness, which has the same effect as giving the daemon more CPU weight.
use std::path::PathBuf;
use std::process::{Child, Command};
use std::time::Instant;

use agent_memory_core::ports::{Embedder, Purpose, Verifier};
use agent_memory_embed::verifier::BertVerifier;
use agent_memory_embed::{EmbedConfig, GraniteEmbedder, WeightQuant};

const SHORT: &str = "Who leads the billing team now?";
const MEDIUM: &str = "Before the April move, which of the two warehouses did Ana say the spare parts were kept in, and who had the key?";

fn report(name: &str, mut run: impl FnMut()) {
    for _ in 0..5 {
        run();
    }
    let mut ms: Vec<f64> = (0..120)
        .map(|_| {
            let t = Instant::now();
            run();
            t.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    ms.sort_by(f64::total_cmp);
    println!("{name:<34} p50 {:6.1}  p95 {:6.1}  max {:6.1}", ms[60], ms[114], ms[119]);
}

fn burn(processes: usize) -> Vec<Child> {
    let nice = std::env::var("LOAD_NICE").unwrap_or_else(|_| "0".into());
    let me = std::env::current_exe().expect("this program");
    (0..processes)
        .map(|_| {
            Command::new("nice")
                .arg("-n")
                .arg(&nice)
                .arg(&me)
                .arg("burn")
                .spawn()
                .expect("load")
        })
        .collect()
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("burn") {
        let mut x = 1.0f64;
        loop {
            x = std::hint::black_box(x * 1.000_000_1 + 1e-9);
        }
    }
    let mut args = std::env::args().skip(1).map(PathBuf::from);
    let granite = args.next().expect("usage: contention <model dir> [verifier dir]");
    let verifier = args.next();
    let cpus = std::thread::available_parallelism().map_or(1, |n| n.get());
    for busy in [0, cpus] {
        let load = burn(busy);
        for threads in [1, 2, 4] {
            let cfg = EmbedConfig {
                query_threads: threads,
                ..Default::default()
            };
            let g = GraniteEmbedder::load_from(&granite, &cfg).expect("embedder");
            for (name, text) in [("short", SHORT), ("medium", MEDIUM)] {
                let tokens = g.token_ids(text).expect("tokens").len();
                report(&format!("busy {busy} threads {threads} {name} ({tokens} tok)"), || {
                    g.embed(Purpose::Query, &[text]).expect("embed");
                });
            }
            if let Some(dir) = &verifier {
                let v = BertVerifier::load(dir, 160, threads, WeightQuant::VERIFIER.or_env()).expect("verifier");
                let mut n = 0;
                report(&format!("busy {busy} threads {threads} verify 4 pairs"), || {
                    // New texts each time: the verifier remembers the scores of recent pairs.
                    let texts: Vec<String> = (n..n + 4)
                        .map(|i| format!("Ana moved to search in March, and Bo leads billing now ({i})."))
                        .collect();
                    n += 4;
                    let pairs: Vec<(&str, &str)> = texts.iter().map(|t| (SHORT, t.as_str())).collect();
                    v.verify(&pairs).expect("verify");
                });
            }
        }
        for mut process in load {
            let _ = process.kill();
            let _ = process.wait();
        }
    }
}
