use std::collections::HashSet;
use std::path::PathBuf;
use std::str::FromStr;

use agent_memory_testkit::persona::{self, Config, Mode, Split};
use agent_memory_testkit::{load_curator, load_granite_embedder, load_second_stage, load_verifier, BackendKind, RunOptions};
use serde_json::Value;

const USAGE: &str = "usage: agent-memory-bench persona --out <report.json>
       [--backend sqlite|memory] [--split fit|confirm|heldout|audit] [--seed <n>]
       [--sizes <n,n,...>] [--personas <n>] [--iterations <n>]
       [--mode settled|immediate|reopened] [--vectors auto|on|off] [--server] [--strict]
       agent-memory-bench persona --help

Defaults: sqlite backend, fit split, seed 42, size 0, one persona, one iteration,
settled mode, automatic vector detection.

Vector mode on requires a real embedding model (AGENT_MEMORY_MODEL_DIR).
Vector mode off skips model loading.
Exit 1 for error or blocked observations, or for a report that did not pass
when --strict is set. Exit 2 for invalid arguments or a harness error.";

#[derive(Debug, PartialEq, Eq)]
enum Vectors {
    Auto,
    On,
    Off,
}

struct Arguments {
    out: PathBuf,
    backend: BackendKind,
    config: Config,
    vectors: Vectors,
    server: bool,
    strict: bool,
}

fn number<T: FromStr>(flag: &str, value: &str) -> Result<T, String> {
    let invalid = || format!("invalid {flag} value {value:?}: expected a nonnegative integer within range");
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(invalid());
    }
    value.parse().map_err(|_| invalid())
}

fn count(flag: &str, value: &str) -> Result<usize, String> {
    let count = number(flag, value)?;
    if count == 0 {
        return Err(format!("{flag} must be greater than zero"));
    }
    Ok(count)
}

fn sizes(value: &str) -> Result<Vec<usize>, String> {
    let mut seen = HashSet::new();
    value
        .split(',')
        .map(|part| {
            let size = number("--sizes", part)?;
            if !seen.insert(size) {
                return Err(format!("duplicate --sizes entry {size}"));
            }
            Ok(size)
        })
        .collect()
}

fn parse<'a>(args: impl IntoIterator<Item = &'a str>) -> Result<Option<Arguments>, String> {
    let mut args = args.into_iter().peekable();
    if matches!(args.peek(), Some(&("-h" | "--help"))) {
        args.next();
        return if args.next().is_none() {
            Ok(None)
        } else {
            Err("help must be requested on its own".into())
        };
    }

    let mut out = None;
    let mut backend = BackendKind::Sqlite;
    let mut config = Config {
        seed: 42,
        sizes: vec![0],
        personas: 1,
        iterations: 1,
        mode: Mode::Settled,
        split: Split::Fit,
    };
    let mut vectors = Vectors::Auto;
    let mut server = false;
    let mut strict = false;
    let mut seen = HashSet::new();
    while let Some(flag) = args.next() {
        if !seen.insert(flag) {
            return Err(format!("repeated argument {flag}"));
        }
        let mut value = || {
            args.next()
                .filter(|value| !value.is_empty() && !value.starts_with("--") && *value != "-h")
                .ok_or_else(|| format!("{flag} requires a value"))
        };
        match flag {
            "--out" => out = Some(PathBuf::from(value()?)),
            "--backend" => {
                backend = match value()? {
                    "sqlite" => BackendKind::Sqlite,
                    "memory" => BackendKind::Memory,
                    invalid => return Err(format!("invalid --backend value {invalid:?}: expected sqlite or memory")),
                };
            }
            "--split" => {
                config.split = match value()? {
                    "fit" => Split::Fit,
                    "confirm" => Split::Confirm,
                    "heldout" => Split::Heldout,
                    "audit" => Split::Audit,
                    invalid => {
                        return Err(format!(
                            "invalid --split value {invalid:?}: expected fit, confirm, heldout, or audit"
                        ))
                    }
                };
            }
            "--seed" => config.seed = number(flag, value()?)?,
            "--sizes" => config.sizes = sizes(value()?)?,
            "--personas" => config.personas = count(flag, value()?)?,
            "--iterations" => config.iterations = count(flag, value()?)?,
            "--mode" => {
                config.mode = match value()? {
                    "settled" => Mode::Settled,
                    "immediate" => Mode::Immediate,
                    "reopened" => Mode::Reopened,
                    invalid => {
                        return Err(format!(
                            "invalid --mode value {invalid:?}: expected settled, immediate, or reopened"
                        ))
                    }
                };
            }
            "--vectors" => {
                vectors = match value()? {
                    "auto" => Vectors::Auto,
                    "on" => Vectors::On,
                    "off" => Vectors::Off,
                    invalid => return Err(format!("invalid --vectors value {invalid:?}: expected auto, on, or off")),
                };
            }
            "--server" => server = true,
            "--strict" => strict = true,
            _ => return Err(format!("unknown argument {flag:?}")),
        }
    }
    Ok(Some(Arguments {
        out: out.ok_or("--out is required")?,
        backend,
        config,
        vectors,
        server,
        strict,
    }))
}

fn exit_code(report: &Value, strict: bool) -> Result<i32, String> {
    let summary = &report["summary"];
    let count = |field: &str| {
        summary[field]
            .as_u64()
            .ok_or_else(|| format!("persona report is missing a valid summary.{field} count"))
    };
    let errors = count("errors")?;
    let blocked = count("blocked")?;
    Ok(i32::from(
        errors > 0 || blocked > 0 || (strict && report["passed"].as_bool() != Some(true)),
    ))
}

pub(super) fn run<'a>(args: impl IntoIterator<Item = &'a str>) -> Result<i32, String> {
    let Some(arguments) = parse(args).map_err(|error| format!("{error}\n{USAGE}"))? else {
        println!("{USAGE}");
        return Ok(0);
    };
    let mut options = RunOptions::new(arguments.backend);
    options.server = arguments.server;
    let granite = if arguments.vectors != Vectors::Off {
        let g = load_granite_embedder().map_err(|error| format!("loading persona vector model: {error}"))?;
        if arguments.vectors == Vectors::On && g.is_none() {
            return Err("--vectors on requires a real embedding model; set AGENT_MEMORY_MODEL_DIR".into());
        }
        options.embedder = g.clone().map(|e| e as _);
        g
    } else {
        None
    };
    options.verifier = load_verifier().map_err(|error| format!("loading semantic verifier model: {error}"))?;
    options.second_stage = load_second_stage(granite.as_ref()).map_err(|error| format!("loading 2nd-stage checker adapter: {error}"))?;
    options.curator = load_curator().map_err(|error| format!("loading local curator model: {error}"))?;

    let report = persona::run(&options, &arguments.config)?;
    let code = exit_code(&report, arguments.strict)?;
    std::fs::write(&arguments.out, format!("{report:#}\n")).map_err(|error| format!("writing {}: {error}", arguments.out.display()))?;
    println!("{}", report["summary"]);
    if report["passed"].as_bool() != Some(true) {
        eprintln!(
            "agent-memory-bench: persona benchmark did not pass. See {} for case results.",
            arguments.out.display()
        );
    }
    Ok(code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn help_and_defaults() {
        assert!(parse(["--help"]).unwrap().is_none());
        assert!(parse(["-h"]).unwrap().is_none());
        let args = parse(["--out", "report.json"]).unwrap().unwrap();
        assert_eq!(args.out, PathBuf::from("report.json"));
        assert_eq!(args.backend, BackendKind::Sqlite);
        assert!(matches!(args.config.split, Split::Fit));
        assert_eq!(args.config.seed, 42);
        assert_eq!(args.config.sizes, vec![0]);
        assert_eq!(args.config.personas, 1);
        assert_eq!(args.config.iterations, 1);
        assert!(matches!(args.config.mode, Mode::Settled));
        assert_eq!(args.vectors, Vectors::Auto);
        assert!(!args.strict);
    }

    #[test]
    fn explicit_arguments() {
        let args = parse([
            "--out",
            "report.json",
            "--backend",
            "memory",
            "--split",
            "heldout",
            "--seed",
            "0",
            "--sizes",
            "10000,0,1000",
            "--personas",
            "2",
            "--iterations",
            "3",
            "--mode",
            "reopened",
            "--vectors",
            "on",
            "--server",
            "--strict",
        ])
        .unwrap()
        .unwrap();
        assert_eq!(args.backend, BackendKind::Memory);
        assert!(matches!(args.config.split, Split::Heldout));
        assert_eq!(args.config.seed, 0);
        assert_eq!(args.config.sizes, vec![10000, 0, 1000]);
        assert_eq!(args.config.personas, 2);
        assert_eq!(args.config.iterations, 3);
        assert!(matches!(args.config.mode, Mode::Reopened));
        assert_eq!(args.vectors, Vectors::On);
        assert!(args.server);
        assert!(args.strict);
    }

    #[test]
    fn audit_split_is_explicit() {
        let args = parse(["--out", "report.json", "--split", "audit"]).unwrap().unwrap();
        assert_eq!(args.config.split, Split::Audit);
    }

    #[test]
    fn invalid_arguments() {
        assert!(parse([]).is_err());
        assert!(parse(["--out"]).is_err());
        assert!(parse(["--out", ""]).is_err());
        assert!(parse(["--out", "--strict"]).is_err());
        assert!(parse(["--help", "--help"]).is_err());
        for invalid in [
            &["--backend", "sqlite-normal"][..],
            &["--split", "all"],
            &["--sizes", "0,00"],
            &["--sizes", "0,"],
            &["--sizes", "+1"],
            &["--seed", "18446744073709551616"],
            &["--seed", "-1"],
            &["--personas", "0"],
            &["--iterations", "0"],
            &["--mode", "cold"],
            &["--vectors", "maybe"],
            &["--backend", "memory", "--backend", "sqlite"],
            &["--strict", "--strict"],
            &["--out", "other.json"],
            &["--unknown"],
            &["extra"],
        ] {
            assert!(
                parse(["--out", "report.json"].into_iter().chain(invalid.iter().copied())).is_err(),
                "{invalid:?}"
            );
        }
    }

    #[test]
    fn exit_status_distinguishes_execution_errors_and_product_results() {
        let pass = json!({"passed": true, "summary": {"errors": 0, "blocked": 0}});
        let fail = json!({"passed": false, "summary": {"errors": 0, "blocked": 0}});
        let unsupported = json!({"passed": false, "summary": {"errors": 0, "blocked": 0, "unsupported": 1}});
        let errors = json!({"passed": false, "summary": {"errors": 1, "blocked": 0}});
        let blocked = json!({"passed": false, "summary": {"errors": 0, "blocked": 1}});
        assert_eq!(exit_code(&pass, true), Ok(0));
        assert_eq!(exit_code(&fail, false), Ok(0));
        assert_eq!(exit_code(&fail, true), Ok(1));
        assert_eq!(exit_code(&unsupported, false), Ok(0));
        assert_eq!(exit_code(&unsupported, true), Ok(1));
        assert_eq!(exit_code(&errors, false), Ok(1));
        assert_eq!(exit_code(&blocked, false), Ok(1));
        assert!(exit_code(&json!({"summary": {"errors": 0}}), false).is_err());
    }
}
