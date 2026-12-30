//! Conformance cases of P1a A10: the outbox read, the hourly purge, requeue, the purge of all
//! content, rebuilding derived indexes, and the store-level maintenance calls.

use super::*;

fn event(at: i64, subject: &str) -> NewEvent {
    NewEvent {
        at,
        kind: 1,
        subject: subject.into(),
        session: None,
        data: vec![("k".into(), "v".into())],
    }
}

fn ops(at: i64, key: Option<&str>) -> OpsEntry {
    OpsEntry {
        at,
        op: "remember".into(),
        caller: "dev".into(),
        session: None,
        affected: vec![],
        idempotency_key: key.map(str::to_string),
        input_hash: key.map(|_| "h".to_string()),
        result: "ok".into(),
        response: key.map(|_| vec![1, 2, 3]),
    }
}

pub(super) fn events_since_pages_in_order(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt")?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    for i in 1..=5 {
        s(w.append_events(&[event(i, &format!("m:{i}"))]))?;
    }
    s(w.commit())?;
    let r = s(f.store.read())?;
    let first = s(r.events_since(EventSeq(0), 3))?;
    ensure!(
        first.len() == 3 && first[0].1.subject == "m:1" && first[2].1.subject == "m:3",
        "first page"
    );
    ensure!(first[0].1.data == vec![("k".to_string(), "v".to_string())], "data round-trips");
    let rest = s(r.events_since(first[2].0, 10))?;
    ensure!(rest.len() == 2 && rest[1].1.subject == "m:5", "resume after the last seq");
    ensure!(s(r.events_since(rest[1].0, 10))?.is_empty(), "nothing after the end");
    ensure!(first[0].0 < first[1].0, "increasing seq");
    Ok(())
}

pub(super) fn purge_expired_drops_old_rows_and_frees_keys(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt")?;
    let day = 86_400_000i64;
    let now = 100 * day;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    s(w.append_ops(&ops(now - 2 * day, Some("old"))))?;
    s(w.append_ops(&ops(now - 1000, Some("new"))))?;
    s(w.append_events(&[event(now - 40 * day, "m:old"), event(now - day, "m:new")]))?;
    // A dead job older than 30 days and one that is recent.
    let job = |t: &str, at: i64| NewJob {
        kind: JobKind::Link,
        target: t.into(),
        priority: 1,
        next_attempt_at: at,
    };
    s(w.enqueue(&[job("m:1", now - 40 * day), job("m:2", now - day)]))?;
    let leases = s(w.claim("w", &[JobKind::Link], now, 1000, 5))?;
    let dead = JobOutcome::Failed {
        error: "x".into(),
        retry_at: None,
    };
    for l in &leases {
        ensure!(s(w.finish(l.job, &l.token, &dead))?, "dead");
    }
    ensure!(s(w.pipeline_depth())?.dead_jobs == 2, "two dead jobs");
    let r = s(w.purge_expired(&PurgePolicy::at(now)))?;
    ensure!(r.idempotency_keys == 1, "one key past 24 h: {r:?}");
    ensure!(r.events == 1 && r.dead_jobs == 1, "old event and old dead job: {r:?}");
    ensure!(
        s(w.idempotent_response(&"dev".to_string(), "old"))?.is_none(),
        "the old response is gone"
    );
    ensure!(
        s(w.idempotent_response(&"dev".to_string(), "new"))?.is_some(),
        "the recent one stays"
    );
    // The freed key can be used again.
    s(w.append_ops(&ops(now, Some("old"))))?;
    ensure!(s(w.idempotent_response(&"dev".to_string(), "old"))?.is_some(), "reused");
    // An expired key is also freed on demand.
    s(w.clear_idempotency(&"dev".to_string(), "new"))?;
    ensure!(s(w.idempotent_response(&"dev".to_string(), "new"))?.is_none(), "cleared");
    s(w.commit())?;
    ensure!(
        s(f.store.read())?.events_since(EventSeq(0), 10).map_err(|e| e.to_string())?.len() == 1,
        "durable"
    );
    Ok(())
}

pub(super) fn requeue_dead_runs_jobs_again(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt")?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let job = |t: &str| NewJob {
        kind: JobKind::Link,
        target: t.into(),
        priority: 1,
        next_attempt_at: 0,
    };
    s(w.enqueue(&[job("m:1"), job("m:2")]))?;
    let leases = s(w.claim("w", &[JobKind::Link], 5, 1000, 5))?;
    let dead = JobOutcome::Failed {
        error: "x".into(),
        retry_at: None,
    };
    for l in &leases {
        s(w.finish(l.job, &l.token, &dead))?;
    }
    // A newer ready job for m:2 covers it: the dead twin is dropped, not duplicated.
    s(w.enqueue(&[job("m:2")]))?;
    ensure!(s(w.requeue_dead(10))? == 2, "both dead jobs handled");
    let d = s(w.pipeline_depth())?;
    ensure!(d.dead_jobs == 0 && d.ready_jobs == 2, "depth {d:?}");
    let again = s(w.claim("w", &[JobKind::Link], 10, 1000, 5))?;
    ensure!(
        again.len() == 2 && again.iter().all(|l| l.attempts == 0 || l.target == "m:2"),
        "claimable again"
    );
    s(w.commit())?;
    Ok(())
}

pub(super) fn purge_all_content_leaves_the_store_empty(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt")?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let a = s(w.put_session(&SessionWrite {
        id: "s".into(),
        parent: None,
        label: None,
        model: None,
        now: 1,
        thread: Default::default(),
    }))?;
    let rids = s(w.insert_memories(&[
        mem(&f.ids, "first memory of the store", Kind::Fact, 0),
        mem(&f.ids, "second memory of it", Kind::Fact, 0),
    ]))?;
    s(w.enqueue(&[NewJob {
        kind: JobKind::Encode,
        target: format!("m:{}", rids[0].0),
        priority: 1,
        next_attempt_at: 0,
    }]))?;
    s(w.put_note_delta(&NoteDelta {
        scope: NoteScope::Agent,
        section: "plan".into(),
        session: a,
        op: NoteOp::Set,
        text: "x".into(),
        if_etag: None,
        created_at: 1,
    }))?;
    s(w.commit_notes(NoteScope::Agent, a, 2, "d", 1000))?;
    let id = f.ids.uuid_v7(3);
    s(w.put_watchpoint(&NewWatchpoint {
        id,
        r#ref: format!("w-{}", id.tail10()),
        on_entity: None,
        on_file_glob: None,
        on_tool: Some("t".into()),
        text: "w".into(),
        one_shot: true,
        trust: agent_memory_core::model::enums::Trust::Agent,
        created_at: 3,
        created_by: "d".into(),
        schedule: None,
    }))?;
    s(w.append_events(&[event(1, "m:1")]))?;
    ensure!(s(w.purge_all_content(50, "wipe"))? == 2, "two memories purged");
    ensure!(s(w.query(&current(100)))?.total == 0, "no memories");
    ensure!(
        s(w.pipeline_depth())?.pending_memories == 0 && s(w.pipeline_depth())?.ready_jobs == 0,
        "no jobs"
    );
    ensure!(
        s(w.notes(NoteScope::Agent, a))?.is_empty() && s(w.watchpoints(false))?.is_empty(),
        "no working memory"
    );
    s(w.commit())?;
    let r = s(f.store.read())?;
    ensure!(s(r.events_since(EventSeq(0), 10))?.len() == 1, "the outbox stays");
    ensure!(s(r.by_ref(&format!("m-{}", "0")))?.is_empty(), "no refs");
    // Ids are tombstoned: an import cannot resurrect them (checked through a second purge being a no-op).
    let mut w = s(f.store.write(WriteOpts::default()))?;
    ensure!(s(w.purge_all_content(60, "again"))? == 0, "nothing left");
    Ok(())
}

pub(super) fn maintenance_calls_on_the_store(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt")?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    s(w.insert_memories(&[mem(&f.ids, "a memory about quokkas", Kind::Fact, 0)]))?;
    let rebuilt = s(w.rebuild_derived())?;
    ensure!(rebuilt.memories == 1, "rebuilt one memory: {rebuilt:?}");
    s(w.commit())?;
    let c = s(f.store.check())?;
    ensure!(c.ok && c.problems.is_empty(), "sound: {c:?}");
    s(f.store.checkpoint())?;
    s(f.store.vacuum())?;
    match (kind, &f.inst.dir) {
        (BackendKind::Memory, _) => {
            ensure!(
                f.store.backup_into(std::path::Path::new("/nonexistent/x")).is_err(),
                "memory has no file to back up"
            );
        }
        (_, Some(dir)) => {
            let dest = dir.path.join("backup-test.db");
            s(f.store.backup_into(&dest))?;
            ensure!(dest.metadata().map(|m| m.len() > 0).unwrap_or(false), "the backup file exists");
            ensure!(f.store.backup_into(&dest).is_err(), "an existing file is not overwritten");
        }
        _ => {}
    }
    Ok(())
}

/// A purged memory leaves its episode's message ties and the evidence tables (the foreign keys
/// of SQLite; the memory backend does the same), so a later extraction submit finds no stale tie.
pub(super) fn purging_a_memory_drops_its_episode_ties(kind: BackendKind) -> Result<(), String> {
    use agent_memory_core::model::enums::Trust;
    let f = fixture(kind, "agt")?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let rid = s(w.insert_memories(&[mem(&f.ids, "the raw turn of a host that stores both", Kind::Fact, 0)]))?[0];
    let id = f.ids.uuid_v7(1);
    let ep = s(w.put_episode(&NewEpisode {
        episode: Episode {
            rid: EpisodeRid(0),
            id,
            r#ref: format!("e-{}", id.tail10()),
            session: None,
            trajectory: None,
            created_by: "dev".into(),
            min_trust: Trust::Agent,
            bytes: 10,
            occurred_at: 0,
            recorded_at: 0,
            state: EpisodeState::Stored,
            extracted_at: None,
        },
        messages: vec![EpisodeMessage {
            seq: 0,
            role: "user".into(),
            source: Trust::Agent,
            name: None,
            text: "the raw turn of a host that stores both".into(),
            memories: vec![rid],
            injected: false,
        }],
    }))?;
    s(w.put_evidence(rid, ep, &[0]))?;
    ensure!(s(w.episode(ep))?.ok_or("episode")?.1[0].memories == vec![rid], "tied");
    ensure!(
        s(w.delete_memories(
            &[rid],
            &Tombstone {
                kind: "memory",
                deleted_at: 5,
                reason: "t".into()
            }
        ))? == 1,
        "purged"
    );
    ensure!(
        s(w.episode(ep))?.ok_or("episode")?.1[0].memories.is_empty(),
        "the tie went with the memory"
    );
    ensure!(s(w.evidence_of(&[rid]))?.is_empty(), "no evidence for a purged memory");
    s(w.commit())?;
    Ok(())
}

/// Forgetting a request has to find what was learned from the whole conversation, not only from the request.
pub(super) fn what_was_heard_with_a_message(kind: BackendKind) -> Result<(), String> {
    use agent_memory_core::model::enums::Trust;
    let f = fixture(kind, "agt")?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let texts = ["the reply", "the request itself", "another conversation"];
    let new: Vec<NewMemory> = texts.iter().map(|t| mem(&f.ids, t, Kind::Fact, 0)).collect();
    let rids = s(w.insert_memories(&new))?;
    let ana = s(w.put_nodes(&[node(&f.ids, "Ana", "person")]))?[0];
    let mut rows = vec![];
    for n in 0..2 {
        let id = f.ids.uuid_v7(1 + n);
        let message = |seq: u32, role: &str| EpisodeMessage {
            seq,
            role: role.into(),
            source: Trust::Agent,
            name: None,
            text: format!("message {seq}"),
            memories: vec![],
            injected: false,
        };
        let episode = s(w.put_episode(&NewEpisode {
            episode: Episode {
                rid: EpisodeRid(0),
                id,
                r#ref: format!("e-{}", id.tail10()),
                session: None,
                trajectory: None,
                created_by: "dev".into(),
                min_trust: Trust::Agent,
                bytes: 10,
                occurred_at: 0,
                recorded_at: 0,
                state: EpisodeState::Stored,
                extracted_at: None,
            },
            messages: vec![message(0, "user"), message(1, "assistant")],
        }))?;
        if n == 0 {
            s(w.put_evidence(rids[0], episode, &[1]))?;
            s(w.put_evidence(rids[1], episode, &[0]))?;
            rows = s(w.message_rows(episode))?;
        } else {
            s(w.put_evidence(rids[2], episode, &[1]))?;
        }
    }
    let request = rows.iter().find(|r| r.0 == 0).ok_or("the row of the request")?.1;
    ensure!(
        s(w.memories_heard_with(&[], &[request]))? == rids[..2],
        "all of its conversation, and no other"
    );
    ensure!(s(w.memories_from_messages(&[], &[request]))? == rids[1..2], "only what cites it");
    ensure!(s(w.memories_heard_with(&[ana], &[]))?.is_empty(), "Ana wrote nothing yet");
    let episode = s(w.evidence_of(&rids[..1]))?[0].episode;
    s(w.set_message_authors(episode, &[(0, ana)]))?;
    ensure!(s(w.memories_heard_with(&[ana], &[]))? == rids[..2], "by who wrote the request");
    ensure!(s(w.memories_heard_with(&[], &[]))?.is_empty(), "nothing asked");
    Ok(())
}
