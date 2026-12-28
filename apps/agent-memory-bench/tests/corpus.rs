//! The corpus tools (plan A12): `corpus-embed` is deterministic and resumes after an interruption
//! (a torn last row is cut off), and `s3-real` runs its two gates end to end on a tiny corpus.
//! Needs the model (`AGENT_MEMORY_MODEL_DIR`); skipped visibly without it.
#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::process::Command;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn model() -> Option<PathBuf> {
    let r = root();
    let default = PathBuf::from("spikes/embed-candle/models/granite");
    let dir = std::env::var_os("AGENT_MEMORY_MODEL_DIR").map(PathBuf::from).unwrap_or(default);
    let dir = if dir.is_relative() { r.join(dir) } else { dir };
    if dir.join("model.safetensors").is_file() {
        Some(dir)
    } else {
        assert!(
            std::env::var("AGENT_MEMORY_REQUIRE_MODEL").unwrap_or_default().is_empty(),
            "the model is required but {} holds none",
            dir.display()
        );
        eprintln!("SKIPPED: no model at {}", dir.display());
        None
    }
}

fn bench(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_agent-memory-bench")).args(args).output().unwrap()
}

#[test]
fn corpus_embed_resumes_and_is_deterministic() {
    let Some(m) = model() else { return };
    let dir = std::env::temp_dir().join(format!("am-corpus-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let input = dir.join("c.jsonl");
    let rows: String = (0..70)
        .map(|i| {
            format!(
                "{{\"rid\":{},\"title\":\"T{i}\",\"text\":\"sentence number {i} about the weather in town {}\"}}\n",
                i + 1,
                i % 7
            )
        })
        .collect();
    std::fs::write(&input, rows).unwrap();
    let (full, part) = (dir.join("full.f32"), dir.join("part.f32"));
    let run = |out: &PathBuf| {
        let o = bench(&[
            "corpus-embed",
            "--model",
            m.to_str().unwrap(),
            "--in",
            input.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
            "--title-field",
            "title",
            "--threads",
            "2",
        ]);
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    };
    run(&full);
    let bytes = std::fs::read(&full).unwrap();
    assert_eq!(bytes.len(), 70 * 384 * 4);
    // Interrupted after 31 rows and a torn half row: resumes and ends byte-identical.
    std::fs::write(&part, &bytes[..31 * 384 * 4 + 700]).unwrap();
    run(&part);
    assert_eq!(std::fs::read(&part).unwrap(), bytes, "the resumed run equals the uninterrupted one");
    // Unit norm.
    let first: Vec<f32> = bytes[..384 * 4]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect();
    let norm: f32 = first.iter().map(|x| x * x).sum::<f32>().sqrt();
    assert!((norm - 1.0).abs() < 1e-3, "{norm}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn s3_real_runs_both_gates_on_a_tiny_corpus() {
    let Some(m) = model() else { return };
    let dir = std::env::temp_dir().join(format!("am-s3real-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for d in ["nq", "wiki"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    // Wiki: 600 sentences, 40 queries (sentences of the corpus themselves). NQ: 300 passages, 20 queries.
    let words = [
        "river", "bridge", "stone", "market", "winter", "garden", "harbour", "forest", "castle", "valley",
    ];
    let sent = |i: usize| {
        format!(
            "The {} near the {} was built in {} and rebuilt after the {} flood number {i}.",
            words[i % 10],
            words[(i / 10) % 10],
            1500 + i % 400,
            words[(i / 7) % 10]
        )
    };
    let corpus: String = (0..600)
        .map(|i| format!("{{\"rid\":{},\"text\":\"{}\"}}\n", i + 1, sent(i)))
        .collect();
    std::fs::write(dir.join("wiki/corpus_100k.jsonl"), corpus).unwrap();
    let wq: String = (0..40)
        .map(|i| format!("{{\"qid\":\"w{i}\",\"text\":\"{}\"}}\n", sent(i * 13 + 3)))
        .collect();
    std::fs::write(dir.join("wiki/queries.jsonl"), wq).unwrap();
    let nqc: String = (0..300)
        .map(|i| {
            format!(
                "{{\"rid\":{},\"id\":\"d{i}\",\"title\":\"{}\",\"text\":\"{}\"}}\n",
                i + 1,
                words[i % 10],
                sent(i)
            )
        })
        .collect();
    std::fs::write(dir.join("nq/corpus.jsonl"), nqc).unwrap();
    let nqq: String = (0..20)
        .map(|i| {
            format!(
                "{{\"qid\":\"q{i}\",\"text\":\"which {} was rebuilt after flood {}\"}}\n",
                words[i % 10],
                i * 7
            )
        })
        .collect();
    std::fs::write(dir.join("nq/queries.jsonl"), nqq).unwrap();
    let qrels: String = (0..20).map(|i| format!("q{i}\t{}\t1\n", i * 7 + 1)).collect();
    std::fs::write(dir.join("nq/qrels.tsv"), qrels).unwrap();
    for (inp, out, query) in [
        ("wiki/corpus_100k.jsonl", "wiki/c100k.f32", false),
        ("wiki/queries.jsonl", "wiki/queries.f32", true),
        ("nq/queries.jsonl", "nq/queries.f32", true),
    ] {
        let (i, o) = (dir.join(inp), dir.join(out));
        let mut args = vec![
            "corpus-embed",
            "--model",
            m.to_str().unwrap(),
            "--in",
            i.to_str().unwrap(),
            "--out",
            o.to_str().unwrap(),
            "--threads",
            "2",
        ];
        if query {
            args.push("--query");
        }
        let r = bench(&args);
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    }
    let r = bench(&[
        "s3-real",
        "--corpora",
        dir.to_str().unwrap(),
        "--out",
        dir.join("report.md").to_str().unwrap(),
    ]);
    let out = String::from_utf8_lossy(&r.stdout).to_string();
    assert!(
        out.contains("A1a-8") && out.contains("A1a-3"),
        "{out}\n{}",
        String::from_utf8_lossy(&r.stderr)
    );
    assert!(out.contains("held-out sentences") && out.contains("NDCG@10"), "{out}");
    let _ = std::fs::remove_dir_all(dir);
}
