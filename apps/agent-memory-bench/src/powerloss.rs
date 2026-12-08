//! `agent-memory-bench powerloss` and its writer child: the LazyFS power-loss suite of evaluation §5
//! (harness in `agent_memory_testkit::powerloss`). Needs a mounted LazyFS
//! (`crates/agent-memory-testkit/tools/lazyfs.sh start`, `/dev/fuse`).

use std::sync::Arc;

use agent_memory_store_sqlite::SyncfsHook;
use agent_memory_testkit::powerloss::{self, Case, ChildArgs, LazyFs, Run, Variant};

fn hook() -> SyncfsHook {
    SyncfsHook(Arc::new(agent_memory_platform::syncfs))
}

/// `powerloss-child <root> <variant> <case> <first_id> <threads>`: the writer the parent kills.
pub fn child(args: &[String]) -> Result<(), String> {
    let a = ChildArgs::parse(args).ok_or("usage: powerloss-child <root> <variant> <case> <first_id> <threads>")?;
    powerloss::child_main(&a, Some(hook()))
}

pub fn run(mut it: std::slice::Iter<'_, String>, usage: &str) -> Result<(), String> {
    let (mut faults, mut case_faults, mut control_faults, mut threads) = (60u32, 20u32, 20u32, 4usize);
    let mut variants: Vec<Variant> = vec![Variant::A, Variant::BFiles, Variant::BSyncfs];
    let mut cases: Vec<Case> = Case::ALL.to_vec();
    let mut run_ms = (100u64, 1500u64);
    while let Some(a) = it.next() {
        let mut val = || it.next().cloned().ok_or_else(|| usage.to_string());
        let list = |s: String| s.split(',').map(str::to_string).collect::<Vec<_>>();
        match a.as_str() {
            "--faults" => faults = val()?.parse().map_err(|_| usage.to_string())?,
            "--case-faults" => case_faults = val()?.parse().map_err(|_| usage.to_string())?,
            "--control-faults" => control_faults = val()?.parse().map_err(|_| usage.to_string())?,
            "--threads" => threads = val()?.parse().map_err(|_| usage.to_string())?,
            "--variants" => {
                variants = list(val()?)
                    .iter()
                    .map(|v| Variant::parse(v).ok_or_else(|| format!("unknown variant {v}")))
                    .collect::<Result<_, _>>()?
            }
            "--cases" => {
                cases = list(val()?)
                    .iter()
                    .map(|v| Case::parse(v).ok_or_else(|| format!("unknown case {v}")))
                    .collect::<Result<_, _>>()?
            }
            "--run-ms" => {
                let v = val()?;
                let (lo, hi) = v.split_once(',').ok_or_else(|| usage.to_string())?;
                run_ms = (
                    lo.parse().map_err(|_| usage.to_string())?,
                    hi.parse().map_err(|_| usage.to_string())?,
                );
            }
            _ => return Err(usage.to_string()),
        }
    }
    let fs = LazyFs::from_env().ok_or("LazyFS is not mounted (crates/agent-memory-testkit/tools/lazyfs.sh start; /dev/fuse needed)")?;
    // Two runs on one mount corrupt each other: hold the mount's lock for the whole run.
    let _lock =
        agent_memory_platform::lock::InstanceLock::acquire_waiting(&fs.lock_path(), std::time::Duration::from_secs(300)).map_err(|e| {
            format!(
                "another power-loss run holds the LazyFS mount ({e}; lock {}); waited 300 s",
                fs.lock_path().display()
            )
        })?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut failed = false;
    for v in variants {
        let list: Vec<Case> = if v.is_control() { vec![Case::Steady] } else { cases.clone() };
        for c in list {
            let n = if v.is_control() {
                control_faults
            } else if c == Case::Steady {
                faults
            } else {
                case_faults
            };
            let rep = powerloss::run(
                &fs,
                &Run {
                    exe: exe.clone(),
                    variant: v,
                    case: c,
                    faults: n,
                    threads,
                    run_ms,
                    seed: 0x9E37_79B9_7F4A_7C15 ^ u64::from(n),
                },
                Some(hook()),
            )?;
            let verdict = if v.is_control() {
                if powerloss::control_lost_data(&rep) {
                    "control lost data as it must"
                } else {
                    failed = true;
                    "FAIL: the control lost nothing, the harness is blind"
                }
            } else if rep.clean() {
                "pass"
            } else {
                failed = true;
                "FAIL"
            };
            println!("{} => {verdict}", rep.line());
            for f in rep.failures.iter().take(3) {
                println!("  {f}");
            }
        }
    }
    if failed {
        Err("the power-loss suite failed".into())
    } else {
        Ok(())
    }
}
