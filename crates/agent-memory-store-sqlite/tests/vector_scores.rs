#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::model::enums::*;
use agent_memory_core::ports::{IdSource, SeqIds};
use agent_memory_core::storage::*;
use agent_memory_store_sqlite::{SqliteConfig, SqliteStore};

fn memory(ids: &SeqIds, index: usize) -> NewMemory {
    let id = ids.uuid_v7(0);
    let (authority, stored_kind) = Kind::Fact.authority_and_stored();
    let text = format!("memory {index}");
    NewMemory {
        memory: Memory {
            rid: MemRid(0),
            id,
            r#ref: format!("m-{}", id.tail10()),
            authority,
            stored_kind,
            origin: Origin::Remember,
            trust: Trust::Agent,
            status: Status::Active,
            retired_reason: None,
            stage: Stage::Received,
            tier: Tier::Hot,
            sensitivity: Sensitivity::Normal,
            polarity: None,
            rule_scope: None,
            rule_key: None,
            text_hash: agent_memory_core::text::text_hash(&text),
            text,
            search_extra: String::new(),
            triple: None,
            subject_rid: None,
            object_rid: None,
            confidence: 1.0,
            stack: None,
            epoch: 1,
            session: None,
            trajectory: None,
            supersedes: None,
            valid_from: 0,
            valid_to: None,
            recorded_at: 0,
            retired_at: None,
            appraisal: Appraisal::default(),
            tags: vec![],
            created_by: "dev".into(),
            has_detail: false,
            source: None,
            stale: false,
            row_version: 0,
        },
        link_hints: LinkHints::default(),
    }
}

fn embedding_space(name: &str) -> EmbeddingSpace {
    let center = vec![0.0; 8];
    EmbeddingSpace {
        id: 0,
        name: name.into(),
        model: "test-model".into(),
        weights_hash: "abc".into(),
        dims: 8,
        pooling: "cls".into(),
        query_prefix: String::new(),
        doc_prefix: String::new(),
        max_tokens: 512,
        center_hash: center_hash(&center),
        code_center: center,
        state: SpaceState::Active,
        created_at: 1,
    }
}

fn assert_scores(read: &(impl ReadTxn + ?Sized), space: SpaceId, rids: &[VecRid], query: &[f32]) -> Vec<(MemRid, u32)> {
    let expected: Vec<_> = read
        .vectors(space, rids)
        .unwrap()
        .into_iter()
        .map(|r| (r.memory, r.vec.iter().zip(query).map(|(a, b)| a * b).sum::<f32>().to_bits()))
        .collect();
    let actual: Vec<_> = read
        .score_vectors(space, rids, query)
        .unwrap()
        .into_iter()
        .map(|(m, score)| (m, score.to_bits()))
        .collect();
    assert_eq!(actual, expected);
    actual
}

#[test]
fn exact_vector_scores_match_point_reads_across_batches_and_snapshots() {
    let root = std::env::temp_dir().join(format!("am-vector-scores-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let store = SqliteStore::open(
        Arc::new(SqliteConfig::new(&root)),
        root.join("memory.db"),
        "st-v".into(),
        "agt_v".into(),
        0,
    )
    .unwrap();
    let ids = SeqIds::new(5);
    let mut w = store.write(WriteOpts::default()).unwrap();
    let primary = embedding_space("primary");
    let space = w.put_space(&primary).unwrap();
    let memories = w.insert_memories(&(0..270).map(|i| memory(&ids, i)).collect::<Vec<_>>()).unwrap();
    let writes: Vec<_> = memories
        .iter()
        .enumerate()
        .map(|(i, m)| {
            // The first three terms expose any regrouping of the f32 sum.
            let vec = vec![1e20, 1.0, -1e20, (i + 1) as f32 * 0.03125, -0.0, -0.25, f32::from_bits(3), -0.7];
            VectorWrite {
                memory: *m,
                code: centred_code(&vec, &primary.code_center),
                vec,
            }
        })
        .collect();
    let mut candidates = w.put_vectors(space, &writes).unwrap();
    let other_space = w.put_space(&embedding_space("other")).unwrap();
    let other = w.put_vectors(other_space, &writes[..1]).unwrap()[0];
    let first = candidates[0];
    candidates.extend([VecRid(0), other, VecRid(other.0 + 1)]);
    candidates.sort_unstable();
    let query = [1.0, 1.0, 1.0, -0.25, 2.0, -0.125, 0.25, -0.25, 1.0];
    let initial = assert_scores(w.as_ref(), space, &candidates, &query);
    assert_eq!(initial.len(), memories.len());
    w.commit().unwrap();

    let snapshot = store.read().unwrap();
    assert_eq!(assert_scores(snapshot.as_ref(), space, &candidates, &query), initial);
    assert_eq!(assert_scores(snapshot.as_ref(), space, &candidates, &[]).len(), initial.len());
    let reordered = [other, candidates[129], first, VecRid(0), first];
    assert_eq!(assert_scores(snapshot.as_ref(), space, &reordered, &[1.0; 3]).len(), 3);
    assert_eq!(assert_scores(snapshot.as_ref(), space, &[first, first], &query), [initial[0]; 2]);
    assert_eq!(assert_scores(snapshot.as_ref(), space, &[first], &query), initial[..1]);
    assert!(assert_scores(snapshot.as_ref(), space, &[], &query).is_empty());

    let mut w = store.write(WriteOpts::default()).unwrap();
    let tombstone = Tombstone {
        kind: "memory",
        deleted_at: 1,
        reason: "test".into(),
    };
    w.delete_memories(&memories[129..130], &tombstone).unwrap();
    w.commit().unwrap();
    assert_eq!(assert_scores(snapshot.as_ref(), space, &candidates, &query), initial);
    let fresh = store.read().unwrap();
    let mut remaining = initial;
    remaining.remove(129);
    assert_eq!(assert_scores(fresh.as_ref(), space, &candidates, &query), remaining);

    drop(fresh);
    drop(snapshot);
    drop(store);
    std::fs::remove_dir_all(root).unwrap();
}
