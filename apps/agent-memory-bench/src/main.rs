//! `agent-memory-bench run --suite <S1..S11|all> --backend <memory|sqlite> --out report.json
//! [--md <file>] [--fixtures <dir>]`: writes the JSON report and the Markdown summary (evaluation §7).
//! `sqlite` runs every trace mode on a fresh data root with FULL commits (design A);
//! `sqlite-normal` uses NORMAL commits.
#![forbid(unsafe_code)]

const USAGE: &str =
    "usage: agent-memory-bench run --suite <S1..S11|all> --backend <memory|sqlite|sqlite-normal> --out <report.json> [--md <summary.md>] [--fixtures <dir>]";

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
    if it.next().map(String::as_str) != Some("run") {
        fail(USAGE, 2);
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
    let report = agent_memory_testkit::run_suite_on(&fixtures, &suite, kind).unwrap_or_else(|e| fail(&e, 1));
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
