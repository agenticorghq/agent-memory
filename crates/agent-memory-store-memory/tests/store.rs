//! The memory backend against the storage port: snapshots, rollback (savepoints and drop),
//! indexes kept by undo, the read filter, `around` windows and grouping.
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::model::enums::*;
use agent_memory_core::ports::{IdSource, SeqIds};
use agent_memory_core::storage::*;
use agent_memory_store_memory::MemoryBackend;

const DAY: i64 = 86_400_000;

fn store() -> Arc<dyn Store> {
    let b = MemoryBackend::new();
    let id = b
        .create(&NewStore {
            agent: "agt".into(),
            display_name: "a".into(),
            settings: vec![],
            created_at: 0,
        })
        .unwrap();
    b.open(&id).unwrap()
}

fn mem(ids: &SeqIds, text: &str, kind: Kind, valid_from: i64) -> NewMemory {
    let id = ids.uuid_v7(valid_from);
    let (authority, stored_kind) = kind.authority_and_stored();
    Memory {
        rid: MemRid(0),
        id,
        r#ref: format!("m-{}", id.tail10()),
        authority,
        stored_kind,
        origin: agent_memory_core::model::memory::Origin::Remember,
        trust: Trust::Agent,
        status: Status::Active,
        retired_reason: None,
        stage: Stage::Received,
        tier: Tier::Hot,
        sensitivity: Sensitivity::Normal,
        polarity: None,
        rule_scope: None,
        rule_key: None,
        text: text.into(),
        text_hash: 0,
        search_extra: String::new(),
        triple: None,
        subject_rid: None,
        object_rid: None,
        link_hints: LinkHints::default(),
        confidence: 1.0,
        stack: None,
        epoch: 1,
        session: None,
        trajectory: None,
        supersedes: None,
        valid_from,
        valid_to: None,
        recorded_at: valid_from,
        retired_at: None,
        appraisal: Appraisal::default(),
        tags: vec![],
        created_by: "dev".into(),
        has_detail: false,
        stale: false,
        row_version: 0,
    }
}

fn current(now: i64) -> MemoryQuery {
    MemoryQuery::new(MemoryFilter::current(now))
}

#[test]
fn snapshots_are_isolated_and_drop_rolls_back() {
    let (s, ids) = (store(), SeqIds::new(3));
    let before = s.read().unwrap();
    let mut w = s.write(WriteOpts::default()).unwrap();
    let m = mem(&ids, "first", Kind::Fact, 0);
    let r = m.r#ref.clone();
    w.insert_memories(&[m]).unwrap();
    w.commit().unwrap();
    assert_eq!(before.by_ref(&r).unwrap(), vec![], "an earlier snapshot does not see the commit");
    assert_eq!(s.read().unwrap().by_ref(&r).unwrap().len(), 1);
    {
        let mut w = s.write(WriteOpts::default()).unwrap();
        w.insert_memories(&[mem(&ids, "dropped", Kind::Fact, 0)]).unwrap();
        w.append_ops(&OpsEntry {
            at: 0,
            op: "x".into(),
            caller: "c".into(),
            session: None,
            affected: vec![],
            idempotency_key: None,
            input_hash: None,
            result: "ok".into(),
            response: None,
        })
        .unwrap();
    }
    let r = s.read().unwrap();
    assert_eq!(r.query(&current(1)).unwrap().total, 1, "a dropped transaction leaves nothing");
    assert_eq!(r.revision().unwrap(), Revision(0));
}

#[test]
fn savepoints_restore_rows_and_indexes() {
    let (s, ids) = (store(), SeqIds::new(4));
    let mut w = s.write(WriteOpts::default()).unwrap();
    let keep = mem(&ids, "keep", Kind::Fact, 0);
    let keep_rid = w.insert_memories(&[keep]).unwrap()[0];
    let sp = w.savepoint().unwrap();
    let gone = mem(&ids, "gone", Kind::Fact, 0);
    let (gone_ref, gone_id) = (gone.r#ref.clone(), gone.id);
    w.insert_memories(&[gone]).unwrap();
    w.update_memories(&[MemoryChange {
        rid: keep_rid,
        valid_to: Some(Some(5)),
        ..Default::default()
    }])
    .unwrap();
    w.enqueue(&[NewJob {
        kind: JobKind::Encode,
        target: "m:1".into(),
        priority: 1,
        next_attempt_at: 0,
    }])
    .unwrap();
    w.rollback_to(sp).unwrap();
    assert!(w.by_ref(&gone_ref).unwrap().is_empty() && w.by_id(&gone_id).unwrap().is_none());
    assert_eq!(w.memories(&[keep_rid]).unwrap()[0].valid_to, None);
    assert_eq!(w.pipeline_depth().unwrap().ready_jobs, 0);
    w.commit().unwrap();
    assert_eq!(s.read().unwrap().pipeline_depth().unwrap().pending_memories, 1);
}

#[test]
fn filters_windows_and_groups() {
    let (s, ids) = (store(), SeqIds::new(5));
    let mut w = s.write(WriteOpts::default()).unwrap();
    let mut rows = vec![];
    for d in 0..10 {
        let kind = if d % 2 == 0 { Kind::Event } else { Kind::Fact };
        rows.push(mem(&ids, &format!("memory of day {d}"), kind, d * DAY));
    }
    rows[3].valid_to = Some(4 * DAY);
    rows[4].status = Status::Retired;
    rows[4].retired_reason = Some(RetiredReason::Retracted);
    rows[4].retired_at = Some(5 * DAY);
    let rids = w.insert_memories(&rows).unwrap();
    w.commit().unwrap();
    let r = s.read().unwrap();
    assert_eq!(r.query(&current(20 * DAY)).unwrap().total, 8, "expired and retired are not current");
    let mut q = MemoryQuery::new(MemoryFilter {
        at: TimeSel::AsOf(3 * DAY),
        ..MemoryFilter::current(0)
    });
    assert_eq!(r.query(&q).unwrap().total, 4, "days 0-3 are valid at day 3");
    q.filter.at = TimeSel::Any;
    q.kinds = vec![Kind::Event];
    q.order = Order::Oldest;
    let page = r.query(&q).unwrap();
    assert_eq!(
        page.items.iter().map(|m| m.valid_from / DAY).collect::<Vec<_>>(),
        vec![0, 2, 6, 8],
        "retired day 4 is excluded"
    );
    let mut around = current(20 * DAY);
    around.around = vec![AroundWindow {
        lo: 5 * DAY,
        hi: 7 * DAY,
        lo_inclusive: false,
        hi_inclusive: true,
    }];
    around.exclude = Some(rids[5]);
    assert_eq!(
        r.query(&around)
            .unwrap()
            .items
            .iter()
            .map(|m| m.valid_from / DAY)
            .collect::<Vec<_>>(),
        vec![7, 6]
    );
    let groups = r.count(&current(20 * DAY), GroupBy::Kind).unwrap();
    assert_eq!(groups, vec![("event".to_string(), 4), ("fact".to_string(), 4)]);
    let mut page_q = current(20 * DAY);
    page_q.limit = 3;
    let p1 = r.query(&page_q).unwrap();
    assert_eq!((p1.items.len(), p1.total, p1.next_offset), (3, 8, Some(3)));
}
