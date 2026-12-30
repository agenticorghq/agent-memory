//! `agent-memory-bench years`: one agent over years of use.
//!
//! A script decides from a seed what is true and when ([`world`]), tells it to the engine day by day through
//! the protocol, as saved memories and as conversations ([`live`]), and stops at some ages to ask the
//! same kinds of questions and to measure what the memory costs ([`probe`]). The life goes on after each stop as
//! if nobody had asked: a fresh process asks on a copy. No paid service and no model judges ([`judge`]).
//!
//! `docs/plans/years-of-use.md` says what the numbers mean and holds those of `main`.

mod asked;
mod judge;
pub mod live;
mod probe;
mod reader;
mod report;
mod talk;
mod words;
mod world;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use agent_memory_core::ports::{MemoryCurator, VirtualClock};
use serde_json::{json, Value};

pub use asked::list as questions;
pub use probe::run as probe;

use live::Models;
use world::{Day, World, LONGEST, T0};

/// When it is asked, in days: after one, three and six months, then every year.
const AGES: &[Day] = &[30, 91, 182, 365, 730, 1_095];
/// Raise it with every change of `world`, `words`, `talk` or of what `live` tells: older stores then can't be asked
/// again.
const SCRIPT: u64 = 1;

/// More conversations and notes than this don't fit into a day.
const MAX_PACE: f64 = 4.5;
const MIN_PACE: f64 = 0.1;

struct Options {
    out: PathBuf,
    /// Absent: [`AGES`], or those of the earlier run.
    ages: Vec<Day>,
    /// Absent: that of the earlier run, or 1.
    seed: Option<u64>,
    pace: f64,
    /// Asks the stores that an earlier run left in `out`, without living again.
    asked_again: bool,
    /// What the curator read in an earlier run ([`reader`]); absent: `read.jsonl` in `out`.
    read: Option<PathBuf>,
}

fn options(mut it: std::slice::Iter<'_, String>, usage: &str) -> Result<Options, String> {
    let mut o = Options {
        out: PathBuf::new(),
        ages: Vec::new(),
        seed: None,
        pace: 1.0,
        asked_again: false,
        read: None,
    };
    while let Some(a) = it.next() {
        let mut val = || it.next().cloned().ok_or_else(|| usage.to_string());
        let bad = |_| usage.to_string();
        match a.as_str() {
            "--out" => o.out = val()?.into(),
            "--ages" => {
                let days = val()?
                    .split(',')
                    .map(|d| d.parse().map_err(|_| usage.to_string()))
                    .collect::<Result<Vec<Day>, _>>()?;
                o.ages = days;
            }
            "--seed" => o.seed = Some(val()?.parse().map_err(bad)?),
            "--pace" => o.pace = val()?.parse().map_err(|_| usage.to_string())?,
            "--read" => o.read = Some(val()?.into()),
            "--ask-again" => o.asked_again = true,
            _ => return Err(usage.to_string()),
        }
    }
    let rising = o.ages.windows(2).all(|w| w[0] < w[1]);
    let fits = o.ages.first().is_none_or(|d| *d > 0) && o.ages.last().is_none_or(|d| *d <= LONGEST);
    if o.out.as_os_str().is_empty() || !rising || !fits || !(MIN_PACE..=MAX_PACE).contains(&o.pace) {
        return Err(usage.to_string());
    }
    Ok(o)
}

/// The embedder and the verifier are required: without them nothing is compared by meaning.
fn models(curator: Option<Arc<dyn MemoryCurator>>) -> Result<Models, String> {
    use agent_memory_testkit::{load_embedder, load_verifier};
    Ok(Models {
        embedder: load_embedder()?.ok_or("the embedder is required (AGENT_MEMORY_MODEL_DIR)")?,
        verifier: load_verifier()?.ok_or("a verifier is required (AGENT_MEMORY_VERIFIER_DIR)")?,
        curator,
    })
}

fn copy(from: &Path, to: &Path) -> Result<(), String> {
    let _ = std::fs::remove_dir_all(to);
    for f in crate::scale::walk(from) {
        let at = to.join(f.strip_prefix(from).map_err(|e| e.to_string())?);
        std::fs::create_dir_all(at.parent().ok_or("no parent")?).map_err(|e| e.to_string())?;
        std::fs::copy(&f, &at).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn kept(o: &Options, age: Day) -> PathBuf {
    o.out.join(format!("store-day-{age}"))
}

/// Asks the store of one age in a process of its own, on a copy of it.
fn ask(o: &Options, seed: u64, age: Day) -> Result<Value, String> {
    let scratch = o.out.join("asked");
    copy(&kept(o, age), &scratch)?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let run = std::process::Command::new(exe)
        .arg("years-probe")
        .arg(&scratch)
        .args([(age - 1).to_string(), seed.to_string()])
        .stderr(std::process::Stdio::inherit())
        .output()
        .map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(&scratch);
    if !run.status.success() {
        return Err(format!("asking after {age} days failed: {}", run.status));
    }
    serde_json::from_slice(&run.stdout).map_err(|e| format!("asking after {age} days: {e}"))
}

/// The life up to the oldest age. At every age `at` gets what happened so far.
fn live(o: &Options, seed: u64, mut at: impl FnMut(Day, Value) -> Result<(), String>) -> Result<(), String> {
    let root = o.out.join("store");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let world = World::new(seed);
    let clock = Arc::new(VirtualClock::new(T0));
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    let read = o.read.clone().unwrap_or_else(|| o.out.join("read.jsonl"));
    let reader = reader::Reader::open(read, cores)?.map(|r| Arc::new(r) as Arc<dyn MemoryCurator>);
    let engine = Arc::new(live::open(&root, clock.clone(), 7, models(reader)?, true)?);
    agent_memory_core::write::maintain::start_maintenance(&engine);
    let mut life = live::Life::begin(&world, &engine, clock, o.pace)?;
    let started = Instant::now();
    let mut day = 0;
    for &age in &o.ages {
        while day < age {
            life.day(day)?;
            day += 1;
        }
        let store = engine.store(live::AGENT).map_err(|e| e.to_string())?.ok_or("no store")?;
        store.checkpoint().map_err(|e| e.to_string())?;
        copy(&root, &kept(o, age))?;
        let lived = json!({
            "threads": life.threads, "conversations": life.conversations, "saved": life.saved, "failed_conversations": life.failed,
        });
        eprintln!("  {age} days lived, {:.0} s", started.elapsed().as_secs_f64());
        at(age, lived)?;
    }
    agent_memory_core::write::maintain::shutdown(&engine);
    drop(engine);
    std::fs::remove_dir_all(&root).map_err(|e| e.to_string())
}

pub fn run(it: std::slice::Iter<'_, String>, usage: &str) -> Result<(), String> {
    let mut o = options(it, usage)?;
    // As a server does: otherwise a pool of the model's library takes every core. Nothing else runs yet.
    std::env::set_var(agent_memory_embed::curator::CANDLE_THREADS_ENV, "1");
    std::fs::create_dir_all(&o.out).map_err(|e| e.to_string())?;
    let file = o.out.join("years.json");
    let before = match o.asked_again {
        true => {
            let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
            serde_json::from_str::<Value>(&text).map_err(|e| format!("{}: {e}", file.display()))?
        }
        false => json!({"script": SCRIPT, "seed": o.seed.unwrap_or(1), "pace": o.pace, "ages": []}),
    };
    let seed = before["seed"].as_u64().ok_or("the earlier run has no seed")?;
    if o.seed.is_some_and(|s| s != seed) {
        return Err(format!("the stores in {} are of a life with seed {seed}", o.out.display()));
    }
    let known: Vec<Day> = before["ages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| a["age"].as_i64())
        .collect();
    if o.asked_again {
        if before["script"] != SCRIPT {
            return Err("the stores are of a life that this version tells otherwise".into());
        }
        if o.ages.is_empty() {
            o.ages.clone_from(&known);
        }
        if let Some(age) = o.ages.iter().find(|a| !known.contains(a)) {
            return Err(format!("the earlier run did not stop after {age} days"));
        }
    } else if o.ages.is_empty() {
        o.ages = AGES.to_vec();
    }
    let mut all = before;
    let mut save = |age: Day, mut now: Value, lived: Option<Value>| -> Result<(), String> {
        let ages = all["ages"].as_array_mut().ok_or("the earlier run has no ages")?;
        let known = ages.iter().position(|a| a["age"] == age);
        now["lived"] = lived.or_else(|| known.map(|i| ages[i]["lived"].clone())).unwrap_or_default();
        now["age"] = age.into();
        match known {
            Some(i) => ages[i] = now,
            None => ages.push(now),
        }
        let text = serde_json::to_string_pretty(&all).map_err(|e| e.to_string())?;
        std::fs::write(&file, text + "\n").map_err(|e| e.to_string())?;
        std::fs::write(o.out.join("years.md"), report::markdown(&all)).map_err(|e| e.to_string())
    };
    if o.asked_again {
        for &age in &o.ages {
            save(age, ask(&o, seed, age)?, None)?;
        }
    } else {
        live(&o, seed, |age, lived| save(age, ask(&o, seed, age)?, Some(lived)))?;
    }
    print!("{}", std::fs::read_to_string(o.out.join("years.md")).map_err(|e| e.to_string())?);
    Ok(())
}
