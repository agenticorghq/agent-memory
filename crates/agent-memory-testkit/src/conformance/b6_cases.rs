//! Conformance cases of P1b B6: core memories, the identity log with its lineage, and
//! `entity_stats`.

use agent_memory_core::storage::*;

use super::*;

fn core(ids: &SeqIds, memory: MemRid, facet: Facet, status: CoreStatus, strength: f32) -> NewCore {
    let id = ids.uuid_v7(0);
    CoreMemory {
        rid: CoreRid(0),
        id,
        r#ref: format!("c-{}", id.tail10()),
        memory,
        facet,
        counterpart: None,
        status,
        strength,
        evidence_count: 1,
        supersedes: None,
        last_change: None,
        proposed_at: 10,
        activated_at: Some(11),
        probation_until: None,
        ended_at: None,
    }
}

fn log(at: i64, change: IdentityChangeKind, core: CoreRid, facet: Facet, etag_before: &str, etag_after: &str) -> NewIdentityLog {
    IdentityLogRow {
        seq: 0,
        at,
        change,
        core: Some(core),
        facet,
        actor: "adm_1".into(),
        reason: "because".into(),
        text_before: None,
        text_after: None,
        etag_before: etag_before.into(),
        etag_after: etag_after.into(),
    }
}

pub(super) fn core_memories_and_the_identity_log(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt")?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let ms = s(w.insert_memories(&[
        mem(&f.ids, "Correctness over speed.", Kind::Fact, 1),
        mem(&f.ids, "Back up before migrations.", Kind::Lesson, 2),
        mem(&f.ids, "Ana prefers small pull requests.", Kind::Fact, 3),
        mem(&f.ids, "Write the failing test first.", Kind::Preference, 4),
    ]))?;
    let ana = s(w.put_nodes(&[node(&f.ids, "Ana", "person")]))?[0];
    let value = s(w.put_core(&core(&f.ids, ms[0], Facet::Value, CoreStatus::Active, 0.9)))?;
    let lesson = s(w.put_core(&core(&f.ids, ms[1], Facet::Lesson, CoreStatus::Probation, 0.5)))?;
    let style = s(w.put_core(&core(&f.ids, ms[3], Facet::Style, CoreStatus::Active, 0.7)))?;
    let mut rel = core(&f.ids, ms[2], Facet::Relationship, CoreStatus::Active, 0.6);
    let no_counterpart = w.put_core(&rel);
    ensure!(
        no_counterpart.is_err(),
        "a relationship core memory needs its counterpart: {no_counterpart:?}"
    );
    rel.counterpart = Some(ana);
    let rel_rid = s(w.put_core(&rel))?;
    let again = w.put_core(&core(&f.ids, ms[0], Facet::Purpose, CoreStatus::Active, 0.1));
    ensure!(
        again.as_ref().err().map(|e| e.kind) == Some(StoreErrorKind::Conflict),
        "a memory is one live core memory: {again:?}"
    );
    let order: Vec<Facet> = s(w.core_memories(&[]))?.iter().map(|c| c.facet).collect();
    ensure!(
        order == [Facet::Value, Facet::Relationship, Facet::Lesson, Facet::Style],
        "by facet: {order:?}"
    );
    ensure!(
        s(w.core_memories(&[CoreStatus::Active]))?.len() == 3,
        "statuses filter (the probationary lesson is left out)"
    );
    // Two changes, with lineage.
    let sp = s(w.savepoint())?;
    let first = s(w.log_identity(
        &log(100, IdentityChangeKind::Edit, value, Facet::Value, "e0", "e1"),
        &[LineageRow {
            memory_id: f.ids.uuid_v7(1),
            role: LineageRole::Edit,
            weight: 1.0,
            raw: 1.0,
            trust: Trust::Admin,
            trigger: true,
        }],
    ))?;
    ensure!(first == 1, "seq starts at 1: {first}");
    s(w.rollback_to(sp))?;
    ensure!(
        s(w.identity_log(&IdentityQuery::default()))?.is_empty(),
        "rollback removes the log row"
    );
    ensure!(s(w.identity_lineage(first))?.is_empty(), "and its lineage");
    let (m_a, m_b) = (f.ids.uuid_v7(2), f.ids.uuid_v7(3));
    let seq1 = s(w.log_identity(
        &log(100, IdentityChangeKind::Edit, value, Facet::Value, "e0", "e1"),
        &[
            LineageRow {
                memory_id: m_a,
                role: LineageRole::Edit,
                weight: 1.0,
                raw: 1.0,
                trust: Trust::Admin,
                trigger: true,
            },
            LineageRow {
                memory_id: m_b,
                role: LineageRole::Support,
                weight: 0.25,
                raw: 0.3,
                trust: Trust::Agent,
                trigger: false,
            },
        ],
    ))?;
    let mut second = log(200, IdentityChangeKind::Revert, lesson, Facet::Lesson, "e1", "e0");
    second.text_before = Some(ms[1]);
    let seq2 = s(w.log_identity(&second, &[]))?;
    let seq3 = s(w.log_identity(&log(300, IdentityChangeKind::Edit, style, Facet::Style, "e0", "e2"), &[]))?;
    ensure!((seq1, seq2, seq3) == (1, 2, 3), "seq: {seq1} {seq2} {seq3}");
    let mut ch = CoreChange::of(value);
    ch.last_change = Some(seq1);
    ch.status = Some(CoreStatus::Demoted);
    ch.ended_at = Some(Some(150));
    s(w.update_cores(&[ch]))?;
    let missing = w.update_cores(&[CoreChange::of(CoreRid(999))]);
    ensure!(
        missing.err().map(|e| e.kind) == Some(StoreErrorKind::NotFound),
        "an unknown core memory"
    );
    s(w.commit())?;
    let r = s(f.store.read())?;
    let v = s(r.cores(&[value]))?.remove(0);
    ensure!(
        v.status == CoreStatus::Demoted && v.last_change == Some(1) && v.ended_at == Some(150) && v.activated_at == Some(11),
        "update: {v:?}"
    );
    ensure!(
        s(r.core_by_ref(&v.r#ref))?.len() == 1 && s(r.core_by_ref("c-0000000000"))?.is_empty(),
        "by ref"
    );
    let rel_found = s(r.relationship(ana))?;
    ensure!(rel_found.map(|c| c.rid) == Some(rel_rid), "relationship by counterpart");
    ensure!(s(r.relationship(NodeRid(777)))?.is_none(), "no relationship for an unknown entity");
    let all = s(r.identity_log(&IdentityQuery::default()))?;
    ensure!(
        all.iter().map(|x| x.seq).collect::<Vec<_>>() == [3, 2, 1],
        "newest first: {:?}",
        all.iter().map(|x| x.seq).collect::<Vec<_>>()
    );
    ensure!(
        all[2].change == IdentityChangeKind::Edit && all[2].etag_after == "e1" && all[2].actor == "adm_1",
        "row: {:?}",
        all[2]
    );
    ensure!(all[1].text_before == Some(ms[1]) && all[1].text_after.is_none(), "text rids");
    let seqs = |q: IdentityQuery| -> Result<Vec<u64>, String> { Ok(s(r.identity_log(&q))?.iter().map(|x| x.seq).collect()) };
    ensure!(
        seqs(IdentityQuery {
            kinds: vec![IdentityChangeKind::Edit],
            ..Default::default()
        })? == [3, 1],
        "kinds"
    );
    ensure!(
        seqs(IdentityQuery {
            facets: vec![Facet::Lesson, Facet::Style],
            ..Default::default()
        })? == [3, 2],
        "facets"
    );
    ensure!(
        seqs(IdentityQuery {
            since: Some(150),
            ..Default::default()
        })? == [3, 2],
        "since"
    );
    ensure!(
        seqs(IdentityQuery {
            until: Some(200),
            ..Default::default()
        })? == [2, 1],
        "until"
    );
    ensure!(
        seqs(IdentityQuery {
            before: Some(3),
            limit: 1,
            ..Default::default()
        })? == [2],
        "before and limit"
    );
    ensure!(
        seqs(IdentityQuery {
            from: Some(2),
            ..Default::default()
        })? == [3, 2],
        "from"
    );
    ensure!(
        s(r.identity_change(2))?.map(|x| x.change) == Some(IdentityChangeKind::Revert),
        "one change"
    );
    ensure!(s(r.identity_change(9))?.is_none(), "an unknown change");
    let lineage = s(r.identity_lineage(seq1))?;
    ensure!(
        lineage.len() == 2 && lineage[0].role == LineageRole::Edit && lineage[0].trigger && lineage[1].weight == 0.25,
        "lineage by role then weight: {lineage:?}"
    );
    ensure!(
        lineage[0].memory_id == m_a && lineage[1].trust == Trust::Agent,
        "lineage ids and trust survive"
    );
    Ok(())
}

pub(super) fn entity_stats_fold_deltas(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt")?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let ana = s(w.put_nodes(&[node(&f.ids, "Ana", "person")]))?[0];
    ensure!(s(w.entity_stats(ana))?.is_none(), "no row before a delta");
    let d = |at: i64, valence: f32, salience: f32, emotion: usize| {
        let mut e = EntityStats {
            mentions: 1,
            first_at: Some(at),
            last_at: Some(at),
            valence_sum: valence,
            valence_n: 1,
            salience_max: salience,
            ..Default::default()
        };
        e.emotions[emotion] = 1;
        e
    };
    let sp = s(w.savepoint())?;
    s(w.put_entity_stats(&[EntityStatsDelta {
        node: ana,
        delta: d(50, 0.5, 0.2, 1),
    }]))?;
    s(w.rollback_to(sp))?;
    ensure!(s(w.entity_stats(ana))?.is_none(), "a rolled back delta leaves nothing");
    s(w.put_entity_stats(&[
        EntityStatsDelta {
            node: ana,
            delta: d(50, 0.5, 0.2, 1),
        },
        EntityStatsDelta {
            node: ana,
            delta: d(30, -0.25, 0.8, 3),
        },
    ]))?;
    let mut fb = EntityStats {
        feedback_pos: 2,
        feedback_neg: 1,
        interactions: 3,
        ..Default::default()
    };
    fb.last_at = Some(90);
    s(w.put_entity_stats(&[EntityStatsDelta { node: ana, delta: fb }]))?;
    s(w.commit())?;
    let r = s(f.store.read())?;
    let st = s(r.entity_stats(ana))?.ok_or("stats row")?;
    ensure!(
        st.mentions == 2 && st.interactions == 3 && st.first_at == Some(30) && st.last_at == Some(90),
        "counters and instants: {st:?}"
    );
    ensure!(
        (st.valence_mean() - 0.125).abs() < 1e-6 && (st.salience_max - 0.8).abs() < 1e-6,
        "valence mean and salience max: {st:?}"
    );
    ensure!(
        st.emotions == [0, 1, 0, 1, 0, 0, 0] && st.feedback_pos == 2 && st.feedback_neg == 1,
        "emotions and feedback: {st:?}"
    );
    Ok(())
}
