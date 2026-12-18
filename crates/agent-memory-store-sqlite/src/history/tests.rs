use agent_memory_core::model::enums::Trust;

use super::*;

fn store_before_cutover() -> Connection {
    let c = Connection::open_in_memory().unwrap();
    c.execute_batch("PRAGMA foreign_keys = ON").unwrap();
    crate::migrate::run_limited(&c, crate::migrate::STORE, SCHEMA_VERSION - 1, |c, step| {
        if step.version == 1 {
            c.execute_batch("INSERT INTO store_meta VALUES ('agent_id', 'agt_history'), ('store_id', 'st-history')")
                .map_err(|e| err("test store", e))?;
        }
        Ok(())
    })
    .unwrap();
    c
}

fn migrate_history(c: &Connection) -> Revision {
    crate::migrate::run(c, crate::migrate::STORE, |_, _| Ok(())).unwrap();
    bounds(c).unwrap().0
}

fn read_and_compare(c: &Connection, revision: Revision, filter: &MemoryFilter, through: u64, limit: u32) -> Vec<Memory> {
    let actual = memories(c, revision, filter, MemRid(through), limit).unwrap();
    // Restore the original single statement so that it reads the whole ID range in one pass.
    let mut sql = SNAPSHOTS.replace(" BETWEEN ?3 AND ?1", " <= ?1");
    let mut args = vec![
        Value::Integer(i64::try_from(through).unwrap_or(i64::MAX)),
        Value::Integer(revision.0 as i64),
    ];
    filter_sql(filter, &mut sql, &mut args);
    sql.push_str(" ORDER BY m.rid DESC LIMIT ?");
    args.push(Value::Integer(i64::from(limit)));
    let expected = c
        .prepare_cached(&sql)
        .and_then(|mut s| s.query_map(params_from_iter(args), memory)?.collect::<rusqlite::Result<Vec<_>>>())
        .unwrap();
    assert_eq!(
        actual, expected,
        "revision {revision:?}, through {through}, limit {limit}, filter {filter:?}"
    );
    actual
}

fn rids(rows: &[Memory]) -> Vec<u64> {
    rows.iter().map(|m| m.rid.0).collect()
}

#[test]
fn sparse_history_matches_unbounded_query() {
    let c = store_before_cutover();
    const GAP: u64 = 1_000_000_000;
    c.execute_batch(
        "INSERT INTO nodes (rid, id, ref, name, name_key, kind, trust, created_at, updated_at) VALUES
           (1, 'subject', 'subject', 'Old name', 'old name', 'person', 2, 0, 0),
           (2, 'object', 'object', 'Object', 'object', 'thing', 2, 0, 0);
         INSERT INTO sources (rid, id, ref, node_rid, uri, kind, content_hash, first_read_at, last_read_at)
           VALUES (1, 'source', 'source', 2, 'file:///history', 'file', 'source hash', 0, 0);
         WITH ids(rid) AS (VALUES (1), (513), (514), (1026), (1000000000), (1000000513), (1000001026), (2000000000))
         INSERT INTO memories (rid, id, ref, authority, kind, origin, trust, status, text, text_hash, valid_from, recorded_at, created_by)
           SELECT rid, printf('00000000-0000-7000-8000-%012x', rid), 'm-' || rid, 3, 1, 1, 2, 2, 'Assertion ' || rid, rid, 0, 0, 'test'
           FROM ids;
         UPDATE memories SET source_rid = 1, source_anchor = '#', source_hash = 'anchor hash' WHERE rid = 513;
         UPDATE memories SET sensitivity = 1 WHERE rid = 514;
         UPDATE memories SET trust = 4 WHERE rid = 1026;
         UPDATE memories SET status = 1, trajectory_id = 'own' WHERE rid = 1000000513;
         UPDATE memories SET status = 1, trajectory_id = 'other' WHERE rid = 1000001026;
         UPDATE memories SET subject_rid = 1, predicate = 'knows', object_rid = 2 WHERE rid = 1000000000;",
    )
    .unwrap();
    let cutover = migrate_history(&c);
    c.execute_batch(
        "UPDATE memories SET valid_to = 50, row_version = row_version + 1 WHERE rid = 1000000000;
         UPDATE memories SET salience = 0.25, row_version = row_version + 1 WHERE rid IN (513, 2000000000);
         UPDATE nodes SET name = 'New name', name_key = 'new name' WHERE rid = 1;
         INSERT INTO memories (rid, id, ref, authority, kind, origin, trust, status, text, text_hash, valid_from, recorded_at, created_by)
           VALUES (3000000000, '00000000-0000-7000-8000-0000b2d05e00', 'm-new', 3, 1, 1, 2, 2, 'Later assertion', 0, 45, 70, 'test');",
    )
    .unwrap();
    advance(&c).unwrap();
    let recent = bounds(&c).unwrap().1;
    let mut filter = MemoryFilter::current(50);
    filter.at = TimeSel::AsOf(50);
    let original = read_and_compare(&c, cutover, &filter, u64::MAX, u32::MAX);
    assert_eq!(rids(&original), [2 * GAP, GAP, 1026, 514, 513, 1]);
    assert_eq!(original[1].triple.as_ref().unwrap().subject, "Old name");
    assert_eq!(original[4].source.as_ref().unwrap().anchor, "#");
    assert_eq!(
        rids(&read_and_compare(&c, recent, &filter, u64::MAX, u32::MAX)),
        [3 * GAP, 2 * GAP, 1026, 514, 513, 1]
    );

    filter.at = TimeSel::AsOf(49);
    filter.own_trajectory = Some("own".into());
    filter.min_trust = Some(Trust::Person);
    filter.include_personal = false;
    let older_cursor = read_and_compare(&c, recent, &filter, GAP + 1025, 3);
    assert_eq!(rids(&older_cursor), [GAP + 513, GAP, 513]);
    assert_eq!(older_cursor[1].valid_to, Some(50));
    assert_eq!(older_cursor[1].triple.as_ref().unwrap().subject, "New name");

    let mut staged_only = filter.clone();
    staged_only.statuses.clear();
    assert_eq!(rids(&read_and_compare(&c, recent, &staged_only, u64::MAX, 2)), [GAP + 513]);
    staged_only.own_trajectory = None;
    assert!(read_and_compare(&c, recent, &staged_only, u64::MAX, 2).is_empty());

    for _ in 0..600 {
        c.execute(
            "UPDATE memories SET stale = 1 - stale, row_version = row_version + 1 WHERE rid = ?",
            [GAP as i64],
        )
        .unwrap();
        advance(&c).unwrap();
    }
    assert_eq!(read_and_compare(&c, recent, &filter, GAP + 1025, 3), older_cursor);

    c.execute_batch(
        "DELETE FROM memories WHERE rid = 2000000000;
         DELETE FROM sources WHERE rid = 1;
         UPDATE memories SET status = 5, retired_reason = 'retracted', retired_at = 100 WHERE rid = 514;",
    )
    .unwrap();
    advance(&c).unwrap();
    let latest = bounds(&c).unwrap().1;
    filter = MemoryFilter::current(50);
    assert_eq!(rids(&read_and_compare(&c, cutover, &filter, u64::MAX, u32::MAX)), [GAP, 1026, 1]);
    let after_erasure = read_and_compare(&c, latest, &filter, 2 * GAP, u32::MAX);
    assert_eq!(rids(&after_erasure), [1026, 513, 1]);
    assert!(after_erasure[1].source.is_none());
}

#[test]
fn history_limits_and_inclusive_cursors_match_unbounded_query() {
    let c = store_before_cutover();
    let cutover = migrate_history(&c);
    let mut filter = MemoryFilter::current(15);
    filter.at = TimeSel::Any;
    assert!(read_and_compare(&c, cutover, &filter, u64::MAX, 4097).is_empty());
    assert_eq!(
        memories(&c, Revision(cutover.0 - 1), &filter, MemRid(u64::MAX), 0)
            .unwrap_err()
            .kind,
        StoreErrorKind::Invalid
    );
    c.execute_batch(
        "WITH RECURSIVE ids(rid) AS (VALUES (1) UNION ALL SELECT rid + 1 FROM ids WHERE rid < 4097)
         INSERT INTO memories (rid, id, ref, authority, kind, origin, trust, status, text, text_hash, valid_from, recorded_at, created_by)
           SELECT rid, printf('00000000-0000-7000-8000-%012x', rid), 'm-' || rid, 3, 1, 1, 2, 2, 'Assertion ' || rid, rid, 0, 0, 'test'
           FROM ids;",
    )
    .unwrap();
    advance(&c).unwrap();
    let latest = bounds(&c).unwrap().1;
    for limit in [0, 1, 255, 256, 511, 512, 513, 4095, 4096, 4097, u32::MAX] {
        assert_eq!(
            read_and_compare(&c, latest, &filter, u64::MAX, limit).len(),
            limit.min(4097) as usize
        );
    }
    let partial = read_and_compare(&c, latest, &filter, 514, 1024);
    assert_eq!(rids(&partial), (1..=514).rev().collect::<Vec<_>>());
    assert!(read_and_compare(&c, latest, &filter, 0, 1).is_empty());
}
