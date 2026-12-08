//! `agent-memory-bench blocklevel` (P1b B9; evaluation §5, "Power loss, metadata"): the
//! `dm-log-writes` block-level test (harness in `agent_memory_testkit::blocklevel`).
//!
//! - `check`: names exactly what this machine lacks (exit 3 when anything is missing);
//! - `record`: records a group-commit load under ext4 below the file system;
//! - `verify`: replays the log to every flush and FUA point (and reordered crashes between them),
//!   mounts each disk (ext4 replays its journal), and runs the LazyFS suite's verifier on the store.
//!
//! It needs the reference runner (owner decision D2): root, device-mapper with `log-writes`,
//! loop devices, `mkfs.ext4`. Nothing here pretends to run without them.

use std::path::PathBuf;

use agent_memory_testkit::blocklevel::{self as bl, Loop};
use agent_memory_testkit::powerloss::{self, Case, Report, Run, Variant};

fn exe() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|e| e.to_string())
}

/// Prints what is missing; `Err` (exit 3 from `main`'s caller) when anything is.
fn require() -> Result<(), String> {
    let missing = bl::missing();
    if missing.is_empty() {
        return Ok(());
    }
    let mut s = String::from("the block-level power-loss test cannot run here; missing:\n");
    for m in &missing {
        s.push_str(&format!("  - {}: {}\n", m.what, m.why));
    }
    s.push_str("it needs the reference runner (owner decision D2). Nothing was run and nothing was faked.");
    Err(s)
}

pub fn run(mut it: std::slice::Iter<'_, String>, usage: &str) -> Result<(), String> {
    let sub = it.next().cloned().ok_or_else(|| usage.to_string())?;
    let mut dir = PathBuf::from("/home/user/bench-data/blocklevel");
    let (mut secs, mut disk_mib, mut states, mut reorder, mut seed) = (20u64, 512u64, 60usize, true, 7u64);
    while let Some(a) = it.next() {
        let mut val = || it.next().cloned().ok_or_else(|| usage.to_string());
        match a.as_str() {
            "--dir" => dir = PathBuf::from(val()?),
            "--secs" => secs = val()?.parse().map_err(|_| usage.to_string())?,
            "--disk-mib" => disk_mib = val()?.parse().map_err(|_| usage.to_string())?,
            "--states" => states = val()?.parse().map_err(|_| usage.to_string())?,
            "--seed" => seed = val()?.parse().map_err(|_| usage.to_string())?,
            "--no-reorder" => reorder = false,
            _ => return Err(usage.to_string()),
        }
    }
    match sub.as_str() {
        "check" => {
            require()?;
            println!("ready: root, device-mapper with log-writes, dmsetup, loop devices, mkfs.ext4");
            Ok(())
        }
        "record" => {
            require()?;
            let rec = bl::record(&dir, &exe()?, secs, disk_mib)?;
            let entries = bl::load_log(&rec.log)?;
            println!(
                "recorded {} log entries, {} barriers, in {}",
                entries.len(),
                bl::barriers(&entries).len(),
                dir.display()
            );
            Ok(())
        }
        "verify" => {
            require()?;
            verify(&dir, states, reorder, seed)
        }
        _ => Err(usage.to_string()),
    }
}

fn verify(dir: &std::path::Path, states: usize, reorder: bool, seed: u64) -> Result<(), String> {
    let rec = bl::Recording {
        dir: dir.to_path_buf(),
        base: dir.join("base.img"),
        log: dir.join("log.img"),
        disk_bytes: 0,
    };
    let entries = bl::load_log(&rec.log)?;
    let plan = bl::plan(&entries, states, reorder);
    println!(
        "# Block-level power loss (PROVISIONAL until the reference runner, D2)\n\n{} entries, {} barriers, {} states\n",
        entries.len(),
        bl::barriers(&entries).len(),
        plan.len()
    );
    println!("| state | barrier | kind | required acks | lost | partial | integrity | verdict |\n| ---: | ---: | --- | ---: | ---: | ---: | ---: | --- |");
    let mut failed = false;
    let work = dir.join("work.img");
    let mnt = dir.join("state-mnt");
    std::fs::create_dir_all(&mnt).map_err(|e| e.to_string())?;
    for (k, state) in plan.iter().enumerate() {
        bl::make_state(&rec, &entries, *state, &work, seed)?;
        let required = bl::required_acks(&entries, state.0);
        let lp = Loop::attach(&work)?;
        let mounted = std::process::Command::new("mount")
            .arg(&lp.dev)
            .arg(&mnt)
            .status()
            .map_err(|e| e.to_string())?
            .success();
        let mut rep = Report::default();
        if mounted {
            let root = mnt.join("data");
            let top = required.iter().copied().max().unwrap_or(0);
            let r = Run {
                exe: PathBuf::new(),
                variant: Variant::A,
                case: Case::Steady,
                faults: 0,
                threads: 0,
                run_ms: (0, 0),
                seed,
            };
            if root.exists() {
                powerloss::verify(&root, &r, &required, top, 1, &mut rep, None)?;
            } else if !required.is_empty() {
                rep.lost = required.len() as u64;
                rep.failures.push("the data directory is gone".into());
            }
            let _ = std::process::Command::new("umount").arg(&mnt).status();
        } else {
            // A disk that will not mount after a crash is a finding: ext4's journal should make it mountable.
            rep.integrity_failures += 1;
            rep.failures.push("the replayed disk would not mount".into());
        }
        let clean = rep.clean();
        failed |= !clean;
        println!(
            "| {k} | {} | {} | {} | {} | {} | {} | {} |",
            state.0,
            if state.1.is_some() { "reordered" } else { "prefix" },
            required.len(),
            rep.lost,
            rep.partial,
            rep.integrity_failures,
            if clean { "pass" } else { "FAIL" }
        );
        for f in rep.failures.iter().take(2) {
            println!("  {f}");
        }
    }
    if failed {
        Err("the block-level test found a loss or an inconsistency".into())
    } else {
        Ok(())
    }
}
