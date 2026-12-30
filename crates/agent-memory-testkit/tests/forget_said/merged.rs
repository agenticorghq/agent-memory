//! What was merged into a memory goes with it.

use agent_memory_core::model::enums::{RetiredReason, Status};
use agent_memory_core::ports::Clock;
use agent_memory_core::proto::v1::*;
use agent_memory_core::storage::{Link, LinkType, MemRid, MemoryChange, WriteOpts};

use super::{Bank, KINDS, NOTED, REWORDED};

/// A merged memory can have been told again itself before it was merged. Deleting the one at the end of
/// such a chain names all of them, and so does deleting the one in its middle.
#[test]
fn a_delete_reaches_along_a_chain_of_merged_memories() {
    for kind in KINDS {
        for deleted in [0, 1] {
            let b = Bank::open(kind, false);
            // The same words with other tags are no twins, so all three are kept until the chain is made by hand.
            let refs: Vec<String> = ["a", "b", "c"]
                .into_iter()
                .map(|tag| {
                    let input = RememberInput {
                        text: "Livia goes to Hill School.".into(),
                        tags: vec![tag.into()],
                        ..Default::default()
                    };
                    let out: RememberOutput = b.agent("Remember", RequestMeta::default(), input);
                    b.learn();
                    out.written[0].r#ref.clone()
                })
                .collect();
            let rids: Vec<MemRid> = b.rows().iter().map(|m| m.rid).collect();
            let store = b.store();
            let mut txn = store.write(WriteOpts::default()).unwrap();
            for (from, to) in [(rids[1], rids[0]), (rids[2], rids[1])] {
                let merged = MemoryChange {
                    rid: from,
                    status: Some((Status::Retired, Some(RetiredReason::Merged), Some(b.clock.now_ms()))),
                    ..Default::default()
                };
                txn.update_memories(&[merged]).unwrap();
                let link = Link {
                    from,
                    kind: LinkType::SameEvent,
                    to,
                    weight: 1.0,
                    created_at: b.clock.now_ms(),
                };
                txn.put_links(&[link]).unwrap();
            }
            txn.commit().unwrap();

            let (_, _, text) = b.purge_of(
                forget_input::Target::Refs(RefList {
                    refs: vec![refs[deleted].clone()],
                }),
                false,
                "",
            );
            for (i, r) in refs.iter().enumerate() {
                assert_eq!(text.contains(r.as_str()), i != deleted, "{i} of {deleted}: {text}");
            }
        }
    }
}

/// A wish that is told again ends the older one. That is no other value: what says the same goes with it, in other words too.
#[test]
fn a_wish_that_was_told_again_goes_with_the_older_one() {
    for kind in KINDS {
        for told_again in [false, true] {
            let b = Bank::open(kind, true);
            // Both were learned. What somebody saves is for them to delete.
            for text in [NOTED, REWORDED] {
                b.capture(&[("user", text)]);
            }
            let rows = b.rows();
            let (older, newer) = (&rows[0], &rows[1]);
            let store = b.store();
            let mut txn = store.write(WriteOpts::default()).unwrap();
            let ended = MemoryChange {
                rid: older.rid,
                valid_to: Some(Some(b.clock.now_ms())),
                ..Default::default()
            };
            txn.update_memories(&[ended]).unwrap();
            let link = |from, kind, to| Link {
                from,
                kind,
                to,
                weight: 1.0,
                created_at: b.clock.now_ms(),
            };
            txn.put_links(&[link(newer.rid, LinkType::Supersedes, older.rid)]).unwrap();
            if told_again {
                txn.put_links(&[link(older.rid, LinkType::SameEvent, newer.rid)]).unwrap();
            }
            txn.commit().unwrap();
            let said = b.purge_of(
                forget_input::Target::Refs(RefList {
                    refs: vec![newer.r#ref.clone()],
                }),
                false,
                "",
            );
            let left: Vec<String> = b.rows().into_iter().filter(|m| !m.text.is_empty()).map(|m| m.text).collect();
            assert_eq!(left.iter().any(|t| t == NOTED), !told_again, "{left:?} {said:?}");
        }
    }
}
