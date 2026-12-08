//! The LazyFS power-loss suite, a short run of it (evaluation §5, A1a-6): every design passes with
//! zero lost acknowledged operations, and the negative controls must lose some. Skipped, loudly,
//! when LazyFS is not mounted (`crates/agent-memory-testkit/tools/lazyfs.sh start`, needs
//! `/dev/fuse`); the full 60 + 20 fault run is `agent-memory-bench powerloss`.
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_store_sqlite::SyncfsHook;
use agent_memory_testkit::powerloss::{control_lost_data, run, Case, LazyFs, Run, Variant};

/// `lazyfs::clear-cache` drops every file's unsynced data on the mount, so the tests must not overlap.
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn go(variant: Variant, case: Case, faults: u32) -> Option<agent_memory_testkit::powerloss::Report> {
    let Some(fs) = LazyFs::from_env() else {
        eprintln!("SKIPPED: LazyFS is not mounted; the power-loss suite did not run");
        return None;
    };
    let hook = SyncfsHook(Arc::new(agent_memory_platform::syncfs));
    Some(
        run(
            &fs,
            &Run {
                exe: env!("CARGO_BIN_EXE_agent-memory-bench").into(),
                variant,
                case,
                faults,
                threads: 4,
                run_ms: (150, 900),
                seed: 7,
            },
            Some(hook),
        )
        .expect("the harness runs"),
    )
}

#[test]
fn designs_a_and_b_lose_no_acknowledged_write() {
    let _g = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    for v in [Variant::A, Variant::BFiles, Variant::BSyncfs] {
        for c in [
            Case::Steady,
            Case::WalCreation,
            Case::ReopenAfterEviction,
            Case::CheckpointTruncate,
            Case::JournalSizeLimit,
        ] {
            let Some(rep) = go(v, c, 3) else { return };
            assert!(rep.clean(), "{}: {:?}", rep.line(), rep.failures);
            assert!(rep.acked > 0, "{}: the writer acknowledged nothing", rep.line());
        }
    }
}

#[test]
fn the_negative_controls_must_lose_acknowledged_writes() {
    let _g = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    for v in [Variant::NormalControl, Variant::BNoSyncControl] {
        let Some(rep) = go(v, Case::Steady, 5) else { return };
        assert!(
            control_lost_data(&rep),
            "{}: the control lost nothing, the harness is blind",
            rep.line()
        );
    }
}
