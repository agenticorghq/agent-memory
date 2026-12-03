//! `agent-memory-bench run --suite <S1..S11|all> --backend <memory|sqlite> --out report.json
//! [--md <file>] [--fixtures <dir>]`: writes the JSON report and the Markdown summary (evaluation §7).
//! `sqlite` runs every trace mode on a fresh data root with FULL commits (design A);
//! `sqlite-normal` uses NORMAL commits. With `AGENT_MEMORY_MODEL_DIR` set (a relative path is
//! taken from the workspace root) the real embedder runs and recall uses its vector generator;
//! without it recall runs lexical + graph and the report says so. `AGENT_MEMORY_REQUIRE_MODEL=1`
//! makes a missing model an error.
//!
//! `agent-memory-bench lexical [--rows N] [--queries N] [--backend sqlite|memory]`: H16 per query
//! class at 10k memories (evaluation §5).
#![forbid(unsafe_code)]

mod lexical;

const USAGE: &str = "usage: agent-memory-bench run --suite <S1..S11|all> --backend <memory|sqlite|sqlite-normal> --out <report.json> [--md <summary.md>] [--fixtures <dir>]
       agent-memory-bench lexical [--rows <n>] [--queries <n>] [--backend <memory|sqlite|sqlite-normal>]";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (mut suite, mut backend, mut out, mut md, mut fixtures) = (
        "all".to_string(),
        "memory".to_string(),
        None,
        None,
        agent_memory_testkit::trace::fixtures_dir(),
    );
    let mut it = args.iter();
    match it.next().map(String::as_str) {
        Some("run") => {}
        Some("lexical") => {
            let (mut rows, mut queries, mut backend) = (10_000usize, 300usize, "sqlite".to_string());
            while let Some(a) = it.next() {
                let mut val = || it.next().cloned().unwrap_or_else(|| fail(USAGE, 2));
                match a.as_str() {
                    "--rows" => rows = val().parse().unwrap_or_else(|_| fail(USAGE, 2)),
                    "--queries" => queries = val().parse().unwrap_or_else(|_| fail(USAGE, 2)),
                    "--backend" => backend = val(),
                    _ => fail(USAGE, 2),
                }
            }
            let kind = agent_memory_testkit::BackendKind::parse(&backend).unwrap_or_else(|| fail(USAGE, 2));
            print!("{}", lexical::run(rows, queries, kind).unwrap_or_else(|e| fail(&e, 1)));
            return;
        }
        _ => fail(USAGE, 2),
    }
    while let Some(a) = it.next() {
        let mut val = || it.next().cloned().unwrap_or_else(|| fail(USAGE, 2));
        match a.as_str() {
            "--suite" => suite = val(),
            "--backend" => backend = val(),
            "--out" => out = Some(std::path::PathBuf::from(val())),
            "--md" => md = Some(std::path::PathBuf::from(val())),
            "--fixtures" => fixtures = std::path::PathBuf::from(val()),
            _ => fail(USAGE, 2),
        }
    }
    let Some(kind) = agent_memory_testkit::BackendKind::parse(&backend) else {
        fail(USAGE, 2)
    };
    let embedder = agent_memory_testkit::load_embedder().unwrap_or_else(|e| fail(&e, 1));
    eprintln!(
        "agent-memory-bench: {}",
        if embedder.is_some() {
            "the real embedder is loaded: vector generator on"
        } else {
            "no model (AGENT_MEMORY_MODEL_DIR unset): lexical + graph only, vector-dependent gates n/a"
        }
    );
    let opts = agent_memory_testkit::RunOptions { backend: kind, embedder };
    let report = agent_memory_testkit::run_suite_with(&fixtures, &suite, &opts).unwrap_or_else(|e| fail(&e, 1));
    let summary = report.to_markdown();
    if let Some(path) = out {
        let json = serde_json::to_string_pretty(&report.to_json()).unwrap_or_default();
        std::fs::write(&path, json + "\n").unwrap_or_else(|e| fail(&format!("{}: {e}", path.display()), 1));
        let md_path = md.unwrap_or_else(|| path.with_extension("md"));
        std::fs::write(&md_path, &summary).unwrap_or_else(|e| fail(&format!("{}: {e}", md_path.display()), 1));
    }
    print!("{summary}");
}

fn fail(msg: &str, code: i32) -> ! {
    eprintln!("agent-memory-bench: {msg}");
    std::process::exit(code)
}
