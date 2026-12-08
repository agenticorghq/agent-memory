//! `agent-memory-bench recall-fusion`: how long recall's fusion, collapse, packing and rendering
//! take, in process, per query-length class at each store size, so that
//! `recall.fusion_reserve_ms` can be set from what was measured (A1a-9). Two numbers: `fuse+pack`
//! (the per-branch trace's last stage) and, for a call that hit the cut-off, `after cut-off`
//! (the call's end minus `D - R`), which is the time the reserve has to cover in the worst case.

use agent_memory_core::config::RecallConfig;
use agent_memory_core::ports::{SeqIds, SystemClock};
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_testkit::latency_store::{populate, query_of, vocabulary, Rng};
use agent_memory_testkit::BackendKind;

use super::recall::CLASSES;
use super::{load_avg, pct};

const A: &str = "agt_fusion";

pub fn run(sizes: &[usize], calls: usize) -> Result<(), String> {
    let embedder = agent_memory_testkit::load_embedder()?.ok_or("the model is required (AGENT_MEMORY_MODEL_DIR)")?;
    let vocab = vocabulary();
    let cfg = RecallConfig::default();
    println!(
        "# recall-fusion: fuse+pack and the time after the cut-off (load at start {})\n",
        load_avg()
    );
    println!(
        "recall.deadline_ms {} and fusion_reserve_ms {} (cut-off {} ms); times in ms\n",
        cfg.deadline_ms,
        cfg.fusion_reserve_ms,
        cfg.deadline_ms - cfg.fusion_reserve_ms
    );
    println!("| memories | class | n | fuse+pack p50 | p95 | p99 | max | late calls | after cut-off p50 | p99 | max |\n|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|");
    let mut all_fuse: Vec<f64> = Vec::new();
    let mut all_post: Vec<f64> = Vec::new();
    for &size in sizes {
        let inst = BackendKind::SqliteNormal.make()?;
        let engine = Engine::open(
            EngineConfig::default(),
            inst.backend.clone(),
            std::sync::Arc::new(SystemClock),
            std::sync::Arc::new(SeqIds::new(11)),
        )
        .with_embedder(embedder.clone());
        let made = engine.handle_json(
            &Caller::admin("adm"),
            "AgentCreate",
            &format!("{{\"meta\":{{}},\"input\":{{\"agent_id\":\"{A}\",\"display_name\":\"fusion\"}}}}"),
        );
        if !made.ok() {
            return Err(format!("{:?}", made.raw().error));
        }
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        populate(&engine, A, size, embedder.as_ref(), &vocab, &mut rng, &mut |l| eprintln!("  {l}"))?;
        engine.set_recall_trace(true);
        let caller = Caller::agent(A, "dev_fusion");
        let one = |q: &str| {
            let body = serde_json::json!({"meta": {"agent": A, "render": "none"}, "input": {"query": q}});
            engine.handle_json(&caller, "Recall", &body.to_string())
        };
        for _ in 0..5 {
            one("warming the index with a few words of the vocabulary");
            let _ = engine.take_recall_trace();
        }
        for (label, words) in CLASSES {
            let mut fuse = Vec::new();
            let mut post = Vec::new();
            for _ in 0..calls {
                let q = query_of(&vocab, &mut rng, words);
                one(&q);
                if let Some(mut t) = engine.take_recall_trace() {
                    t.finish_embedding(std::time::Duration::from_millis(1_000));
                    fuse.push(t.fuse_pack_us as f64 / 1000.0);
                    if t.late {
                        post.push((t.total_us as f64 / 1000.0) - (cfg.deadline_ms - cfg.fusion_reserve_ms) as f64);
                    }
                }
            }
            println!(
                "| {size} | {label} | {} | {:.2} | {:.2} | {:.2} | {:.2} | {} | {:.2} | {:.2} | {:.2} |",
                fuse.len(),
                pct(&fuse, 0.5),
                pct(&fuse, 0.95),
                pct(&fuse, 0.99),
                fuse.iter().cloned().fold(0.0, f64::max),
                post.len(),
                pct(&post, 0.5),
                pct(&post, 0.99),
                post.iter().cloned().fold(0.0, f64::max)
            );
            all_fuse.extend(fuse);
            all_post.extend(post);
        }
    }
    println!(
        "\nall classes and sizes: fuse+pack p50 {:.2} p95 {:.2} p99 {:.2} p99.9 {:.2} max {:.2}; after the cut-off (late calls only, {}): p50 {:.2} p99 {:.2} max {:.2}",
        pct(&all_fuse, 0.5),
        pct(&all_fuse, 0.95),
        pct(&all_fuse, 0.99),
        pct(&all_fuse, 0.999),
        all_fuse.iter().cloned().fold(0.0, f64::max),
        all_post.len(),
        pct(&all_post, 0.5),
        pct(&all_post, 0.99),
        all_post.iter().cloned().fold(0.0, f64::max)
    );
    println!("load at end {}", load_avg());
    Ok(())
}
