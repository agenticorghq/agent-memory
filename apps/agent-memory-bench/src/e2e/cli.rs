//! The command lines of the four e2e subcommands.

use std::path::{Path, PathBuf};

use super::{fusion, netns, recall, remember, worker};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn list<T: std::str::FromStr>(s: &str) -> Result<Vec<T>, String> {
    s.split(',')
        .map(|x| x.trim().parse::<T>().map_err(|_| format!("{x:?} is not valid here")))
        .collect()
}

pub const USAGE: &str = "usage: agent-memory-bench recall-e2e [--sizes 10000,100000] [--calls 500] [--clients 1,4] [--sandbox netns[,container]] [--classes 8,16,32,64,128,512] [--work <dir>] [--daemon <bin>] [--cli <bin>] [--model <dir>] [--json <file>]
       agent-memory-bench remember-e2e [--sizes 10000,100000] [--calls 500] [--work <dir>] [--daemon <bin>] [--cli <bin>] [--model <dir>]
       agent-memory-bench recall-fusion [--sizes 10000,100000] [--calls 300]
       agent-memory-bench e2e-worker --spec <file>   (what runs inside a sandbox)";

/// The four subcommands of the e2e benches.
pub fn dispatch(sub: &str, mut it: std::slice::Iter<'_, String>) -> Result<(), String> {
    let mut sizes = vec![10_000usize, 100_000];
    let mut calls = if sub == "recall-fusion" { 300 } else { 500 };
    let mut clients = vec![1u32, 4];
    let mut kinds = vec![netns::Kind::Netns];
    let mut classes: Vec<String> = ["8", "16", "32", "64", "128", "512"].iter().map(|s| s.to_string()).collect();
    let mut work = PathBuf::from("/tmp/amb");
    let mut daemon = root().join("target/release/agent-memoryd");
    let mut cli = root().join("target/cli/agent-memory");
    let mut model = std::env::var_os("AGENT_MEMORY_MODEL_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("spikes/embed-candle/models/granite"));
    let mut json = None;
    let mut spec = String::new();
    while let Some(a) = it.next() {
        let mut val = || it.next().cloned().ok_or_else(|| USAGE.to_string());
        match a.as_str() {
            "--sizes" => sizes = list(&val()?)?,
            "--calls" => calls = val()?.parse().map_err(|_| USAGE.to_string())?,
            "--clients" => clients = list(&val()?)?,
            "--sandbox" => {
                kinds = val()?
                    .split(',')
                    .map(|k| match k {
                        "netns" => Ok(netns::Kind::Netns),
                        "container" => Ok(netns::Kind::Container),
                        o => Err(format!("unknown sandbox {o}")),
                    })
                    .collect::<Result<_, _>>()?
            }
            "--classes" => classes = val()?.split(',').map(str::to_string).collect(),
            "--work" => work = val()?.into(),
            "--daemon" => daemon = val()?.into(),
            "--cli" => cli = val()?.into(),
            "--model" => model = val()?.into(),
            "--json" => json = Some(val()?.into()),
            "--spec" => spec = val()?,
            _ => return Err(USAGE.into()),
        }
    }
    if model.is_relative() {
        model = root().join(model);
    }
    match sub {
        "e2e-worker" => worker::run(&spec),
        "recall-fusion" => fusion::run(&sizes, calls),
        "remember-e2e" => remember::run(&remember::Options {
            sizes,
            calls,
            work,
            daemon,
            cli,
            model,
        }),
        _ => recall::run(&recall::Options {
            sizes,
            calls,
            clients,
            kinds,
            classes,
            work,
            daemon,
            cli,
            model,
            json,
        }),
    }
}
