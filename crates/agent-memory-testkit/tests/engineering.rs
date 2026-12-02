//! Engineering rules (plan §3) checked on the workspace: the file-size ratchet, `forbid(unsafe)`
//! in every crate, no regex in our code, no regex or tokio in the shipped closures, no OS
//! conditionals outside the platform crate.
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if p.is_dir() {
            if name != "target" && name != "fixtures" && !name.starts_with('.') {
                rs_files(&p, out);
            }
        } else if name.ends_with(".rs") {
            out.push(p);
        }
    }
}

fn ours() -> Vec<PathBuf> {
    let mut v = Vec::new();
    rs_files(&root().join("crates"), &mut v);
    rs_files(&root().join("apps"), &mut v);
    v.sort();
    v
}

/// Files allowed between the 800-line target and the 1,000-line hard cap. The ratchet only
/// shrinks: the generated prost parts are cut at 900 lines by the generator.
fn over_target_allowed(rel: &str) -> bool {
    rel.starts_with("crates/agent-memory-proto/src/gen/types_")
}

#[test]
fn file_size_ratchet() {
    let mut over_cap = Vec::new();
    let mut over_target = Vec::new();
    for f in ours() {
        let rel = f.strip_prefix(root()).unwrap_or(&f).to_string_lossy().replace("../", "");
        let lines = std::fs::read_to_string(&f).unwrap().lines().count();
        if lines > 1000 {
            over_cap.push(format!("{rel}: {lines}"));
        } else if lines > 800 && !over_target_allowed(&rel) {
            over_target.push(format!("{rel}: {lines}"));
        }
    }
    assert!(over_cap.is_empty(), "files over the 1,000-line hard cap: {over_cap:?}");
    assert!(
        over_target.is_empty(),
        "files over the 800-line target (split them): {over_target:?}"
    );
}

#[test]
fn every_crate_forbids_unsafe_code() {
    let mut roots = Vec::new();
    for dir in ["crates", "apps"] {
        for e in std::fs::read_dir(root().join(dir)).unwrap().flatten() {
            for f in ["src/lib.rs", "src/main.rs"] {
                let p = e.path().join(f);
                if p.exists() {
                    roots.push(p);
                }
            }
        }
    }
    assert!(roots.len() >= 6, "{roots:?}");
    for p in roots {
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(
            text.contains("#![forbid(unsafe_code)]"),
            "{} lacks #![forbid(unsafe_code)]",
            p.display()
        );
    }
    let ws = std::fs::read_to_string(root().join("Cargo.toml")).unwrap();
    assert!(ws.contains("unsafe_code = \"forbid\""), "the workspace lint forbids unsafe code");
}

#[test]
fn no_regex_and_no_os_conditionals_in_our_code() {
    let regex_use = ["regex", "::"].concat();
    let regex_new = ["Regex", "::new"].concat();
    let os_cfg = ["cfg(target", "_os"].concat();
    for f in ours() {
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(
            !text.contains(&regex_use) && !text.contains(&regex_new),
            "{} uses a regex",
            f.display()
        );
        assert!(
            !text.contains(&os_cfg),
            "{}: OS conditionals live only in agent-memory-platform",
            f.display()
        );
    }
}

/// `Cargo.lock` as `package → dependencies` (names only).
fn lock_graph() -> BTreeMap<String, Vec<String>> {
    let text = std::fs::read_to_string(root().join("Cargo.lock")).unwrap();
    let mut graph = BTreeMap::new();
    for block in text.split("[[package]]").skip(1) {
        let name = block
            .lines()
            .find_map(|l| l.strip_prefix("name = \""))
            .map(|n| n.trim_end_matches('"').to_string())
            .unwrap_or_default();
        let mut deps = Vec::new();
        if let Some(start) = block.find("dependencies = [") {
            for l in block[start..].lines().skip(1) {
                if l.starts_with(']') {
                    break;
                }
                let d = l.trim().trim_matches(|c| c == '"' || c == ',');
                deps.push(d.split(' ').next().unwrap_or_default().to_string());
            }
        }
        graph.insert(name, deps);
    }
    graph
}

fn closure(graph: &BTreeMap<String, Vec<String>>, from: &str) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    let mut stack = vec![from.to_string()];
    while let Some(n) = stack.pop() {
        if seen.insert(n.clone()) {
            stack.extend(graph.get(&n).cloned().unwrap_or_default());
        }
    }
    seen
}

#[test]
fn shipped_closures_have_no_regex_tokio_or_grpc() {
    let graph = lock_graph();
    let banned = [
        "regex",
        "regex-syntax",
        "regex-automata",
        "aho-corasick",
        "fancy-regex",
        "tokio",
        "tonic",
        "clap",
        "candle-transformers",
        "protox",
        "logos",
    ];
    for krate in ["agent-memory-proto", "agent-memory-core", "agent-memory-store-memory"] {
        let c = closure(&graph, krate);
        assert!(c.len() > 1, "{krate} not in Cargo.lock");
        let bad: Vec<_> = banned.iter().filter(|b| c.contains(**b)).collect();
        assert!(bad.is_empty(), "{krate} depends on {bad:?}");
    }
    // The host adapters' closure (agent-memory-proto, default features): no JSON library either.
    let proto = closure(&graph, "agent-memory-proto");
    assert!(proto.iter().all(|c| !c.starts_with("org-")), "no Agentic Org crate");
    assert!(!closure(&graph, "agent-memory-core").iter().any(|c| c.starts_with("org-")));
}
