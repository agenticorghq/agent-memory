//! P1b conformance cases: the appraisal port (B2), and the activation and exposure port (B3).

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

/// B11: the episode generator's search finds messages by the query's terms, best first, boosts a
/// seed's own messages by 1.5 and respects the limit; authors are recorded per message.
pub(super) fn episode_search(kind: BackendKind) -> Result<(), String> {
    use agent_memory_core::model::enums::Trust;
    let f = fixture(kind, "b11")?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let mk = |text: &str, seq: u32| EpisodeMessage {
        seq,
        role: "user".into(),
        source: Trust::Person,
        name: None,
        text: text.into(),
        memories: vec![],
        injected: false,
    };
    let id = f.ids.uuid_v7(5);
    let ep = s(w.put_episode(&NewEpisode {
        episode: Episode {
            rid: EpisodeRid(0),
            id,
            r#ref: format!("e-{}", id.tail10()),
            session: None,
            trajectory: None,
            created_by: "dev".into(),
            min_trust: Trust::Person,
            bytes: 100,
            occurred_at: 5_000,
            recorded_at: 5_000,
            state: EpisodeState::Stored,
            extracted_at: None,
        },
        messages: vec![
            mk("the canary gate blocked the deploy again", 0),
            mk("the canary gate blocked the deploy again", 1),
            mk("lunch on friday at noon", 2),
        ],
    }))?;
    let ana = s(w.put_nodes(&[Node {
        rid: NodeRid(0),
        id: f.ids.uuid_v7(6),
        r#ref: "n-0000000001".into(),
        name: "Ana".into(),
        name_key: "ana".into(),
        disambig: String::new(),
        kind: "person".into(),
        is_self: false,
        aliases: vec![],
        identities: vec![],
        summary: None,
        trust: Trust::Person,
        created_at: 0,
        updated_at: 0,
    }]))?[0];
    s(w.set_message_authors(ep, &[(1, ana)]))?;
    s(w.commit())?;
    let r = s(f.store.read())?;
    let q = LexQuery {
        index: LexIndex::Memories,
        terms: vec!["canary".into(), "deploy".into()],
        shape: LexShape::Ranked,
        exclude_rules: true,
    };
    let plain = s(r.lexical_episodes(&q, &[], 10))?;
    ensure!(plain.len() == 2, "only the two matching messages: {plain:?}");
    ensure!(
        plain[0].seq == 0 && plain[0].author.is_none(),
        "equal scores keep the older message first: {plain:?}"
    );
    ensure!(
        plain[0].at == 5_000 && plain[0].episode == ep,
        "the episode's time and id: {plain:?}"
    );
    let boosted = s(r.lexical_episodes(&q, &[ana], 10))?;
    ensure!(
        boosted[0].seq == 1 && boosted[0].author == Some(ana),
        "the seed's message leads: {boosted:?}"
    );
    let ratio = boosted[0].score / plain.iter().find(|h| h.seq == 1).map_or(1.0, |h| h.score);
    let boost_ok = (ratio - 1.5).abs() < 1e-9;
    ensure!(boost_ok, "the boost is 1.5: {ratio}");
    ensure!(s(r.lexical_episodes(&q, &[ana], 1))?.len() == 1, "the limit holds");
    let none = LexQuery {
        terms: vec!["zebra".into()],
        ..q
    };
    ensure!(s(r.lexical_episodes(&none, &[], 10))?.is_empty(), "no match, no hit");
    Ok(())
}

/// Among many messages, most of them holding the query's common words, the ones with its rare words
/// are found, the common words still order them, and tool results that match better but may not be
/// evidence do not crowd them out.
pub(super) fn episode_search_among_many(kind: BackendKind) -> Result<(), String> {
    use agent_memory_core::model::enums::Trust;
    let f = fixture(kind, "b11-many")?;
    let mut texts: Vec<(&str, String)> = (0..11_000)
        .map(|i| ("user", format!("the notes of meeting {i} are in the shared folder")))
        .collect();
    texts[3_000].1 = "a walnut cabinet with a brass handle and a key".into();
    texts[4_000].1 = "the key is in the walnut cabinet with the brass handle".into();
    texts.extend((0..900).map(|_| ("tool", "walnut key".to_string())));
    let mut w = s(f.store.write(WriteOpts::default()))?;
    for (n, said) in texts.chunks(100).enumerate() {
        let id = f.ids.uuid_v7(5);
        let messages = said
            .iter()
            .enumerate()
            .map(|(seq, (role, text))| EpisodeMessage {
                seq: seq as u32,
                role: (*role).into(),
                source: Trust::Person,
                name: None,
                text: text.clone(),
                memories: vec![],
                injected: false,
            })
            .collect();
        s(w.put_episode(&NewEpisode {
            episode: Episode {
                rid: EpisodeRid(0),
                id,
                r#ref: format!("e-{}", id.tail10()),
                session: None,
                trajectory: None,
                created_by: "dev".into(),
                min_trust: Trust::Person,
                bytes: 100,
                occurred_at: 5_000 + n as i64,
                recorded_at: 5_000 + n as i64,
                state: EpisodeState::Stored,
                extracted_at: None,
            },
            messages,
        }))?;
    }
    s(w.commit())?;
    let r = s(f.store.read())?;
    let find = |words: &str| -> Result<Vec<(String, f64)>, String> {
        let q = LexQuery {
            index: LexIndex::Memories,
            terms: words.split(' ').map(str::to_string).collect(),
            shape: LexShape::Ranked,
            exclude_rules: true,
        };
        let scope = EpisodeEvidenceScope {
            effective_at: 100_000,
            knowledge_revision: s(r.knowledge_revision())?,
            include_untrusted: false,
        };
        Ok(s(r.lexical_episode_evidence(&q, &[], 10, scope))?
            .0
            .into_iter()
            .map(|h| (h.text, h.score))
            .collect())
    };
    let hits = find("is the walnut key in the shared folder")?;
    ensure!(
        hits.len() >= 2 && hits[0].0 == texts[4_000].1 && hits[1].0 == texts[3_000].1,
        "the two user messages lead, the one with more of the words first: {hits:?}"
    );
    let common = find("the meeting notes")?;
    ensure!(
        common.len() == 10 && common.iter().all(|h| h.0.contains("notes of meeting")),
        "a query of common words still finds messages: {common:?}"
    );
    Ok(())
}
