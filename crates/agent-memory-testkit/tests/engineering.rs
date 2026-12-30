//! Engineering rules (plan §3) checked on the workspace: the file-size ratchet, `forbid(unsafe)`
//! in every crate except the files of `.github/unsafe.allow`, no regex in our code, no regex or
//! tokio in the shipped closures (with the embedder's documented exception), no OS conditionals
//! outside the platform crate.
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn files(dir: &Path, kinds: &[&str], out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if p.is_dir() {
            // Build output and installed packages aren't ours.
            let skip = ["target", "node_modules", "dist", "fixtures"];
            if !skip.contains(&name.as_str()) && !name.starts_with('.') {
                files(&p, kinds, out);
            }
        } else if p.extension().is_some_and(|x| kinds.iter().any(|k| x == *k)) {
            out.push(p);
        }
    }
}

fn ours() -> Vec<PathBuf> {
    let mut v = Vec::new();
    files(&root().join("crates"), &["rs"], &mut v);
    files(&root().join("apps"), &["rs"], &mut v);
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

/// The program is `agent-memoryd`. No help, hint or document may name it without the hyphen.
#[test]
fn the_daemon_is_named_as_it_is_installed() {
    // In two parts, so that this file doesn't name it wrongly itself.
    let wrong = concat!("agent", "memoryd");
    let mut texts = Vec::new();
    let kinds = ["rs", "md", "toml", "py", "sh", "ts", "tsx", "mjs", "html", "conf", "policy"];
    files(&root(), &kinds, &mut texts);
    texts.retain(|f| std::fs::read_to_string(f).unwrap().contains(wrong));
    assert!(texts.is_empty(), "{wrong} is not a program, write agent-memoryd: {texts:?}");
}

/// `.github/unsafe.allow`: the files allowed to contain `unsafe` (plan §3).
fn unsafe_allow() -> Vec<String> {
    let text = std::fs::read_to_string(root().join(".github/unsafe.allow")).unwrap_or_default();
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| l.split(" | ").next().unwrap_or_default().trim().to_string())
        .collect()
}

/// Whether the code of a file (comments stripped) uses `unsafe`.
fn uses_unsafe(text: &str) -> bool {
    let word = ["un", "safe"].concat();
    text.lines().any(|l| {
        let code = l.split("//").next().unwrap_or_default();
        // Drop string literals (messages may name the keyword).
        let mut bare = String::new();
        let (mut in_str, mut prev) = (false, ' ');
        for c in code.chars() {
            if c == '"' && prev != '\\' {
                in_str = !in_str;
            } else if !in_str {
                bare.push(c);
            }
            prev = c;
        }
        let code = bare.as_str();
        code.match_indices(&word).any(|(i, _)| {
            let before = code[..i].chars().last();
            let after = code[i + word.len()..].chars().next();
            before.is_none_or(|c| !(c.is_alphanumeric() || c == '_')) && after.is_none_or(|c| !(c.is_alphanumeric() || c == '_'))
        })
    })
}

#[test]
fn unsafe_only_in_allow_listed_files() {
    let allow = unsafe_allow();
    for a in &allow {
        assert!(root().join(a).exists(), ".github/unsafe.allow lists a missing file: {a}");
    }
    let mut roots = Vec::new();
    for dir in ["crates", "apps"] {
        for e in std::fs::read_dir(root().join(dir)).unwrap().flatten() {
            for f in ["src/lib.rs", "src/main.rs"] {
                let p = e.path().join(f);
                if p.exists() {
                    roots.push((e.path(), p));
                }
            }
        }
    }
    assert!(roots.len() >= 6, "{roots:?}");
    for (krate, p) in roots {
        let text = std::fs::read_to_string(&p).unwrap();
        let rel_crate = krate.strip_prefix(root()).unwrap_or(&krate).to_string_lossy().replace("../", "");
        if text.contains("#![forbid(unsafe_code)]") {
            continue;
        }
        // A crate that relaxes forbid must deny instead and own an allow-listed file.
        assert!(
            text.contains("#![deny(unsafe_code)]"),
            "{} lacks #![forbid(unsafe_code)]",
            p.display()
        );
        assert!(
            allow.iter().any(|a| a.starts_with(&format!("{rel_crate}/"))),
            "{rel_crate} relaxes forbid(unsafe_code) without an entry in .github/unsafe.allow"
        );
    }
    for f in ours() {
        let rel = f.strip_prefix(root()).unwrap_or(&f).to_string_lossy().replace("../", "");
        let text = std::fs::read_to_string(&f).unwrap();
        if uses_unsafe(&text) {
            assert!(allow.contains(&rel), "{rel} uses unsafe but is not in .github/unsafe.allow");
            let blocks = text
                .lines()
                .filter(|l| l.contains(&[["un", "safe"].concat(), " {".into()].concat()))
                .count();
            let safety = text.matches("// SAFETY:").count();
            assert!(safety >= blocks, "{rel}: every unsafe block needs a // SAFETY: comment");
        }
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
        let in_platform = f.to_string_lossy().contains("crates/agent-memory-platform/");
        assert!(
            in_platform || !text.contains(&os_cfg),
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
    for krate in [
        "agent-memory-proto",
        "agent-memory-core",
        "agent-memory-store-memory",
        "agent-memory-store-sqlite",
    ] {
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

/// Plan §3's dependency exception: `tokenizers`, `regex` (with `regex-automata`, `regex-syntax`,
/// `aho-corasick`), `fancy-regex`, `zip` and `rand` (with `rand_distr`, `float8`), pulled by
/// `tokenizers` and by `candle-core` 0.11.1, inside `agent-memory-embed` only.
const EMBED_EXCEPTION: &[&str] = &[
    "tokenizers",
    "regex",
    "regex-automata",
    "regex-syntax",
    "aho-corasick",
    "fancy-regex",
    "zip",
    "rand",
    "rand_distr",
    "float8",
];

#[test]
fn the_embed_exception_stays_in_agent_memory_embed() {
    let graph = lock_graph();
    let embed = closure(&graph, "agent-memory-embed");
    assert!(
        embed.contains("tokenizers") && embed.contains("candle-core"),
        "agent-memory-embed links the model"
    );
    // The codegen tool (never shipped) has its own regex through prost-build and protox (E0).
    let tool = closure(&graph, "agent-memory-codegen");
    // The key helper (P2 C8, feature `tpm`) gets `regex` through tss-esapi; it is its own binary,
    // never linked by the light CLI or the server (`light_cli_closure_budget` bans it).
    let keys = closure(&graph, "agent-memory-keys");
    for krate in graph.keys().filter(|k| k.starts_with("agent-memory")) {
        if krate == "agent-memory-embed"
            || krate == "agent-memory-codegen"
            || krate == "agent-memory-keys"
            || closure(&graph, krate).contains("agent-memory-embed")
        {
            continue;
        }
        let c = closure(&graph, krate);
        let bad: Vec<_> = EMBED_EXCEPTION.iter().filter(|b| c.contains(**b)).collect();
        assert!(
            bad.is_empty(),
            "{krate} depends on {bad:?}: the exception is agent-memory-embed's alone"
        );
    }
    // No other crate depends on them: every direct dependent is inside the embedder's closure (or
    // the codegen tool's).
    for (pkg, deps) in &graph {
        if deps.iter().any(|d| EMBED_EXCEPTION.contains(&d.as_str())) {
            assert!(
                embed.contains(pkg) || tool.contains(pkg) || keys.contains(pkg),
                "{pkg} depends on {:?} outside agent-memory-embed",
                deps.iter().filter(|d| EMBED_EXCEPTION.contains(&d.as_str())).collect::<Vec<_>>()
            );
        }
    }
    // `ureq` is allowed here alone besides the extract crate: the model download (plan P1a-A5,
    // feature `download`, never in the light CLI).
    for banned in ["tokio", "candle-transformers", "onig", "onig_sys", "hf-hub", "reqwest"] {
        assert!(!embed.contains(banned), "agent-memory-embed depends on {banned}");
    }
}

/// I2's budget note: blocking HTTPS (`ureq` with rustls) for the live extractor adapters, in
/// `agent-memory-extract` only. Neither the core, the proto crate, the stores, the embedder nor the
/// codegen tool may reach it; the crates that depend on the extract crate (the testkit and the
/// bench, which run workers) see it through that one edge, and the only crate with a direct edge
/// to `ureq` is the extract crate itself, and (P1a-A5) the embedder's model download, which the
/// light CLI never links.
#[test]
fn http_and_tls_stay_in_agent_memory_extract() {
    let graph = lock_graph();
    let http = ["ureq", "ureq-proto", "rustls", "rustls-webpki", "ring", "webpki-roots", "flate2"];
    let extract = closure(&graph, "agent-memory-extract");
    for lib in ["ureq", "rustls"] {
        assert!(extract.contains(lib), "agent-memory-extract links {lib}");
    }
    for krate in [
        "agent-memory-proto",
        "agent-memory-core",
        "agent-memory-store-memory",
        "agent-memory-store-sqlite",
        "agent-memory-codegen",
    ] {
        let c = closure(&graph, krate);
        let bad: Vec<_> = http.iter().filter(|h| c.contains(**h)).collect();
        assert!(
            bad.is_empty(),
            "{krate} depends on {bad:?}: HTTP and TLS belong to agent-memory-extract"
        );
    }
    // Any other workspace crate reaches them only through the extract crate, except the transport
    // crates of P0: the platform crate (`ring` for the key files), the light CLI and the server
    // (`rustls` with `ring`: the CLI's TLS client and the server's TLS listener; their own closure
    // tests are `light_cli_closure_budget` and `server_closure`).
    let transport_crates = [
        "agent-memory-platform",
        "agent-memory-cli",
        "agent-memory-server",
        "agent-memory",
        "agent-memoryd",
        // P2 C8: the key helper hashes with `ring`, as the platform crate does.
        "agent-memory-keys",
    ];
    for krate in graph.keys().filter(|k| {
        k.starts_with("agent-memory")
            && *k != "agent-memory-extract"
            && *k != "agent-memory-embed"
            && !transport_crates.contains(&k.as_str())
    }) {
        let c = closure(&graph, krate);
        if http.iter().any(|h| c.contains(*h)) {
            assert!(
                c.contains("agent-memory-extract"),
                "{krate} reaches HTTP or TLS other than through agent-memory-extract"
            );
        }
    }
    // Direct edges to the HTTP client: the extract crate alone.
    for (pkg, deps) in &graph {
        if deps.iter().any(|d| d == "ureq") {
            assert!(
                pkg == "agent-memory-extract" || pkg == "agent-memory-embed",
                "{pkg} depends on ureq directly"
            );
        }
    }
    // The workers' dependencies are not tokio and not a regex engine either.
    for banned in ["tokio", "regex", "regex-automata", "hyper", "reqwest", "native-tls", "openssl"] {
        assert!(!extract.contains(banned), "agent-memory-extract depends on {banned}");
    }
}

/// The packages one binary links (normal dependencies, proc-macro crates and what only they pull
/// in left out), by name, from `cargo tree`.
fn linked_crates(package: &str) -> BTreeSet<String> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let out = std::process::Command::new(cargo)
        .args([
            "tree",
            "--offline",
            "--locked",
            "-p",
            package,
            "-e",
            "normal,no-proc-macro",
            "--prefix",
            "none",
            "--format",
            "{p}",
        ])
        .current_dir(root())
        .output()
        .expect("cargo tree");
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .map(str::to_string)
        .collect()
}

/// SC-3, A0-4: the light CLI links at most 25 crates and none of a database, `candle`, `tokio`,
/// `hyper`, `serde_json`, `aws-lc-rs`, OpenSSL, a D-Bus client, a TPM or FIDO2 library; its TLS is
/// `rustls` with `ring`; it parses with `lexopt`, not `clap`.
#[test]
fn light_cli_closure_budget() {
    let linked = linked_crates("agent-memory");
    assert!(
        linked.len() <= 25,
        "the light CLI links {} crates (budget 25): {linked:?}",
        linked.len()
    );
    for banned in [
        "rusqlite",
        "libsqlite3-sys",
        "turso",
        "libsql",
        "postgres",
        "candle-core",
        "candle-nn",
        "tokenizers",
        "tokio",
        "hyper",
        "axum",
        "tonic",
        "h2",
        "serde_json",
        "serde",
        "aws-lc-rs",
        "aws-lc-sys",
        "openssl",
        "openssl-sys",
        "native-tls",
        "zbus",
        "dbus",
        "libdbus-sys",
        "tss-esapi",
        "tss-esapi-sys",
        "agent-memory-keys",
        "libfido2-sys",
        "hidapi",
        "clap",
        "regex",
        "blake3",
        "agent-memory-core",
        "agent-memory-server",
        "agent-memory-store-sqlite",
        "agent-memory-store-memory",
        "agent-memory-embed",
        "agent-memory-extract",
        "ureq",
    ] {
        assert!(!linked.contains(banned), "the light CLI links {banned}");
    }
    for needed in ["rustls", "ring", "lexopt", "prost"] {
        assert!(linked.contains(needed), "the light CLI links {needed}: {linked:?}");
    }
    // The entry points are short files (plan §2).
    for app in ["apps/agent-memory/src/main.rs", "apps/agent-memoryd/src/main.rs"] {
        let main = std::fs::read_to_string(root().join(app)).unwrap();
        assert!(main.lines().count() <= 50, "{app} is {} lines", main.lines().count());
    }
}

/// The server: threads and blocking I/O, no async runtime and no second TLS stack.
#[test]
fn server_closure() {
    let linked = linked_crates("agent-memoryd");
    for banned in [
        "tokio",
        "hyper",
        "axum",
        "tonic",
        "h2",
        "aws-lc-rs",
        "aws-lc-sys",
        "openssl",
        "openssl-sys",
        "native-tls",
        "clap",
        "candle-core",
    ] {
        assert!(!linked.contains(banned), "agent-memoryd links {banned}");
    }
    for needed in ["rustls", "ring", "rcgen", "rusqlite", "lexopt"] {
        assert!(linked.contains(needed), "agent-memoryd links {needed}");
    }
}

/// The platform crate is the only `libc` user among ours: nothing else calls into libc directly.
#[test]
fn libc_belongs_to_the_platform_crate() {
    let graph = lock_graph();
    for (pkg, deps) in &graph {
        if pkg.starts_with("agent-memory") && deps.iter().any(|d| d == "libc") {
            assert_eq!(pkg, "agent-memory-platform", "{pkg} depends on libc directly");
        }
    }
}
