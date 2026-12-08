//! P1b conformance cases: the appraisal port (B2), and the activation and exposure port (B3).

use agent_memory_core::storage::*;

use super::*;
use crate::backends::BackendKind;

/// B2: calibration statistics upsert and roll back with the transaction, the tag window returns
/// one trajectory's memories by `recorded_at`, `store_meta` values round-trip, a changed appraisal
/// keeps its emotion labels, and `list`'s filters (`min_salience`, `emotion`, salience order) agree.
pub(super) fn appraisal_port(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "b2")?;
    let r = s(f.store.read())?;
    ensure!(s(r.self_report_stats("", "intensity"))?.is_none(), "no statistics yet");
    ensure!(s(r.meta_value("k"))?.is_none(), "no meta yet");
    drop(r);
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let stat = SelfReportStat {
        n: 3,
        mean: 0.625,
        m2: 0.1,
        updated_at: 7,
    };
    s(w.put_self_report_stats("", "intensity", &stat))?;
    s(w.set_meta_value("k", "v"))?;
    let sp = s(w.savepoint())?;
    s(w.put_self_report_stats("", "intensity", &SelfReportStat { n: 9, ..stat }))?;
    s(w.put_self_report_stats("m1", "felt:joy", &stat))?;
    s(w.rollback_to(sp))?;
    ensure!(
        s(w.self_report_stats("", "intensity"))?.as_ref() == Some(&stat),
        "the savepoint restored the row"
    );
    ensure!(s(w.self_report_stats("m1", "felt:joy"))?.is_none(), "the rolled-back row is gone");
    let mut rids = Vec::new();
    for (i, (text, traj, at)) in [("a", "t1", 100), ("b", "t1", 200), ("c", "t2", 150), ("d", "t1", 900)]
        .iter()
        .enumerate()
    {
        let mut m = mem(&f.ids, text, Kind::Fact, i as i64);
        m.memory.trajectory = Some((*traj).into());
        m.memory.recorded_at = *at;
        rids.push(s(w.insert_memories(&[m]))?[0]);
    }
    let mut hot = mem(&f.ids, "hot lesson", Kind::Fact, 9);
    hot.memory.appraisal = Appraisal {
        salience: 0.8,
        emotion: 4,
        emotion2: 7,
        ..Default::default()
    };
    let hot = s(w.insert_memories(&[hot]))?[0];
    s(w.commit())?;
    let r = s(f.store.read())?;
    ensure!(
        s(r.self_report_stats("", "intensity"))?.as_ref() == Some(&stat),
        "the statistics persist"
    );
    ensure!(s(r.meta_value("k"))?.as_deref() == Some("v"), "the meta value persists");
    ensure!(
        s(r.trajectory_window("t1", 100, 200, 10))? == vec![rids[0], rids[1]],
        "the window holds t1's memories in time order"
    );
    ensure!(s(r.trajectory_window("t1", 0, 1000, 2))?.len() == 2, "the window obeys its limit");
    ensure!(
        s(r.trajectory_window("none", 0, 1000, 5))?.is_empty(),
        "another trajectory is empty"
    );
    let mut q = MemoryQuery::new(MemoryFilter::current(1_000));
    q.min_salience = Some(0.5);
    ensure!(
        s(r.query(&q))?.items.iter().map(|m| m.rid).collect::<Vec<_>>() == vec![hot],
        "min_salience"
    );
    let mut q = MemoryQuery::new(MemoryFilter::current(1_000));
    q.emotion = Some(4);
    ensure!(s(r.query(&q))?.total == 1, "the first label matches");
    q.emotion = Some(7);
    ensure!(s(r.query(&q))?.total == 1, "the second label matches");
    q.emotion = Some(1);
    ensure!(s(r.query(&q))?.total == 4, "neutral is every memory without a label");
    let got = s(r.memories(&[hot]))?;
    ensure!(
        got[0].appraisal.emotion == 4 && got[0].appraisal.emotion2 == 7,
        "labels round-trip: {:?}",
        got[0].appraisal
    );
    Ok(())
}

/// B3: activation columns round-trip and roll back, `tier_due` lists the due memories earliest
/// first, `pinned` finds current time-bounded memories, exposures keep the first rank per scope,
/// and detail archiving is due only once.
pub(super) fn activation_port(kind: BackendKind) -> Result<(), String> {
    use agent_memory_core::model::activation::{Activation, Use};
    let f = fixture(kind, "b3")?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let mut a = mem(&f.ids, "plain memory", Kind::Fact, 1);
    a.memory.recorded_at = 100;
    let mut b = mem(&f.ids, "bounded memory", Kind::Fact, 2);
    b.memory.valid_to = Some(10_000);
    let a = s(w.insert_memories(&[a]))?[0];
    let b = s(w.insert_memories(&[b]))?[0];
    s(w.put_details(&[DetailWrite {
        memory: a,
        detail: "a long detail".into(),
    }]))?;
    let mut act = Activation::default();
    act.record(100, Use::Creation);
    act.record(300, Use::Opened);
    act.decay = 0.4;
    act.tier_check_at = Some(5_000);
    s(w.put_activation(a, &act))?;
    let mut act_b = Activation::default();
    act_b.record(200, Use::Creation);
    act_b.tier_check_at = Some(4_000);
    s(w.put_activation(b, &act_b))?;
    ensure!(s(w.put_activation(MemRid(999), &act)).is_err(), "an unknown memory is refused");
    let sp = s(w.savepoint())?;
    let mut changed = act.clone();
    changed.record(400, Use::Used);
    s(w.put_activation(a, &changed))?;
    s(w.rollback_to(sp))?;
    ensure!(s(w.activations(&[a]))?[0].1 == act, "the savepoint restored the activation");
    s(w.log_exposures(&ExposureScope("t:x".into()), &[(a, 3), (b, 1)], 50))?;
    s(w.log_exposures(&ExposureScope("t:x".into()), &[(a, 9)], 60))?;
    s(w.log_exposures(&ExposureScope("s:y".into()), &[(a, 2)], 70))?;
    s(w.set_archive(a, Some(900), false))?;
    s(w.commit())?;
    let r = s(f.store.read())?;
    let got = s(r.activations(&[a, b]))?;
    ensure!(
        got.len() == 2 && got[0].1 == act && got[1].1 == act_b,
        "activations round-trip: {got:?}"
    );
    ensure!(s(r.tier_due(3_999, 10))?.is_empty(), "nothing is due yet");
    ensure!(s(r.tier_due(4_500, 10))? == vec![b], "the earlier check is due first");
    ensure!(s(r.tier_due(9_999, 10))? == vec![b, a], "due memories come earliest first");
    ensure!(s(r.tier_due(9_999, 1))?.len() == 1, "the limit holds");
    ensure!(s(r.pinned(&[a, b], 5_000))? == vec![b], "a current time-bounded memory is pinned");
    ensure!(s(r.pinned(&[a, b], 20_000))?.is_empty(), "an expired one is not");
    let ex = s(r.exposures_of(&[a]))?;
    ensure!(ex.len() == 2, "one row per scope: {ex:?}");
    let t = ex.iter().find(|e| e.scope.0 == "t:x").ok_or("no t:x row")?;
    ensure!(t.first_rank == 3 && t.shown_at == 50, "a repeat keeps the first rank: {t:?}");
    ensure!(
        s(r.archive_due(899, 10))?.is_empty() && s(r.archive_due(900, 10))? == vec![a],
        "archive is due at its time"
    );
    ensure!(
        s(r.detail_archived(&[a, b]))? == vec![(a, false)],
        "only memories with a detail report"
    );
    drop(r);
    let mut w = s(f.store.write(WriteOpts::default()))?;
    s(w.set_archive(a, None, true))?;
    s(w.commit())?;
    let r = s(f.store.read())?;
    ensure!(s(r.archive_due(99_999, 10))?.is_empty(), "an archived detail is not due again");
    ensure!(s(r.detail_archived(&[a]))? == vec![(a, true)], "and reports archived");
    Ok(())
}
