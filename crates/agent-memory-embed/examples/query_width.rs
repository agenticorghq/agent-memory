//! Compare single-query Granite paths at exact encoder widths, including
//! special tokens. The model runs on every call, outside the Recall cache.
//! Usage: cargo run --release --locked -p agent-memory-embed --example query_width -- 100
#![forbid(unsafe_code)]

use agent_memory_core::ports::{Embedder, Purpose};
use agent_memory_embed::{EmbedConfig, GraniteEmbedder};
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let calls = std::env::args().nth(1).map(|v| v.parse::<usize>()).transpose()?.unwrap_or(100);
    if !(1..=10_000).contains(&calls) {
        return Err("choose 1 to 10000 samples per width".into());
    }
    let started = Instant::now();
    let model = GraniteEmbedder::load(&EmbedConfig::default())?;
    eprintln!("load_ms {}", started.elapsed().as_millis());
    let prefix = &model.space().query_prefix;
    let mut inputs = Vec::new();
    for width in [8, 16, 24, 25, 32, 33, 34, 35] {
        let mut query = String::new();
        for word in ["the", "a", "in", "on", "it"] {
            for n in 1..=width {
                let text = vec![word; n].join(" ");
                if model.token_ids(&format!("{prefix}{text}"))?.len() == width {
                    query = text;
                    break;
                }
            }
            if !query.is_empty() {
                break;
            }
        }
        if query.is_empty() {
            return Err(format!("could not construct a {width}-token input").into());
        }
        model.embed(Purpose::Query, &[&query])?;
        inputs.push((width, query, Vec::with_capacity(calls)));
    }
    // Rotate the starting width so every condition sees the same machine
    // state over time. Do not mix document or batched queries into this test.
    let len = inputs.len();
    for trial in 0..calls {
        for offset in 0..len {
            let (_, query, times) = &mut inputs[(trial + offset) % len];
            let start = Instant::now();
            let output = model.embed(Purpose::Query, &[query])?;
            times.push(start.elapsed().as_micros());
            assert_eq!(output[0].len(), model.space().dims as usize);
            assert!(output[0].iter().all(|v| v.is_finite()));
        }
    }
    println!("tokens calls p50_us p95_us p99_us");
    for (width, _, mut times) in inputs {
        times.sort_unstable();
        let pct = |p| times[calls * p / 100];
        println!("{width} {calls} {} {} {}", pct(50), pct(95), pct(99));
    }
    Ok(())
}
