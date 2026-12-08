//! Conformance cases of P1a A2 (the background runtime): lease release.

use agent_memory_core::storage::*;

use super::*;

pub(super) fn release_leases_returns_jobs_to_ready(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt")?;
    let job = |t: &str| NewJob {
        kind: JobKind::Link,
        target: t.into(),
        priority: 100,
        next_attempt_at: 0,
    };
    let mut w = s(f.store.write(WriteOpts::default()))?;
    s(w.enqueue(&[job("m:1"), job("m:2"), job("m:3")]))?;
    let mine = s(w.claim("engine", &[JobKind::Link], 10, 60_000, 2))?;
    ensure!(mine.len() == 2, "two claimed");
    let other = s(w.claim("worker-x", &[JobKind::Link], 10, 60_000, 1))?;
    ensure!(other.len() == 1, "another worker holds one");
    // A change arrived behind one of mine while it ran: a ready twin exists.
    s(w.enqueue(&[job(&mine[0].target)]))?;
    let d = s(w.pipeline_depth())?;
    ensure!(d.leased_jobs == 3 && d.ready_jobs == 1, "depth before: {d:?}");
    ensure!(s(w.release_leases("engine"))? == 2, "two released");
    let d = s(w.pipeline_depth())?;
    // The one with a twin is dropped (the twin covers it); the other is ready again.
    ensure!(d.leased_jobs == 1 && d.ready_jobs == 2, "depth after: {d:?}");
    ensure!(s(w.release_leases("engine"))? == 0, "idempotent");
    // The old leases are dead: a finish with the old token is refused, and the job claims anew.
    ensure!(
        !s(w.finish(mine[1].job, &mine[1].token, &JobOutcome::Done))?,
        "a released lease cannot finish"
    );
    let again = s(w.claim("engine", &[JobKind::Link], 11, 60_000, 5))?;
    ensure!(again.len() == 2, "both ready jobs are claimed again: {}", again.len());
    ensure!(again.iter().all(|a| mine.iter().all(|m| m.token != a.token)), "new lease tokens");
    s(w.commit())?;
    Ok(())
}
