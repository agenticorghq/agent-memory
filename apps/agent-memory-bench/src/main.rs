//! `agent-memory-bench run --suite <S1..S11|all> --backend <memory|sqlite> --out report.json
//! [--md <file>] [--fixtures <dir>]`: writes the JSON report and the Markdown summary (evaluation §7).
//! `sqlite` runs every trace mode on a fresh data root with FULL commits (design A);
//! `sqlite-normal` uses NORMAL commits. With `AGENT_MEMORY_MODEL_DIR` set (a relative path is
//! taken from the workspace root) the real embedder runs and recall uses its vector generator;
//! without it recall runs lexical + graph and the report says so. `AGENT_MEMORY_REQUIRE_MODEL=1`
//! makes a missing model an error.
//!
//! `--server` runs every trace through the server layer (agent calls with access tokens issued by
//! the credential service; P1a A13), not only the traces whose `meta.layer` is `server`.
//!
//! `--fusion wL,wV,wG,k` runs with other fusion weights (the calibration's S3 check, evaluation
//! §4.2); `--tune key=value,...` turns on the I1 recall levers (`cap`, `decay`, `tw`, `to`, `av`, `al`,
//! `nb=N@X`; see `longmemeval::agent::parse_tuning`) for the S3 gates of a chosen setting.
//!
//! `agent-memory-bench lexical [--rows N] [--queries N] [--backend sqlite|memory]`: H16 per query
//! class at 10k memories (evaluation §5).
//!
//! `agent-memory-bench longmemeval --data <dir> --backend sqlite|memory --out <dir> [--model <dir>]
//! [--workers N] [--limit N] [--only id,id] [--no-cache] [--reuse] [--grid] [--split-seed N]
//! [--embed-threads N] [--extra-emb <stem>] [--no-tags]`: LongMemEval-S retrieval through the
//! engine (plan E2; testkit `longmemeval`). `--data` is the spike's data directory
//! (`spikes/lme-baseline/data`: the dataset under `raw/lme/`, its precomputed embeddings under
//! `work/` and `emb/`); outputs (ranking files, per-question records, `results.json`, `results.md`,
//! SQLite stores) go under `--out`. `--grid` adds the fusion calibration of evaluation §4.2.
#![forbid(unsafe_code)]

mod blocklevel;
mod capacity;
mod corpus;
mod dates;
mod durability;
mod e2e;
mod extract;
mod fleet;
mod lexical;
mod persona;
mod powerloss;
mod scale;
mod scale_use;

const USAGE: &str = "usage: agent-memory-bench extract-sessions --data <dir> --cache <dir> --provider <openai|anthropic|replay> [--model <id>] [--half <fit|confirm|all>] [--evidence <n>] [--other <n>] [--threads <n>] [--report <file>] [--prompt <agent|conversation|conversation-i2>] [--no-date-events] [--all] [--budget-usd <x>] [--chunk <n>]
       agent-memory-bench run --suite <S1..S11|all> --backend <memory|sqlite|sqlite-normal> --out <report.json> [--md <summary.md>] [--fixtures <dir>] [--server] [--fusion <wL,wV,wG,k>] [--tune <key=value,...>]
       agent-memory-bench lexical [--rows <n>] [--queries <n>] [--backend <memory|sqlite|sqlite-normal>]
       agent-memory-bench persona --out <report.json> [--backend sqlite|memory] [--split fit|confirm|heldout] [--seed <n>] [--sizes <n,n,...>] [--personas <n>] [--iterations <n>] [--mode settled|immediate|reopened] [--vectors auto|on|off] [--server] [--strict]
       agent-memory-bench corpus-embed --model <dir> --in <jsonl> --out <f32> [--field text] [--title-field title] [--query] [--threads <n>]
       agent-memory-bench s3-real [--corpora <dir>] [--part codes|lexical|messages|all] [--limit <n>] [--out <report.md>]
       agent-memory-bench durability [--dir <dir on the real disk>] [--secs <n>] [--no-syncfs] [--fs-root] [--json <file>]
       agent-memory-bench powerloss [--faults <n>] [--case-faults <n>] [--control-faults <n>] [--variants a,b-files,b-syncfs,normal-control,b-nosync-control] [--cases steady,wal-creation,...] [--threads <n>] [--run-ms <lo,hi>]
       agent-memory-bench fleet [--root <dir on the real disk>] [--agents <n>] [--memories <n>] [--max-open <n>] [--requests <n>] [--clients <n>] [--zipf <s,s,s>] [--cold <n>] [--reuse] [--keep]
       agent-memory-bench scale [--corpora <dir>] [--root <dir>] [--rows <n>] [--entities <n>] [--queries <n>] [--reuse] [--latency-only] [--messages <n>] [--clients <n,...>] [--answers <file>] [--budgets <tokens:k,...>] [--out <report.md>]
       agent-memory-bench capacity [--dir <dir>] [--secs <n>] [--clients <n>] [--agents <n>] [--pool <n>] [--designs a,b-files,b-syncfs] [--cases one,many]
       agent-memory-bench blocklevel check|record|verify [--dir <dir>] [--secs <n>] [--disk-mib <n>] [--states <n>] [--no-reorder] [--seed <n>]
       agent-memory-bench recall-e2e, remember-e2e, recall-fusion: see e2e/cli.rs
       agent-memory-bench event-dates --cache <dir> --out <file>
       agent-memory-bench longmemeval --data <dir> --backend <memory|sqlite|sqlite-normal> --out <dir> [--model <dir>] [--workers <n>] [--limit <n>] [--only <id,id>] [--no-cache] [--reuse] [--grid] [--split-seed <n>] [--embed-threads <n>] [--extra-emb <stem>] [--no-tags] [--tune <name:key=value,...>]... [--episodes] [--extract-cache <dir>] [--prompt <agent|conversation|conversation-i2>] [--no-date-events] [--no-supersede-extracted] [--k <n>] [--max-tokens <n>] [--verifier <dir>] [--no-aside-keys]
       agent-memory-bench beam --data <dir> --out <dir> --model <dir> [--tiers 100K,500K,1M] [--mode learn|raw] [--curator <dir>] [--curator-threads <n>] [--compare] [--verifier <dir>] [--deep-verifier <dir>] [--limit <n>] [--workers <n>] [--embed-threads <n>] [--reuse] [--k <n>] [--max-tokens <n>] [--reader-k <n>] [--reader-max-tokens <n>]
       agent-memory-bench memora --data <dir> --out <dir> --model <dir> [--periods weekly,monthly,quarterly] [--mode learn|raw] [--curator <dir>] [--curator-threads <n>] [--compare] [--verifier <dir>] [--deep-verifier <dir>] [--limit <n>] [--workers <n>] [--embed-threads <n>] [--reuse] [--k <n>] [--max-tokens <n>] [--reader-k <n>] [--reader-max-tokens <n>]";

fn parse_fusion(s: &str) -> Option<agent_memory_core::read::recall::rank::FusionConfig> {
    let v: Vec<f64> = s.split(',').map(|x| x.trim().parse().ok()).collect::<Option<_>>()?;
    let [w_lexical, w_vector, w_graph, k] = v.as_slice() else {
        return None;
    };
    Some(agent_memory_core::read::recall::rank::FusionConfig {
        k: *k,
        w_lexical: *w_lexical,
        w_vector: *w_vector,
        w_graph: *w_graph,
    })
}

fn longmemeval(mut it: std::slice::Iter<'_, String>) {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let model = std::env::var_os("AGENT_MEMORY_MODEL_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("spikes/embed-candle/models/granite"));
    let mut o = agent_memory_testkit::longmemeval::Options {
        data: std::path::PathBuf::new(),
        out: std::path::PathBuf::new(),
        backend: agent_memory_testkit::BackendKind::Sqlite,
        model_dir: if model.is_relative() { root.join(model) } else { model },
        cache: true,
        limit: None,
        only: vec![],
        workers: 3,
        reuse: false,
        grid: false,
        split_seed: agent_memory_testkit::longmemeval::SPLIT_SEED,
        embed_threads: 2,
        extra_emb: vec![],
        tags: true,
        tune: vec![],
        episodes: false,
        extract_cache: None,
        date_events: true,
        supersede_extracted: true,
        profile: agent_memory_extract::prompt::Profile::Agent,
        k: agent_memory_testkit::longmemeval::agent::K,
        max_tokens: agent_memory_testkit::longmemeval::agent::MAX_TOKENS,
        verifier: None,
        aside_keys: true,
    };
    while let Some(a) = it.next() {
        let mut val = || it.next().cloned().unwrap_or_else(|| fail(USAGE, 2));
        let num = |v: String| v.parse::<usize>().unwrap_or_else(|_| fail(USAGE, 2));
        match a.as_str() {
            "--data" => o.data = val().into(),
            "--out" => o.out = val().into(),
            "--backend" => o.backend = agent_memory_testkit::BackendKind::parse(&val()).unwrap_or_else(|| fail(USAGE, 2)),
            "--model" => o.model_dir = val().into(),
            "--workers" => o.workers = num(val()),
            "--limit" => o.limit = Some(num(val())),
            "--only" => o.only = val().split(',').map(str::to_string).collect(),
            "--no-cache" => o.cache = false,
            "--reuse" => o.reuse = true,
            "--grid" => o.grid = true,
            "--split-seed" => o.split_seed = val().parse().unwrap_or_else(|_| fail(USAGE, 2)),
            "--embed-threads" => o.embed_threads = num(val()),
            "--extra-emb" => o.extra_emb.push(val().into()),
            "--no-tags" => o.tags = false,
            "--tune" => o.tune.push(val()),
            "--episodes" => o.episodes = true,
            "--extract-cache" => o.extract_cache = Some(val().into()),
            "--prompt" => o.profile = agent_memory_extract::prompt::Profile::parse(&val()).unwrap_or_else(|| fail(USAGE, 2)),
            "--no-date-events" => o.date_events = false,
            "--no-supersede-extracted" => o.supersede_extracted = false,
            "--k" => o.k = num(val()) as u32,
            "--max-tokens" => o.max_tokens = num(val()) as u32,
            "--verifier" => o.verifier = Some(val().into()),
            "--no-aside-keys" => o.aside_keys = false,
            _ => fail(USAGE, 2),
        }
    }
    if o.data.as_os_str().is_empty() || o.out.as_os_str().is_empty() {
        fail(USAGE, 2);
    }
    let s = agent_memory_testkit::longmemeval::run(&o).unwrap_or_else(|e| fail(&e, 1));
    print!("{}", s.markdown);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut fusion = None;
    let mut tuning = None;
    let mut server = false;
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
        Some("persona") => {
            let code = persona::run(it.map(String::as_str)).unwrap_or_else(|e| fail(&e, 2));
            if code != 0 {
                std::process::exit(code);
            }
            return;
        }
        Some("longmemeval") => return longmemeval(it),
        Some("extract-sessions") => return extract::run(it),
        Some("event-dates") => return dates::run(it),
        Some("corpus-embed") => return corpus::embed(it, USAGE).unwrap_or_else(|e| fail(&e, 1)),
        Some("s3-real") => return corpus::s3_real(it, USAGE).unwrap_or_else(|e| fail(&e, 1)),
        Some(sub @ ("recall-e2e" | "remember-e2e" | "recall-fusion" | "e2e-worker")) => {
            return e2e::cli::dispatch(sub, it).unwrap_or_else(|e| fail(&e, 1));
        }
        Some("durability") => return durability::run(it, USAGE).unwrap_or_else(|e| fail(&e, 1)),
        Some("powerloss") => return powerloss::run(it, USAGE).unwrap_or_else(|e| fail(&e, 1)),
        Some("fleet") => return fleet::run(it, USAGE).unwrap_or_else(|e| fail(&e, 1)),
        Some("scale-start") => return scale_use::start(it).unwrap_or_else(|e| fail(&e, 1)),
        Some("scale") => return scale::run(it, USAGE).unwrap_or_else(|e| fail(&e, 1)),
        Some("capacity") => return capacity::run(it, USAGE).unwrap_or_else(|e| fail(&e, 1)),
        // Exit 3: the machine lacks what the test needs (named on standard error), not a failure of the code.
        Some("blocklevel") => {
            return blocklevel::run(it, USAGE).unwrap_or_else(|e| {
                fail(
                    &e,
                    if e.starts_with("the block-level power-loss test cannot run") {
                        3
                    } else {
                        1
                    },
                )
            })
        }
        Some("powerloss-child") => {
            let rest: Vec<String> = it.cloned().collect();
            return powerloss::child(&rest).unwrap_or_else(|e| fail(&e, 1));
        }
        Some("beam") => {
            beam_cmd(it);
            return;
        }
        Some("memora") => {
            memora_cmd(it);
            return;
        }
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
            "--server" => server = true,
            "--fusion" => fusion = Some(parse_fusion(&val()).unwrap_or_else(|| fail(USAGE, 2))),
            "--tune" => {
                tuning = Some(
                    agent_memory_testkit::longmemeval::agent::parse_tuning(&format!("run:{}", val()))
                        .unwrap_or_else(|e| fail(&e, 2))
                        .1,
                )
            }
            _ => fail(USAGE, 2),
        }
    }
    let Some(kind) = agent_memory_testkit::BackendKind::parse(&backend) else {
        fail(USAGE, 2)
    };
    let embedder = agent_memory_testkit::load_embedder().unwrap_or_else(|e| fail(&e, 1));
    let verifier = agent_memory_testkit::load_verifier().unwrap_or_else(|e| fail(&e, 1));
    let curator = agent_memory_testkit::load_curator().unwrap_or_else(|e| fail(&e, 1));
    eprintln!(
        "agent-memory-bench: {}",
        if embedder.is_some() {
            "the real embedder is loaded: vector generator on"
        } else {
            "no model (AGENT_MEMORY_MODEL_DIR unset): lexical + graph only, vector-dependent gates n/a"
        }
    );
    if let Some(f) = fusion {
        eprintln!(
            "agent-memory-bench: fusion weights wL={} wV={} wG={} k={}",
            f.w_lexical, f.w_vector, f.w_graph, f.k
        );
    }
    let opts = agent_memory_testkit::RunOptions {
        backend: kind,
        embedder,
        verifier,
        second_stage: None,
        curator,
        fusion,
        tuning,
        server,
    };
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

pub(crate) fn fail(msg: &str, code: i32) -> ! {
    eprintln!("agent-memory-bench: {msg}");
    std::process::exit(code)
}

fn beam_cmd(mut it: std::slice::Iter<'_, String>) {
    let mut mode_explicit: Option<agent_memory_testkit::beam::IngestMode> = None;
    let mut o = agent_memory_testkit::beam::Options {
        data: std::path::PathBuf::new(),
        out: std::path::PathBuf::new(),
        tiers: vec!["100K".into()],
        model_dir: std::env::var_os("AGENT_MEMORY_MODEL_DIR").map(std::path::PathBuf::from).unwrap_or_default(),
        verifier_dir: None,
        deep_verifier_dir: None,
        curator_dir: None,
        curator_threads: 2,
        mode: agent_memory_testkit::beam::IngestMode::Raw,
        compare_on_ingest: false,
        limit_chats: None,
        workers: 2,
        embed_threads: 2,
        reuse: false,
        default_k: 20,
        default_max_tokens: 1_000,
        reader_k: 200,
        reader_max_tokens: 32_000,
    };
    while let Some(a) = it.next() {
        let mut val = || it.next().cloned().unwrap_or_else(|| fail(USAGE, 2));
        match a.as_str() {
            "--data" => o.data = val().into(),
            "--out" => o.out = val().into(),
            "--model" => o.model_dir = val().into(),
            "--tiers" => o.tiers = val().split(',').map(str::to_string).collect(),
            "--mode" => {
                mode_explicit = Some(match val().as_str() {
                    "learn" => agent_memory_testkit::beam::IngestMode::Learn,
                    "raw" => agent_memory_testkit::beam::IngestMode::Raw,
                    _ => fail(USAGE, 2),
                });
            }
            "--curator" => o.curator_dir = Some(val().into()),
            "--curator-threads" => o.curator_threads = val().parse().unwrap_or_else(|_| fail(USAGE, 2)),
            "--compare" => o.compare_on_ingest = true,
            "--verifier" => o.verifier_dir = Some(val().into()),
            "--deep-verifier" => o.deep_verifier_dir = Some(val().into()),
            "--limit" => o.limit_chats = Some(val().parse().unwrap_or_else(|_| fail(USAGE, 2))),
            "--workers" => o.workers = val().parse().unwrap_or_else(|_| fail(USAGE, 2)),
            "--embed-threads" => o.embed_threads = val().parse().unwrap_or_else(|_| fail(USAGE, 2)),
            "--reuse" => o.reuse = true,
            "--k" => o.default_k = val().parse().unwrap_or_else(|_| fail(USAGE, 2)),
            "--max-tokens" => o.default_max_tokens = val().parse().unwrap_or_else(|_| fail(USAGE, 2)),
            "--reader-k" => o.reader_k = val().parse().unwrap_or_else(|_| fail(USAGE, 2)),
            "--reader-max-tokens" => o.reader_max_tokens = val().parse().unwrap_or_else(|_| fail(USAGE, 2)),
            _ => fail(USAGE, 2),
        }
    }
    o.mode = mode_explicit.unwrap_or_else(|| {
        if o.curator_dir.is_some() {
            agent_memory_testkit::beam::IngestMode::Learn
        } else {
            agent_memory_testkit::beam::IngestMode::Raw
        }
    });
    if o.data.as_os_str().is_empty() || o.out.as_os_str().is_empty() || o.model_dir.as_os_str().is_empty() {
        fail(USAGE, 2);
    }
    let md = agent_memory_testkit::beam::run(&o).unwrap_or_else(|e| fail(&e, 1));
    print!("{md}");
}

fn memora_cmd(mut it: std::slice::Iter<'_, String>) {
    let mut mode_explicit: Option<agent_memory_testkit::memora::IngestMode> = None;
    let mut o = agent_memory_testkit::memora::Options {
        data: std::path::PathBuf::new(),
        out: std::path::PathBuf::new(),
        periods: vec!["weekly".into()],
        model_dir: std::env::var_os("AGENT_MEMORY_MODEL_DIR").map(std::path::PathBuf::from).unwrap_or_default(),
        verifier_dir: None,
        deep_verifier_dir: None,
        curator_dir: None,
        curator_threads: 2,
        mode: agent_memory_testkit::memora::IngestMode::Raw,
        compare_on_ingest: false,
        limit_personas: None,
        workers: 2,
        embed_threads: 2,
        reuse: false,
        default_k: 20,
        default_max_tokens: 1_000,
        reader_k: 200,
        reader_max_tokens: 32_000,
    };
    while let Some(a) = it.next() {
        let mut val = || it.next().cloned().unwrap_or_else(|| fail(USAGE, 2));
        match a.as_str() {
            "--data" => o.data = val().into(),
            "--out" => o.out = val().into(),
            "--model" => o.model_dir = val().into(),
            "--periods" => o.periods = val().split(',').map(str::to_string).collect(),
            "--mode" => {
                mode_explicit = Some(match val().as_str() {
                    "learn" => agent_memory_testkit::memora::IngestMode::Learn,
                    "raw" => agent_memory_testkit::memora::IngestMode::Raw,
                    _ => fail(USAGE, 2),
                });
            }
            "--curator" => o.curator_dir = Some(val().into()),
            "--curator-threads" => o.curator_threads = val().parse().unwrap_or_else(|_| fail(USAGE, 2)),
            "--compare" => o.compare_on_ingest = true,
            "--verifier" => o.verifier_dir = Some(val().into()),
            "--deep-verifier" => o.deep_verifier_dir = Some(val().into()),
            "--limit" => o.limit_personas = Some(val().parse().unwrap_or_else(|_| fail(USAGE, 2))),
            "--workers" => o.workers = val().parse().unwrap_or_else(|_| fail(USAGE, 2)),
            "--embed-threads" => o.embed_threads = val().parse().unwrap_or_else(|_| fail(USAGE, 2)),
            "--reuse" => o.reuse = true,
            "--k" => o.default_k = val().parse().unwrap_or_else(|_| fail(USAGE, 2)),
            "--max-tokens" => o.default_max_tokens = val().parse().unwrap_or_else(|_| fail(USAGE, 2)),
            "--reader-k" => o.reader_k = val().parse().unwrap_or_else(|_| fail(USAGE, 2)),
            "--reader-max-tokens" => o.reader_max_tokens = val().parse().unwrap_or_else(|_| fail(USAGE, 2)),
            _ => fail(USAGE, 2),
        }
    }
    o.mode = mode_explicit.unwrap_or_else(|| {
        if o.curator_dir.is_some() {
            agent_memory_testkit::memora::IngestMode::Learn
        } else {
            agent_memory_testkit::memora::IngestMode::Raw
        }
    });
    if o.data.as_os_str().is_empty() || o.out.as_os_str().is_empty() || o.model_dir.as_os_str().is_empty() {
        fail(USAGE, 2);
    }
    let md = agent_memory_testkit::memora::run(&o).unwrap_or_else(|e| fail(&e, 1));
    print!("{md}");
}
