//! What was merged into a memory goes with it.

use agent_memory_core::model::enums::{RetiredReason, Status};
use agent_memory_core::ports::Clock;
use agent_memory_core::proto::v1::*;
use agent_memory_core::storage::{Link, LinkType, MemRid, MemoryChange, WriteOpts};

use super::{Bank, KINDS};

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
