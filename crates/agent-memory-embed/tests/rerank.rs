//! The cross-encoder port against onnxruntime's scores for the same checkpoint
//! (ms-marco-MiniLM-L6-v2, `spikes/rerank`). Needs `AGENT_MEMORY_RERANK_DIR`; skipped without it.

use std::path::PathBuf;
use std::time::Instant;

use agent_memory_core::ports::Reranker;
use agent_memory_embed::rerank::BertReranker;

fn dir() -> Option<PathBuf> {
    match std::env::var_os("AGENT_MEMORY_RERANK_DIR") {
        Some(d) if !d.is_empty() => Some(PathBuf::from(d)),
        _ => {
            use std::io::Write;
            let _ = writeln!(
                std::io::stderr(),
                "SKIPPED: cross-encoder parity: AGENT_MEMORY_RERANK_DIR is not set"
            );
            None
        }
    }
}

#[test]
fn minilm_matches_onnxruntime() {
    let Some(d) = dir() else { return };
    let r = BertReranker::load(&d, 256, 2).unwrap();
    let q1 = "Where did I go hiking last weekend?";
    let q2 = "What is my dog's name?";
    let a = r
        .score(
            q1,
            &[
                "Last Saturday I went hiking at Mount Tamalpais with my sister.",
                "I bought a new laptop for work, a ThinkPad X1.",
            ],
        )
        .unwrap();
    let b = r
        .score(
            q2,
            &[
                "My dog Biscuit loves the beach.",
                "The weather today is sunny with a chance of rain in the evening, so bring an umbrella just in case it changes.",
            ],
        )
        .unwrap();
    let want = [6.939_240_5_f32, -11.374_101, -4.888_797, -11.344_33];
    for (got, want) in a.iter().chain(&b).zip(want) {
        assert!((got - want).abs() < 1e-3, "{got} vs {want}");
    }
    // Speed: 20 passages of about 60 words, the default `rerank_top`.
    let p = "I went to the farmers market on Sunday morning and bought tomatoes, basil, fresh bread and a jar of honey from the stall near the fountain; then I met Sam for coffee and we talked about the trip to Lisbon we are planning for the spring.";
    let ps: Vec<&str> = vec![p; 20];
    r.score(q1, &ps).unwrap();
    let t = Instant::now();
    for _ in 0..5 {
        r.score(q1, &ps).unwrap();
    }
    eprintln!("20 pairs: {:.1} ms", t.elapsed().as_secs_f64() * 1000.0 / 5.0);
}

/// `cargo test --release --test rerank -- --ignored --nocapture`: the time of 20 pairs for any
/// model in `AGENT_MEMORY_RERANK_DIR` (2 threads).
#[test]
#[ignore]
fn speed_report() {
    let Some(d) = dir() else { return };
    let r = BertReranker::load(&d, 256, 2).unwrap();
    let q = "Where did I go hiking last weekend?";
    let p = "I went to the farmers market on Sunday morning and bought tomatoes, basil, fresh bread and a jar of honey from the stall near the fountain; then I met Sam for coffee and we talked about the trip to Lisbon we are planning for the spring.";
    let ps: Vec<&str> = vec![p; 20];
    r.score(q, &ps).unwrap();
    let t = Instant::now();
    for _ in 0..10 {
        r.score(q, &ps).unwrap();
    }
    eprintln!("{}: 20 pairs: {:.1} ms", d.display(), t.elapsed().as_secs_f64() * 100.0);
}
