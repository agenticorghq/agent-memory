//! Writer lanes (storage §7.3): one writer per store, group commit, a savepoint per operation.
#![forbid(unsafe_code)]

use std::sync::Arc;
use std::time::Duration;

use agent_memory_core::runtime::commit_pool::CommitPool;
use agent_memory_core::runtime::lanes::{Lanes, Priority};
use agent_memory_core::storage::{Backend, JobKind, NewJob, NewStore, Store};
use agent_memory_core::ApiError;
use agent_memory_store_memory::MemoryBackend;

fn store() -> Arc<dyn Store> {
    let b = MemoryBackend::new();
    let id = b
        .create(&NewStore {
            store_id: "st-agt".into(),
            agent: "agt".into(),
            display_name: "a".into(),
            settings: vec![],
            created_at: 0,
        })
        .unwrap();
    b.open(&id).unwrap()
}

fn job(n: u64) -> NewJob {
    NewJob {
        kind: JobKind::Encode,
        target: format!("m:{n}"),
        priority: 1,
        next_attempt_at: 0,
    }
}

fn ready(s: &Arc<dyn Store>) -> u64 {
    s.read().unwrap().pipeline_depth().unwrap().ready_jobs
}

#[test]
fn a_failing_operation_rolls_back_alone() {
    let s = store();
    let lanes = Lanes::new(16, 64, Arc::new(CommitPool::new(4)));
    let r = lanes.submit(&"agt".to_string(), s.clone(), Priority::Ack, |txn| {
        txn.enqueue(&[job(1)])?;
        Err::<(), _>(ApiError::invalid("x", "refused after writing"))
    });
    assert!(r.is_err());
    assert_eq!(ready(&s), 0, "the refused operation's write is rolled back");
    lanes
        .submit(&"agt".to_string(), s.clone(), Priority::Ack, |txn| Ok(txn.enqueue(&[job(2)])?))
        .unwrap();
    assert_eq!(ready(&s), 1);
}

#[test]
fn waiting_operations_ride_in_one_group_commit() {
    let s = store();
    let lanes = Arc::new(Lanes::new(4096, 64, Arc::new(CommitPool::new(4))));
    let slow = {
        let (lanes, s) = (lanes.clone(), s.clone());
        std::thread::spawn(move || {
            lanes.submit(&"agt".to_string(), s, Priority::Ack, |txn| {
                std::thread::sleep(Duration::from_millis(300));
                Ok(txn.enqueue(&[job(0)])?)
            })
        })
    };
    std::thread::sleep(Duration::from_millis(60));
    let waiters: Vec<_> = (1..=10)
        .map(|n| {
            let (lanes, s) = (lanes.clone(), s.clone());
            std::thread::spawn(move || lanes.submit(&"agt".to_string(), s, Priority::Ack, move |txn| Ok(txn.enqueue(&[job(n)])?)))
        })
        .collect();
    slow.join().unwrap().unwrap();
    for w in waiters {
        w.join().unwrap().unwrap();
    }
    assert_eq!(ready(&s), 11);
    let stats = lanes.stats();
    assert_eq!(stats.ops, 11);
    assert!(stats.batches < stats.ops, "the waiters were committed together: {stats:?}");
}

#[test]
fn a_full_lane_answers_busy() {
    let s = store();
    let lanes = Arc::new(Lanes::new(1, 64, Arc::new(CommitPool::new(4))));
    let slow = {
        let (lanes, s) = (lanes.clone(), s.clone());
        std::thread::spawn(move || {
            lanes.submit(&"agt".to_string(), s, Priority::Ack, |_| {
                std::thread::sleep(Duration::from_millis(300));
                Ok(())
            })
        })
    };
    std::thread::sleep(Duration::from_millis(60));
    let queued = {
        let (lanes, s) = (lanes.clone(), s.clone());
        std::thread::spawn(move || lanes.submit(&"agt".to_string(), s, Priority::Ack, |_| Ok(())))
    };
    std::thread::sleep(Duration::from_millis(60));
    let busy = lanes.submit(&"agt".to_string(), s, Priority::Ack, |_| Ok(()));
    assert_eq!(busy.unwrap_err().code, agent_memory_core::proto::v1::ErrorCode::Busy);
    slow.join().unwrap().unwrap();
    queued.join().unwrap().unwrap();
}
