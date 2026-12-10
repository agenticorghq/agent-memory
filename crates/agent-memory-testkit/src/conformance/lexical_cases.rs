//! Conformance of the read primitives E1b adds to the port (storage §5, §10.3): lexical statistics
//! and term document counts as FTS5 keeps them, the ranked and windowed `MATCH` shapes with the
//! filter applied exactly and the oversampling retries, details as their own index, and an
//! entity's mentions in recent and salient order with the filter applied through the memory rows.

use super::*;

/// The core's BM25 of a row for the given stems (FTS5's formula on the index's statistics).
fn core_score(r: &dyn ReadTxn, text: &str, extra: &str, stems: &[String]) -> Result<f64, String> {
    let stats = s(r.lexical_stats(LexIndex::Memories))?;
    let docs = s(r.term_docs(LexIndex::Memories, stems))?;
    let (freq, len) = row_frequencies(&[text, extra], &MEMORY_WEIGHTS, stems);
    Ok(bm25(&stats, &docs, &freq, len))
}

pub(super) fn lexical_stats_docs_and_shapes(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt")?;
    let texts = [
        "Billing tests fail on macOS because of the rounding mode.",
        "Deploys need a green canary for thirty minutes.",
        "Running billing deploys on Fridays is forbidden.",
        "The billing service rounds half-even.",
        "Retracted billing note that must not be found.",
    ];
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let mut rows = Vec::new();
    for (i, t) in texts.iter().enumerate() {
        let mut m = mem(&f.ids, t, Kind::Fact, i as i64);
        m.memory.search_extra = if i == 3 {
            "Billing_Service Billing Service".into()
        } else {
            String::new()
        };
        rows.push(m);
    }
    let mut rule = mem(&f.ids, "No billing changes on Fridays.", Kind::Fact, 9);
    rule.memory.authority = Authority::Rule;
    rule.memory.trust = Trust::Admin;
    rule.memory.polarity = Some(Polarity::Forbid);
    rule.memory.rule_scope = Some(RuleScope::OnMatch);
    rows.push(rule);
    let rids = s(w.insert_memories(&rows))?;
    s(w.put_details(&[DetailWrite {
        memory: rids[1],
        detail: "The quokka-gauge dashboard shows the canary error rate.".into(),
    }]))?;
    s(w.update_memories(&[MemoryChange {
        rid: rids[4],
        status: Some((Status::Retired, Some(RetiredReason::Retracted), Some(10))),
        ..Default::default()
    }]))?;
    // C7a: a backend may queue new rows for the index; the pipeline's round indexes them.
    s(w.index_pending(u32::MAX))?;
    s(w.commit())?;
    let r = s(f.store.read())?;
    // Retired rows leave the index: 5 rows (the rule included), their tokens over both columns.
    let stats = s(r.lexical_stats(LexIndex::Memories))?;
    let tokens: u64 = rows
        .iter()
        .take(4)
        .chain(rows.iter().skip(5))
        .map(|m| {
            (agent_memory_core::text::fts::terms(&m.memory.text).len() + agent_memory_core::text::fts::terms(&m.memory.search_extra).len())
                as u64
        })
        .sum();
    ensure!(
        stats == LexStats { rows: 5, tokens },
        "stats {stats:?}, want 5 rows and {tokens} tokens"
    );
    let stems: Vec<String> = ["billing", "deploys", "zebra", "quokka"]
        .iter()
        .map(|t| agent_memory_core::text::fts::stem(t))
        .collect();
    let docs = s(r.term_docs(LexIndex::Memories, &stems))?;
    ensure!(docs == [4, 2, 0, 0], "term docs {docs:?}");
    let ddocs = s(r.term_docs(LexIndex::Details, &stems))?;
    ensure!(ddocs == [0, 0, 0, 1], "detail term docs {ddocs:?}");
    ensure!(s(r.lexical_stats(LexIndex::Details))?.rows == 1, "one detail row");
    // Ranked: FTS5's BM25 over the MATCH terms, the filter and the rule exclusion applied.
    let f0 = MemoryFilter::current(100);
    let q = LexQuery {
        index: LexIndex::Memories,
        terms: vec!["billing".into(), "deploys".into()],
        shape: LexShape::Ranked,
        exclude_rules: true,
    };
    let hits = s(r.lexical(&f0, &q, 10))?;
    let got: Vec<MemRid> = hits.iter().map(|h| h.rid).collect();
    ensure!(got.len() == 4 && got[0] == rids[2], "ranked hits {got:?}");
    ensure!(
        !got.contains(&rids[4]) && !got.contains(&rids[5]),
        "retired and rule rows left out: {got:?}"
    );
    let qstems: Vec<String> = q.terms.iter().map(|t| agent_memory_core::text::fts::stem(t)).collect();
    for h in &hits {
        let core = core_score(r.as_ref(), &h.columns[0], &h.columns[1], &qstems)?;
        let close = (core - h.score).abs() <= 1e-9;
        ensure!(close, "score of {:?}: backend {} core {core}", h.rid, h.score);
    }
    // With rules: the rule is a candidate too.
    let with_rules = s(r.lexical(
        &f0,
        &LexQuery {
            exclude_rules: false,
            ..q.clone()
        },
        10,
    ))?;
    ensure!(with_rules.iter().any(|h| h.rid == rids[5]), "rules are indexed");
    // The filter: as of before the third row was valid.
    let early = MemoryFilter {
        at: TimeSel::AsOf(1),
        ..MemoryFilter::current(100)
    };
    let hits = s(r.lexical(&early, &q, 10))?;
    let got: Vec<MemRid> = hits.iter().map(|h| h.rid).collect();
    ensure!(got == [rids[1], rids[0]] || got == [rids[0], rids[1]], "as-of filter: {got:?}");
    // Newest window: by rowid descending, no score; the rule takes a place in the window before it
    // is left out.
    let win = LexQuery {
        shape: LexShape::Newest(3),
        ..q.clone()
    };
    let hits = s(r.lexical(&f0, &win, 10))?;
    let got: Vec<MemRid> = hits.iter().map(|h| h.rid).collect();
    ensure!(got == [rids[3], rids[2]] && hits.iter().all(|h| h.score == 0.0), "window {got:?}");
    // Details are their own index.
    let det = LexQuery {
        index: LexIndex::Details,
        terms: vec!["quokka".into()],
        shape: LexShape::Ranked,
        exclude_rules: true,
    };
    let hits = s(r.lexical(&f0, &det, 10))?;
    ensure!(hits.len() == 1 && hits[0].rid == rids[1], "detail hit");
    ensure!(
        s(r.lexical(&f0, &LexQuery { terms: vec![], ..q }, 10))?.is_empty(),
        "no terms, no hits"
    );
    Ok(())
}

pub(super) fn lexical_oversampling_retries(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt")?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    // 40 matching rows; only the 5 oldest pass the filter (as of their time), and they rank last.
    let mut rows = Vec::new();
    for i in 0..40 {
        let text = if i < 5 {
            format!("Ledger note {i} about invoices.")
        } else {
            format!("Ledger ledger ledger note {i} about invoices and ledger balances.")
        };
        rows.push(mem(&f.ids, &text, Kind::Fact, if i < 5 { 1 } else { 50 }));
    }
    let rids = s(w.insert_memories(&rows))?;
    s(w.index_pending(u32::MAX))?;
    s(w.commit())?;
    let r = s(f.store.read())?;
    let early = MemoryFilter {
        at: TimeSel::AsOf(2),
        ..MemoryFilter::current(100)
    };
    let q = LexQuery {
        index: LexIndex::Memories,
        terms: vec!["ledger".into()],
        shape: LexShape::Ranked,
        exclude_rules: true,
    };
    // limit 2: 4 x 2 = 8 candidates hold none of the 5; the 16x and 64x retries reach them.
    let hits = s(r.lexical(&early, &q, 2))?;
    let mut got: Vec<MemRid> = hits.iter().map(|h| h.rid).collect();
    got.sort();
    ensure!(got == rids[..5], "retries reach the filtered rows: {got:?}");
    Ok(())
}

pub(super) fn mentions_recent_salient_and_filtered(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt")?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let n = s(w.put_nodes(&[node(&f.ids, "Billing_Service", "service")]))?[0];
    let mut rows = Vec::new();
    for i in 0..4 {
        let mut m = mem(&f.ids, &format!("Billing_Service memory number {i}."), Kind::Fact, i * DAY);
        m.memory.appraisal.salience = [0.2, 0.9, 0.5, 0.1][i as usize];
        rows.push(m);
    }
    let rids = s(w.insert_memories(&rows))?;
    let mut mentions = Vec::new();
    for (i, rid) in rids.iter().enumerate() {
        mentions.push(Mention {
            node: n,
            memory: *rid,
            role: if i == 0 { 1 } else { 3 },
            at: i as i64 * DAY,
        });
    }
    s(w.put_mentions(&mentions))?;
    s(w.update_memories(&[MemoryChange {
        rid: rids[3],
        status: Some((Status::Retired, Some(RetiredReason::Retracted), Some(5 * DAY))),
        ..Default::default()
    }]))?;
    s(w.commit())?;
    let r = s(f.store.read())?;
    let now = MemoryFilter::current(10 * DAY);
    let recent = s(r.mentions_of(n, MentionOrder::Recent, &now, 2))?;
    let got: Vec<MemRid> = recent.items.iter().map(|m| m.memory).collect();
    ensure!(got == [rids[2], rids[1]] && recent.total == 3, "recent {got:?} of {}", recent.total);
    ensure!(recent.next_offset == Some(2), "a next page");
    let salient = s(r.mentions_of(n, MentionOrder::Salient, &now, 10))?;
    let got: Vec<MemRid> = salient.items.iter().map(|m| m.memory).collect();
    ensure!(got == [rids[1], rids[2], rids[0]], "salient {got:?}");
    ensure!(salient.items[2].role == 1, "roles kept");
    let early = MemoryFilter {
        at: TimeSel::AsOf(DAY),
        ..MemoryFilter::current(10 * DAY)
    };
    let past = s(r.mentions_of(n, MentionOrder::Recent, &early, 10))?;
    let got: Vec<MemRid> = past.items.iter().map(|m| m.memory).collect();
    ensure!(got == [rids[1], rids[0]] && past.total == 2, "as of day 1: {got:?}");
    Ok(())
}

pub(super) fn recent_and_salient(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt")?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let mut rows = Vec::new();
    for (i, sal) in [0.1f32, 0.8, 0.4, 0.9, 0.35].iter().enumerate() {
        let mut m = mem(&f.ids, &format!("Salience sample {i}."), Kind::Event, i as i64 * DAY);
        m.memory.appraisal.salience = *sal;
        rows.push(m);
    }
    let rids = s(w.insert_memories(&rows))?;
    s(w.update_memories(&[MemoryChange {
        rid: rids[3],
        status: Some((Status::Retired, Some(RetiredReason::Retracted), Some(5 * DAY))),
        ..Default::default()
    }]))?;
    s(w.commit())?;
    let r = s(f.store.read())?;
    let now = MemoryFilter::current(10 * DAY);
    let recent = s(r.recent(&now, DAY, 10))?;
    ensure!(recent == [rids[4], rids[2], rids[1]], "recent {recent:?}");
    ensure!(s(r.recent(&now, 0, 2))? == [rids[4], rids[2]], "limit");
    let salient = s(r.salient(&now, 0.3, 10))?;
    ensure!(salient == [rids[1], rids[2], rids[4]], "salient {salient:?}");
    let low = s(r.salient(&now, 0.05, 10))?;
    ensure!(low == [rids[1], rids[2], rids[4], rids[0]], "below the partial index: {low:?}");
    Ok(())
}

/// C7b: reads at now take the SQLite backend's indexed shape (`current = 1`, the index's order,
/// the fan from the index); the same read as of now takes the exact shape. Both return the same
/// rows and fan through staging, retirement, restore, supersession, probation, personal rows,
/// ties in time and salience, and a merged group.
pub(super) fn mentions_indexed_shape_matches_exact(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt")?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let nodes = s(w.put_nodes(&[node(&f.ids, "Ledger_Service", "service"), node(&f.ids, "Ledger_Svc", "service")]))?;
    let mut rows = Vec::new();
    for i in 0..40i64 {
        // Ties: four memories share each `at`, salience takes three values.
        let mut m = mem(&f.ids, &format!("Ledger_Service fact number {i}."), Kind::Fact, (i / 4) * DAY);
        m.memory.appraisal.salience = [0.3f32, 0.6, 0.6][(i % 3) as usize];
        match i % 10 {
            1 => {
                m.memory.status = Status::Staged;
                m.memory.trajectory = Some("trj_a".into());
            }
            2 => {
                m.memory.status = Status::Staged;
                m.memory.trajectory = Some("trj_b".into());
            }
            3 => m.memory.status = Status::Probation,
            4 => m.memory.sensitivity = Sensitivity::Personal,
            _ => {}
        }
        rows.push(m);
    }
    let rids = s(w.insert_memories(&rows))?;
    let mut mentions = Vec::new();
    for (i, rid) in rids.iter().enumerate() {
        let at = (i as i64 / 4) * DAY;
        mentions.push(Mention {
            node: nodes[0],
            memory: *rid,
            role: if i % 5 == 0 { 1 } else { 3 },
            at,
        });
        if i % 6 == 0 {
            // The same memory names the other node, in the same and in another role.
            mentions.push(Mention {
                node: nodes[1],
                memory: *rid,
                role: 3,
                at,
            });
            mentions.push(Mention {
                node: nodes[1],
                memory: *rid,
                role: 2,
                at,
            });
        }
    }
    s(w.put_mentions(&mentions))?;
    let retired = (Status::Retired, Some(RetiredReason::Retracted), Some(DAY));
    s(w.update_memories(&[
        MemoryChange {
            rid: rids[5],
            status: Some(retired),
            ..Default::default()
        },
        MemoryChange {
            rid: rids[15],
            valid_to: Some(Some(5 * DAY)),
            ..Default::default()
        },
        // Ends after now: no longer `current` in the index, still valid now.
        MemoryChange {
            rid: rids[35],
            valid_to: Some(Some(35 * DAY)),
            ..Default::default()
        },
        MemoryChange {
            rid: rids[25],
            status: Some(retired),
            ..Default::default()
        },
    ]))?;
    // Restored: retired, then active again.
    s(w.update_memories(&[MemoryChange {
        rid: rids[25],
        status: Some((Status::Active, None, None)),
        ..Default::default()
    }]))?;
    s(w.commit())?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    s(w.merge_node(nodes[1], nodes[0], DAY))?;
    s(w.commit())?;
    let r = s(f.store.read())?;
    let now = 30 * DAY;
    let filters = [
        MemoryFilter::current(now),
        MemoryFilter {
            own_trajectory: Some("trj_a".into()),
            ..MemoryFilter::current(now)
        },
        MemoryFilter {
            include_personal: false,
            ..MemoryFilter::current(now)
        },
        MemoryFilter {
            statuses: [Status::Active].into_iter().collect(),
            ..MemoryFilter::current(now)
        },
        MemoryFilter {
            min_trust: Some(Trust::Agent),
            ..MemoryFilter::current(now)
        },
    ];
    for (fi, fl) in filters.iter().enumerate() {
        let exact = MemoryFilter {
            at: TimeSel::AsOf(now),
            ..fl.clone()
        };
        for n in [nodes[0], nodes[1]] {
            for order in [MentionOrder::Recent, MentionOrder::Salient] {
                for limit in [1, 3, 7, 100] {
                    let a = s(r.mentions_of(n, order, fl, limit))?;
                    let b = s(r.mentions_of(n, order, &exact, limit))?;
                    let key = |p: &Page<Mention>| p.items.iter().map(|m| (m.memory, m.role, m.at)).collect::<Vec<_>>();
                    ensure!(
                        key(&a) == key(&b) && a.total == b.total && a.next_offset == b.next_offset,
                        "filter {fi}, {order:?}, limit {limit}: {:?} ({}) vs {:?} ({})",
                        key(&a),
                        a.total,
                        key(&b),
                        b.total
                    );
                }
            }
        }
    }
    Ok(())
}
