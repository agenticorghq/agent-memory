//! Conformance cases of the store's rows: isolation, snapshots, filters, time, the queue,
//! idempotency, writer lanes and reopening.

use std::sync::Arc;

use agent_memory_core::ports::SeqIds;

use super::*;
use crate::backends::BackendKind;

pub(super) fn isolation_and_registry(kind: BackendKind) -> Result<(), String> {
    let inst = kind.make()?;
    let b = &inst.backend;
    let mut stores = Vec::new();
    for a in ["agt_b", "agt_a"] {
        let id = s(b.create(&NewStore {
            store_id: format!("st-{a}"),
            agent: a.into(),
            display_name: format!("Agent {a}"),
            settings: vec![],
            created_at: 5,
        }))?;
        stores.push(s(b.open(&id))?);
    }
    let dup = b.create(&NewStore {
        store_id: "st-dup".into(),
        agent: "agt_a".into(),
        display_name: "again".into(),
        settings: vec![],
        created_at: 6,
    });
    ensure!(
        dup.as_ref().is_err_and(|e| e.kind == StoreErrorKind::Conflict),
        "duplicate agent: {dup:?}"
    );
    let ids = SeqIds::new(1);
    let mut w = s(stores[0].write(WriteOpts::default()))?;
    let r = mem(&ids, "the quokka-secret gist of agent b", Kind::Fact, 0);
    let rref = r.memory.r#ref.clone();
    s(w.insert_memories(&[r]))?;
    s(w.commit())?;
    ensure!(
        s(stores[1].read())?.by_ref(&rref).map_err(|e| e.to_string())?.is_empty(),
        "another store's row is visible"
    );
    ensure!(s(s(stores[1].read())?.query(&current(1)))?.total == 0, "query crosses stores");
    let list = s(b.registry().stores(None, 10))?;
    ensure!(
        list.iter().map(|r| r.agent.as_str()).collect::<Vec<_>>() == ["agt_a", "agt_b"],
        "stores ordered by agent: {list:?}"
    );
    ensure!(s(b.registry().stores(Some(&"agt_a".to_string()), 10))?.len() == 1, "after");
    // `stores.last_used_at` (round 14): set by a touch, never moved back; the core's store id.
    let a = "agt_a".to_string();
    let rec =
        |b: &Arc<dyn Backend>| -> Result<StoreRecord, String> { s(b.registry().store_by_agent(&a))?.ok_or_else(|| "agt_a".to_string()) };
    ensure!(
        rec(b)?.last_used_at.is_none() && rec(b)?.id == "st-agt_a",
        "a new store: {:?}",
        rec(b)?
    );
    s(b.registry().apply(RegistryChange::Touch { agent: a.clone(), at: 70 }))?;
    s(b.registry().apply(RegistryChange::Touch { agent: a.clone(), at: 50 }))?;
    ensure!(rec(b)?.last_used_at == Some(70), "last_used_at {:?}", rec(b)?.last_used_at);
    ensure!(
        stores[0].agent() == "agt_b" && s(stores[0].schema_version())? >= 1,
        "agent and schema"
    );
    if let Some(dir) = &inst.dir {
        let reg = std::fs::read(dir.path.join("registry.db")).map_err(|e| e.to_string())?;
        let hay = String::from_utf8_lossy(&reg);
        ensure!(!hay.contains("quokka-secret"), "the registry holds memory content");
    }
    s(b.registry().apply(RegistryChange::SetState {
        agent: "agt_b".into(),
        state: AgentState::Archived,
    }))?;
    ensure!(
        s(b.registry().store_by_agent(&"agt_b".into()))?.map(|r| r.state) == Some(AgentState::Archived),
        "archived"
    );
    let id_a = s(b.registry().store_by_agent(&"agt_a".into()))?.map(|r| r.id).unwrap_or_default();
    drop(stores);
    s(b.archive(&id_a, ArchiveMode::Purge))?;
    ensure!(s(b.registry().store_by_agent(&"agt_a".into()))?.is_none(), "purged");
    Ok(())
}

pub(super) fn snapshots_and_rollback(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt")?;
    let before = s(f.store.read())?;
    let m = mem(&f.ids, "first memory", Kind::Fact, 0);
    let r = m.memory.r#ref.clone();
    let mut w = s(f.store.write(WriteOpts::default()))?;
    s(w.insert_memories(&[m]))?;
    s(w.commit())?;
    ensure!(s(before.by_ref(&r))?.is_empty(), "an earlier snapshot sees a later commit");
    drop(before);
    ensure!(s(s(f.store.read())?.by_ref(&r))?.len() == 1, "committed row");
    {
        let mut w = s(f.store.write(WriteOpts::default()))?;
        s(w.insert_memories(&[mem(&f.ids, "dropped memory", Kind::Fact, 0)]))?;
        s(w.append_ops(&ops(0, None)))?;
    }
    let r = s(f.store.read())?;
    ensure!(s(r.query(&current(1)))?.total == 1, "a dropped transaction leaves nothing");
    ensure!(s(r.revision())? == Revision(0), "revision unchanged");
    Ok(())
}

pub(super) fn savepoints_restore_rows_and_indexes(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt")?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let keep_rid = s(w.insert_memories(&[mem(&f.ids, "keep this", Kind::Fact, 0)]))?[0];
    let sp = s(w.savepoint())?;
    let gone = mem(&f.ids, "gone again", Kind::Fact, 0);
    let (gone_ref, gone_id) = (gone.memory.r#ref.clone(), gone.memory.id);
    s(w.insert_memories(&[gone]))?;
    s(w.update_memories(&[MemoryChange {
        rid: keep_rid,
        valid_to: Some(Some(5)),
        ..Default::default()
    }]))?;
    s(w.enqueue(&[NewJob {
        kind: JobKind::Encode,
        target: format!("m:{}", keep_rid.0),
        priority: 1,
        next_attempt_at: 0,
    }]))?;
    s(w.rollback_to(sp))?;
    ensure!(
        s(w.by_ref(&gone_ref))?.is_empty() && s(w.by_id(&gone_id))?.is_none(),
        "rolled-back insert visible"
    );
    ensure!(s(w.memories(&[keep_rid]))?[0].valid_to.is_none(), "rolled-back update visible");
    ensure!(s(w.pipeline_depth())?.ready_jobs == 0, "rolled-back job visible");
    s(w.commit())?;
    let r = s(f.store.read())?;
    ensure!(s(r.pipeline_depth())?.pending_memories == 1, "one pending memory");
    ensure!(s(r.memories(&[keep_rid]))?[0].row_version == 1, "row_version starts at 1");
    Ok(())
}

pub(super) fn filters_windows_and_groups(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt")?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let mut rows = vec![];
    for d in 0..10 {
        let k = if d % 2 == 0 { Kind::Event } else { Kind::Fact };
        rows.push(mem(&f.ids, &format!("memory of day {d}"), k, d * DAY));
    }
    rows[3].memory.valid_to = Some(4 * DAY);
    rows[4].memory.status = Status::Retired;
    rows[4].memory.retired_reason = Some(RetiredReason::Retracted);
    rows[4].memory.retired_at = Some(5 * DAY);
    rows[6].memory.tags = vec!["deploy".into(), "prod".into()];
    let rids = s(w.insert_memories(&rows))?;
    s(w.put_details(&[DetailWrite {
        memory: rids[7],
        detail: "the quokka gauge drifted".into(),
    }]))?;
    s(w.commit())?;
    let r = s(f.store.read())?;
    ensure!(s(r.query(&current(20 * DAY)))?.total == 8, "expired and retired are not current");
    let mut q = MemoryQuery::new(MemoryFilter {
        at: TimeSel::AsOf(3 * DAY),
        ..MemoryFilter::current(0)
    });
    ensure!(s(r.query(&q))?.total == 4, "days 0-3 are valid at day 3");
    q.filter.at = TimeSel::Any;
    q.kinds = vec![Kind::Event];
    q.order = Order::Oldest;
    let days: Vec<i64> = s(r.query(&q))?.items.iter().map(|m| m.valid_from / DAY).collect();
    ensure!(days == [0, 2, 6, 8], "retired day 4 excluded: {days:?}");
    let mut around = current(20 * DAY);
    around.around = vec![AroundWindow {
        lo: 5 * DAY,
        hi: 7 * DAY,
        lo_inclusive: false,
        hi_inclusive: true,
    }];
    around.exclude = Some(rids[5]);
    let days: Vec<i64> = s(r.query(&around))?.items.iter().map(|m| m.valid_from / DAY).collect();
    ensure!(days == [7, 6], "around window: {days:?}");
    let groups = s(r.count(&current(20 * DAY), GroupBy::Kind))?;
    ensure!(groups == [("event".to_string(), 4), ("fact".to_string(), 4)], "groups {groups:?}");
    let months = s(r.count(&current(20 * DAY), GroupBy::Month))?;
    ensure!(months == [("1970-01".to_string(), 8)], "months {months:?}");
    let mut page = current(20 * DAY);
    page.limit = 3;
    let p1 = s(r.query(&page))?;
    ensure!((p1.items.len(), p1.total, p1.next_offset) == (3, 8, Some(3)), "paging");
    page.offset = 6;
    let p3 = s(r.query(&page))?;
    ensure!((p3.items.len(), p3.next_offset) == (2, None), "last page");
    let mut text = current(20 * DAY);
    text.text = Some("Quokka gauge".into());
    ensure!(
        s(r.query(&text))?.items.iter().map(|m| m.rid).collect::<Vec<_>>() == [rids[7]],
        "text matches the detail"
    );
    let mut tags = current(20 * DAY);
    tags.tags = vec!["prod".into()];
    ensure!(s(r.query(&tags))?.total == 1, "tags");
    let mut win = current(20 * DAY);
    win.valid_from_in = Some((2 * DAY, 5 * DAY));
    ensure!(
        s(r.query(&win))?.total == 1,
        "valid_between [2, 5) minus the expired day 3 and retired day 4"
    );
    Ok(())
}

pub(super) fn time_supersede_and_retract(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt")?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let old = s(w.insert_memories(&[mem(&f.ids, "release 2.3 runs", Kind::Fact, 0)]))?[0];
    let mut bounded = mem(&f.ids, "freeze until day 2", Kind::Fact, 0);
    bounded.memory.valid_to = Some(2 * DAY);
    let b = s(w.insert_memories(&[bounded]))?[0];
    let new = s(w.insert_memories(&[mem(&f.ids, "release 2.4 runs", Kind::Fact, DAY)]))?[0];
    s(w.update_memories(&[
        MemoryChange {
            rid: old,
            valid_to: Some(Some(DAY)),
            ..Default::default()
        },
        MemoryChange {
            rid: new,
            supersedes: Some(Some(old)),
            ..Default::default()
        },
    ]))?;
    s(w.commit())?;
    let r = s(f.store.read())?;
    let at = |t: i64| -> Result<Vec<MemRid>, String> {
        let mut q = MemoryQuery::new(MemoryFilter {
            at: TimeSel::AsOf(t),
            ..MemoryFilter::current(0)
        });
        q.order = Order::Oldest;
        Ok(s(r.query(&q))?.items.iter().map(|m| m.rid).collect())
    };
    ensure!(at(DAY - 1)? == [old, b], "before the supersession");
    ensure!(at(DAY)? == [b, new], "at valid_to the old version is gone");
    ensure!(at(2 * DAY)? == [new], "time-bounded expiry without a write");
    ensure!(s(r.memories(&[new]))?[0].supersedes == Some(old), "supersedes");
    drop(r);
    let mut w = s(f.store.write(WriteOpts::default()))?;
    s(w.update_memories(&[MemoryChange {
        rid: new,
        status: Some((Status::Retired, Some(RetiredReason::Retracted), Some(3 * DAY))),
        ..Default::default()
    }]))?;
    s(w.commit())?;
    let r = s(f.store.read())?;
    let mut q = MemoryQuery::new(MemoryFilter {
        at: TimeSel::AsOf(DAY + 5),
        ..MemoryFilter::current(0)
    });
    ensure!(
        s(r.query(&q))?.items.iter().all(|m| m.rid != new),
        "retracted is gone from history too"
    );
    q.filter.at = TimeSel::Any;
    q.filter.statuses.insert(Status::Retired);
    let m = s(r.memories(&[new]))?;
    ensure!(
        m[0].retired_reason == Some(RetiredReason::Retracted) && m[0].retired_at == Some(3 * DAY),
        "retired row"
    );
    ensure!(s(r.query(&q))?.total == 3, "audit sees every row");
    Ok(())
}

pub(super) fn staged_visible_to_own_trajectory(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt")?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let mut st = mem(&f.ids, "a staged lesson", Kind::Lesson, 0);
    st.memory.status = Status::Staged;
    st.memory.trajectory = Some("t-1".into());
    s(w.insert_memories(&[st]))?;
    s(w.commit())?;
    let r = s(f.store.read())?;
    ensure!(s(r.query(&current(1)))?.total == 0, "staged hidden");
    let mut q = current(1);
    q.filter.own_trajectory = Some("t-1".into());
    ensure!(s(r.query(&q))?.total == 1, "own trajectory sees it");
    q.filter.own_trajectory = Some("t-2".into());
    ensure!(s(r.query(&q))?.total == 0, "another trajectory does not");
    Ok(())
}

pub(super) fn queue_leases_and_coalescing(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt")?;
    let job = |t: &str, p: i64| NewJob {
        kind: JobKind::Link,
        target: t.into(),
        priority: p,
        next_attempt_at: 0,
    };
    let mut w = s(f.store.write(WriteOpts::default()))?;
    s(w.enqueue(&[job("m:1", 100), job("m:1", 100), job("m:2", 900)]))?;
    ensure!(s(w.pipeline_depth())?.ready_jobs == 2, "coalesced duplicates");
    let l = s(w.claim("w1", &[JobKind::Link], 10, 1000, 1))?;
    ensure!(l.len() == 1 && l[0].target == "m:2", "highest priority first");
    ensure!(s(w.claim("w2", &[JobKind::Encode], 10, 1000, 5))?.is_empty(), "kind filter");
    let l2 = s(w.claim("w2", &[JobKind::Link], 10, 1000, 5))?;
    ensure!(l2.len() == 1 && l2[0].target == "m:1", "claim exclusion: {l2:?}");
    s(w.enqueue(&[job("m:1", 100)]))?;
    ensure!(s(w.pipeline_depth())?.ready_jobs == 1, "an update while leased enqueues behind it");
    ensure!(s(w.lease_active(l[0].job, &l[0].token, 1009))?, "live up to expiry");
    ensure!(!s(w.lease_active(l[0].job, &l2[0].token, 1009))?, "wrong lease token");
    ensure!(!s(w.lease_active(l[0].job, &l[0].token, 1010))?, "expired before replacement");
    ensure!(
        s(w.renew_lease(l[0].job, &l[0].token, 1010, 2000))?.is_none(),
        "cannot renew an expired lease"
    );
    let re = s(w.claim("w3", &[JobKind::Link], 2000, 1000, 5))?;
    ensure!(re.len() == 3, "expired leases are reclaimed: {}", re.len());
    let again = re.iter().find(|x| x.job == l[0].job).cloned().ok_or("lease")?;
    ensure!(again.token != l[0].token, "a reclaim gets a new token");
    ensure!(!s(w.finish(l[0].job, &l[0].token, &JobOutcome::Done))?, "a stale finish is refused");
    ensure!(
        s(w.finish(again.job, &again.token, &JobOutcome::Done))?,
        "the current lease finishes"
    );
    let other = re.iter().find(|x| x.job != l[0].job).cloned().ok_or("lease")?;
    let dead = JobOutcome::Failed {
        error: "boom".into(),
        retry_at: None,
    };
    ensure!(s(w.finish(other.job, &other.token, &dead))?, "fail");
    let d = s(w.pipeline_depth())?;
    ensure!(d.dead_jobs == 1 && d.leased_jobs == 1 && d.ready_jobs == 0, "depth {d:?}");
    let last = re
        .iter()
        .find(|x| x.job != l[0].job && x.job != other.job)
        .cloned()
        .ok_or("lease")?;
    let retry = JobOutcome::Failed {
        error: "later".into(),
        retry_at: Some(5000),
    };
    ensure!(s(w.finish(last.job, &last.token, &retry))?, "retry");
    ensure!(
        s(w.claim("w4", &[JobKind::Link], 4000, 1000, 5))?.is_empty(),
        "not before its retry time"
    );
    let back = s(w.claim("w4", &[JobKind::Link], 5000, 1000, 5))?;
    ensure!(back.len() == 1 && back[0].attempts == 1, "retried with its attempt count");
    ensure!(s(w.finish(back[0].job, &back[0].token, &JobOutcome::Later(6000)))?, "later");
    ensure!(
        s(w.claim("w4", &[JobKind::Link], 5999, 1000, 5))?.is_empty(),
        "not before the time it was put off to"
    );
    let back = s(w.claim("w4", &[JobKind::Link], 6000, 1000, 5))?;
    ensure!(back.len() == 1 && back[0].attempts == 1, "putting it off is no attempt");
    s(w.commit())?;
    Ok(())
}

pub(super) fn idempotency_and_events(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt")?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let r1 = s(w.append_ops(&ops(1, Some("k1"))))?;
    let r2 = s(w.append_ops(&ops(2, None)))?;
    ensure!(r1 == Revision(1) && r2 == Revision(2), "revisions {r1:?} {r2:?}");
    let e = s(w.append_events(&[NewEvent {
        at: 3,
        kind: 1,
        subject: "m:x".into(),
        session: None,
        data: vec![("stage".into(), "received".into())],
    }]))?;
    ensure!(e.0 >= 1, "event seq");
    let sess = s(w.put_session(&SessionWrite {
        id: "s-1".into(),
        parent: None,
        label: Some("main".into()),
        model: None,
        now: 1,
        thread: Default::default(),
    }))?;
    let again = s(w.put_session(&SessionWrite {
        id: "s-1".into(),
        parent: None,
        label: Some("main".into()),
        model: Some("m".into()),
        now: 2,
        thread: Default::default(),
    }))?;
    ensure!(sess == again, "session upsert");
    let mut sm = mem(&f.ids, "with a session", Kind::Fact, 0);
    sm.memory.session = Some("s-1".into());
    let rid = s(w.insert_memories(&[sm]))?[0];
    ensure!(s(w.memories(&[rid]))?[0].session.as_deref() == Some("s-1"), "session id round trip");
    s(w.commit())?;
    let r = s(f.store.read())?;
    ensure!(s(r.revision())? == Revision(2), "revision");
    let got = s(r.idempotent_response(&"dev_1".to_string(), "k1"))?.ok_or("stored response")?;
    ensure!(
        got.response == [1, 2, 3, 0, 255] && got.input_hash == "h1" && got.revision == Revision(1),
        "replay"
    );
    ensure!(
        s(r.idempotent_response(&"dev_2".to_string(), "k1"))?.is_none(),
        "keys are per caller"
    );
    Ok(())
}

pub(super) fn lanes_concurrent_writers(kind: BackendKind) -> Result<(), String> {
    use agent_memory_core::runtime::commit_pool::CommitPool;
    use agent_memory_core::runtime::lanes::{Lanes, Priority};
    let f = fixture(kind, "agt")?;
    let lanes = Arc::new(Lanes::new(4096, 64, Arc::new(CommitPool::new(8))));
    let ids = Arc::new(SeqIds::new(99));
    let mut threads = Vec::new();
    for client in 0..16 {
        let (lanes, store, ids) = (lanes.clone(), f.store.clone(), ids.clone());
        threads.push(std::thread::spawn(move || -> Result<(), String> {
            for i in 0..10 {
                let m = mem(&ids, &format!("client {client} write {i}"), Kind::Fact, i64::from(client * 100 + i));
                let fail = i == 5;
                let r = lanes.submit(&"agt".to_string(), store.clone(), Priority::Ack, move |txn| {
                    txn.insert_memories(&[m])?;
                    if fail {
                        return Err(agent_memory_core::ApiError::invalid("x", "refused after writing"));
                    }
                    Ok(())
                });
                if r.is_ok() == fail {
                    return Err(format!("client {client} write {i}: {r:?}"));
                }
            }
            Ok(())
        }));
    }
    for t in threads {
        t.join().map_err(|_| "a writer panicked".to_string())??;
    }
    let r = s(f.store.read())?;
    let mut q = MemoryQuery::new(MemoryFilter {
        at: TimeSel::Any,
        ..MemoryFilter::current(0)
    });
    q.limit = 1000;
    q.order = Order::Oldest;
    let rows = s(r.query(&q))?.items;
    ensure!(
        rows.len() == 16 * 9,
        "every acknowledged write once, refused ones rolled back: {}",
        rows.len()
    );
    for client in 0..16 {
        let mine: Vec<&Memory> = rows.iter().filter(|m| m.text.starts_with(&format!("client {client} "))).collect();
        ensure!(mine.windows(2).all(|p| p[0].rid < p[1].rid), "order preserved per client");
    }
    let st = lanes.stats();
    ensure!(st.ops == 160 && st.batches <= 160, "stats {st:?}");
    Ok(())
}

pub(super) fn reopen_sees_every_write(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt")?;
    let id = f.store.id().clone();
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let rid = s(w.insert_memories(&[mem(&f.ids, "durable memory", Kind::Fact, 0)]))?[0];
    s(w.append_ops(&ops(1, Some("k"))))?;
    s(w.commit())?;
    s(f.store.close())?;
    let Fixture { inst, store, .. } = f;
    drop(store);
    // A durable backend is reopened from its data root, as after a restart.
    let backend: Arc<dyn Backend> = match &inst.dir {
        Some(dir) => {
            let mut cfg = agent_memory_store_sqlite::SqliteConfig::new(dir.path.clone());
            if kind == BackendKind::SqliteNormal {
                cfg.durability = agent_memory_store_sqlite::Durability::Normal;
            }
            if kind == BackendKind::SqliteStage {
                cfg.design = agent_memory_store_sqlite::Design::B(agent_memory_store_sqlite::SyncMode::Files);
            }
            Arc::new(s(agent_memory_store_sqlite::SqliteBackend::open(cfg))?)
        }
        None => inst.backend.clone(),
    };
    let again = s(backend.open(&id))?;
    let r = s(again.read())?;
    ensure!(
        s(r.memories(&[rid]))?.len() == 1 && s(r.revision())? == Revision(1),
        "reopened store sees the writes"
    );
    Ok(())
}
