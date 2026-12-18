use super::*;
use agent_memory_store_sqlite::{Design, SqliteBackend, SqliteConfig, SyncMode, STORE_STEPS};

const JAN_1: Millis = 1_735_689_600_000;
const JAN_3: Millis = JAN_1 + 2 * DAY;
const JAN_5: Millis = JAN_1 + 4 * DAY;

fn visible(store: &dyn Store, revision: Revision, time: Millis) -> Result<Vec<String>, String> {
    let r = s(store.read())?;
    let filter = MemoryFilter {
        at: TimeSel::AsOf(time),
        ..MemoryFilter::current(time)
    };
    Ok(s(r.historical_memories(revision, &filter, MemRid(u64::MAX), 10))?
        .into_iter()
        .map(|m| m.text)
        .collect())
}

pub(super) fn bitemporal_history_survives_restart_and_erasure(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt_history")?;
    let cutover = s(s(f.store.read())?.knowledge_cutover())?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let lyon = s(w.insert_memories(&[mem(&f.ids, "Lives in Lyon", Kind::Fact, JAN_1)]))?[0];
    s(w.commit())?;
    let first = s(s(f.store.read())?.knowledge_revision())?;
    ensure!(first > cutover, "knowledge advances even without a foreground operation receipt");

    let mut w = s(f.store.write(WriteOpts::default()))?;
    let mut correction = mem(&f.ids, "Lives in Paris", Kind::Fact, JAN_3);
    correction.memory.recorded_at = JAN_5;
    correction.memory.supersedes = Some(lyon);
    let paris = s(w.insert_memories(&[correction]))?[0];
    s(w.update_memories(&[MemoryChange {
        rid: lyon,
        valid_to: Some(Some(JAN_3)),
        ..Default::default()
    }]))?;
    s(w.commit())?;
    let second = s(s(f.store.read())?.knowledge_revision())?;
    ensure!(second > first, "replacement commits at a greater knowledge revision");
    ensure!(
        visible(f.store.as_ref(), Revision(cutover.0 - 1), JAN_3).is_err(),
        "pre-cutover revisions are unavailable"
    );
    ensure!(
        visible(f.store.as_ref(), Revision(second.0 + 1), JAN_3).is_err(),
        "future knowledge revisions are unavailable"
    );
    let foreign = fixture(kind, "agt_foreign_history")?;
    ensure!(
        visible(foreign.store.as_ref(), first, JAN_3).is_err(),
        "foreign revisions are unavailable"
    );

    let id = f.store.id().clone();
    s(f.store.close())?;
    let Fixture { inst, store, .. } = f;
    drop(store);
    let backend: Arc<dyn Backend> = if let Some(dir) = &inst.dir {
        let mut cfg = SqliteConfig::new(dir.path.clone());
        if kind == BackendKind::SqliteStage {
            cfg.design = Design::B(SyncMode::Files);
        }
        Arc::new(s(SqliteBackend::open(cfg))?)
    } else {
        inst.backend.clone()
    };
    let store = s(backend.open(&id))?;
    for (time, corrected) in [
        (JAN_3 - DAY, "Lives in Lyon"),
        (JAN_3, "Lives in Paris"),
        (JAN_3 + DAY, "Lives in Paris"),
    ] {
        ensure!(visible(store.as_ref(), first, time)? == ["Lives in Lyon"], "old belief at {time}");
        ensure!(visible(store.as_ref(), second, time)? == [corrected], "new belief at {time}");
    }

    let mut w = s(store.write(WriteOpts::default()))?;
    s(w.invalidate_assertion_history(&[lyon, paris]))?;
    s(w.update_memories(&[MemoryChange {
        rid: lyon,
        status: Some((Status::Retired, Some(RetiredReason::Retracted), Some(JAN_5))),
        ..Default::default()
    }]))?;
    s(w.delete_memories(
        &[paris],
        &Tombstone {
            kind: "memory",
            deleted_at: JAN_5,
            reason: "erasure".into(),
        },
    ))?;
    s(w.commit())?;
    for revision in [first, second] {
        for time in [JAN_3 - DAY, JAN_3, JAN_3 + DAY] {
            ensure!(
                visible(store.as_ref(), revision, time)?.is_empty(),
                "erasure applies to every old snapshot at {time}"
            );
        }
    }
    Ok(())
}

pub(super) fn knowledge_revision_follows_commits_and_savepoints(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt_revision")?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let old = s(w.insert_memories(&[mem(&f.ids, "same clock old", Kind::Fact, JAN_1)]))?[0];
    s(w.commit())?;
    let prior = s(s(f.store.read())?.knowledge_revision())?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let change = MemoryChange {
        rid: old,
        valid_to: Some(Some(JAN_1)),
        ..Default::default()
    };
    s(w.update_memories(std::slice::from_ref(&change)))?;
    drop(w);
    ensure!(
        s(s(f.store.read())?.knowledge_revision())? == prior,
        "rolled-back commit does not allocate"
    );

    let mut w = s(f.store.write(WriteOpts::default()))?;
    let before = s(w.savepoint())?;
    s(w.update_memories(&[change]))?;
    s(w.rollback_to(before))?;
    s(w.insert_memories(&[mem(&f.ids, "same clock new", Kind::Fact, JAN_1)]))?;
    match s(w.prepare_commit())? {
        CommitStep::Committed(_) => {}
        CommitStep::Durable(commit) => {
            s(commit())?;
        }
        CommitStep::Synced { wal, .. } => s(wal.stage.wait_durable(wal.seq))?,
    }
    let next = s(s(f.store.read())?.knowledge_revision())?;
    ensure!(next.0 == prior.0 + 1, "same-millisecond knowledge commits follow storage order");
    ensure!(
        visible(f.store.as_ref(), prior, JAN_1)? == ["same clock old"],
        "same-millisecond future row hidden"
    );
    ensure!(
        visible(f.store.as_ref(), next, JAN_1)? == ["same clock new", "same clock old"],
        "savepoint restored old knowledge"
    );
    Ok(())
}

pub(super) fn knowledge_cutover_backfills_current_rows(kind: BackendKind) -> Result<(), String> {
    if kind == BackendKind::Memory {
        return Ok(());
    }
    let dir = crate::backends::TempDir::new("knowledge-cutover")?;
    let mut old = SqliteConfig::new(dir.path.clone());
    let mut current = SqliteConfig::new(dir.path.clone());
    // Pin the schema immediately before 0010 even as newer migrations are added.
    old.steps = &STORE_STEPS[..STORE_STEPS.partition_point(|step| step.version < 10)];
    if kind == BackendKind::SqliteStage {
        old.design = Design::B(SyncMode::Files);
        current.design = old.design;
    }
    let id = {
        let legacy = s(SqliteBackend::open(old))?;
        let id = s(legacy.create(&NewStore {
            store_id: "st-legacy-history".into(),
            agent: "agt_legacy_history".into(),
            display_name: "legacy history".into(),
            settings: vec![],
            created_at: JAN_1,
        }))?;
        let store = s(legacy.open(&id))?;
        let mut w = s(store.write(WriteOpts::default()))?;
        let ids = SeqIds::new(77);
        s(w.insert_memories(&[mem(&ids, "existing assertion", Kind::Fact, JAN_1)]))?;
        s(w.commit())?;
        s(store.close())?;
        id
    };
    let upgraded = s(SqliteBackend::open(current))?;
    let store = s(upgraded.open(&id))?;
    let r = s(store.read())?;
    let cutover = s(r.knowledge_cutover())?;
    ensure!(cutover == s(r.knowledge_revision())?, "migration establishes one baseline snapshot");
    drop(r);
    ensure!(
        visible(store.as_ref(), cutover, JAN_1)? == ["existing assertion"],
        "backfilled evidence"
    );
    ensure!(
        visible(store.as_ref(), Revision(cutover.0 - 1), JAN_1).is_err(),
        "revision before the upgrade is unavailable"
    );
    Ok(())
}

pub(super) fn historical_episode_rewrite_preserves_unaffected_messages(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt_history_messages")?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let rid = s(w.insert_memories(&[mem(&f.ids, "a supported assertion", Kind::Fact, JAN_1)]))?[0];
    let id = f.ids.uuid_v7(JAN_1);
    let message = |seq: u32, text: &str| EpisodeMessage {
        seq,
        role: "user".into(),
        source: Trust::Person,
        name: None,
        text: text.into(),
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
            min_trust: Trust::Person,
            bytes: 52,
            occurred_at: JAN_1,
            recorded_at: JAN_1,
            state: EpisodeState::Stored,
            extracted_at: None,
        },
        messages: vec![message(0, "private marker"), message(1, "public marker")],
    }))?;
    s(w.put_evidence(rid, episode, &[0]))?;
    s(w.commit())?;
    let first = s(s(f.store.read())?.knowledge_revision())?;

    let mut w = s(f.store.write(WriteOpts::default()))?;
    s(w.put_evidence(rid, episode, &[1]))?;
    s(w.commit())?;
    let r = s(f.store.read())?;
    let second = s(r.knowledge_revision())?;
    ensure!(
        s(r.historical_evidence(&[rid], first))?.len() == 1,
        "the later evidence link is invisible"
    );
    ensure!(
        s(r.historical_evidence(&[rid], second))?.len() == 2,
        "both links are visible by the second commit"
    );
    drop(r);

    let mut w = s(f.store.write(WriteOpts::default()))?;
    let rows = s(w.texts_containing(&["private marker".into()], TextKind::Message, 0, 10))?;
    ensure!(rows.len() == 1, "one private message");
    s(w.rewrite_texts(&[TextRewrite {
        kind: TextKind::Message,
        rid: rows[0].rid,
        key: String::new(),
        text: "redacted marker".into(),
        extra: None,
    }]))?;
    s(w.commit())?;
    let r = s(f.store.read())?;
    let (_, old) = s(r.historical_episode(episode, first))?.ok_or("missing historical episode")?;
    ensure!(
        old.len() == 1 && old[0].seq == 1,
        "the unaffected message remains visible at its original revision"
    );
    let (_, latest) = s(r.historical_episode(episode, s(r.knowledge_revision())?))?.ok_or("missing latest episode")?;
    ensure!(
        latest.len() == 2 && latest[0].text == "redacted marker",
        "the rewrite is visible at its commit"
    );
    ensure!(
        visible(f.store.as_ref(), first, JAN_1)?.is_empty(),
        "old assertions citing erased evidence are unavailable"
    );
    Ok(())
}

pub(super) fn historical_claim_labels_follow_the_knowledge_revision(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt_history_names")?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let nodes = s(w.put_nodes(&[node(&f.ids, "Original name", "person"), node(&f.ids, "Lyon", "place")]))?;
    let rid = s(w.insert_memories(&[mem(&f.ids, "Lives in Lyon", Kind::Fact, JAN_1)]))?[0];
    s(w.update_memories(&[MemoryChange {
        rid,
        claim: Some(Some(Claim {
            subject: nodes[0],
            predicate: "lives_in".into(),
            object: nodes[1],
        })),
        ..Default::default()
    }]))?;
    s(w.commit())?;
    let old = s(s(f.store.read())?.knowledge_revision())?;

    let mut w = s(f.store.write(WriteOpts::default()))?;
    s(w.set_node_name(nodes[0], "Intermediate name", "intermediate name", JAN_3))?;
    s(w.set_node_name(nodes[0], "Current name", "current name", JAN_3))?;
    s(w.commit())?;
    let renamed = s(s(f.store.read())?.knowledge_revision())?;

    let label_at = |revision: Revision| -> Result<Option<String>, String> {
        let txn = s(f.store.read())?;
        let rows = s(txn.historical_memories(revision, &MemoryFilter::current(JAN_3), MemRid(u64::MAX), 10))?;
        Ok(rows.into_iter().find(|m| m.rid == rid).and_then(|m| m.triple).map(|t| t.subject))
    };
    ensure!(
        label_at(old)?.as_deref() == Some("Original name"),
        "an open assertion retains the old node label at K"
    );
    ensure!(
        label_at(renamed)?.as_deref() == Some("Current name"),
        "renames in one commit expose the final label"
    );

    let mut w = s(f.store.write(WriteOpts::default()))?;
    s(w.update_memories(&[MemoryChange {
        rid,
        stage: Some(Stage::Linked),
        ..Default::default()
    }]))?;
    s(w.commit())?;
    ensure!(
        label_at(old)?.as_deref() == Some("Original name"),
        "closing the version preserves prior labels"
    );
    Ok(())
}
