//! `agent-memory-codegen [extract|generate|all|check] [--root <dir>]`
//!
//! - `extract`: writes `proto/agentmemory/v1/*.proto` from the blocks of interfaces §14.
//! - `generate`: writes `envelopes.proto` and `agent-memory-proto/src/gen/*` from the protos.
//! - `all` (default): both. `check`: exits 1 when anything on disk differs.
#![forbid(unsafe_code)]

use agent_memory_codegen as cg;

fn main() {
    let mut args = std::env::args().skip(1);
    let mut cmd = String::from("all");
    let mut root = cg::workspace_root();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--root" => root = args.next().map(Into::into).unwrap_or(root),
            "extract" | "generate" | "all" | "check" => cmd = a,
            _ => fail(&format!(
                "unknown argument {a:?}; usage: agent-memory-codegen [extract|generate|all|check] [--root <dir>]"
            )),
        }
    }
    let run = |outputs: Result<cg::Outputs, String>, write: bool| -> Vec<String> {
        let outputs = outputs.unwrap_or_else(|e| fail(&e));
        if write {
            cg::write(&root, &outputs).unwrap_or_else(|e| fail(&e));
            vec![]
        } else {
            cg::diff(&root, &outputs)
        }
    };
    let bad = match cmd.as_str() {
        "extract" => run(cg::extract_protos(&root), true),
        "generate" => run(cg::generate(&root), true),
        "check" => {
            let mut bad = run(cg::extract_protos(&root), false);
            bad.extend(run(cg::generate(&root), false));
            bad
        }
        _ => {
            run(cg::extract_protos(&root), true);
            run(cg::generate(&root), true)
        }
    };
    if !bad.is_empty() {
        fail(&format!("out of date:\n  {}", bad.join("\n  ")));
    }
}

fn fail(msg: &str) -> ! {
    eprintln!("agent-memory-codegen: {msg}");
    std::process::exit(1)
}
