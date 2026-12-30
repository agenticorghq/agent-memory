//! Independent reference for the complete, ordered shortlist.

use super::*;

#[test]
fn shortlist_matches_exhaustive_byte_distances() {
    let hot = code_flags(Tier::Hot, Status::Active, false);
    let cold = code_flags(Tier::Cold, Status::Active, false);
    let staged = code_flags(Tier::Hot, Status::Staged, false);
    let mut filter = MemoryFilter::current(0);
    filter.own_trajectory = Some("own".into());

    for dims in [1usize, 64, 65, 320, 321, 384, 385, 768] {
        let mut space = test_space(dims as u32);
        for (i, c) in space.code_center.iter_mut().enumerate() {
            *c = (i % 7) as f32 * 0.125;
        }
        let mut ix = CodeIndex::with_capacity(&space, 64);
        let mut rows = BTreeMap::new();
        let mut seed = 0x87a9_5a86_3e51_6cd7;
        let vectors: Vec<Vec<f32>> = (0..16).map(|_| (0..dims).map(|_| rng(&mut seed)).collect()).collect();
        let codes: Vec<_> = vectors.iter().map(|v| centred_code(v, &space.code_center)).collect();
        // Reverse-order insertions and reused codes exercise row ordering and distance ties.
        for i in (0..64).rev() {
            let rid = VecRid(2 * i + 1);
            let code = codes[i as usize % codes.len()].clone();
            let flags = [hot, cold, staged][i as usize % 3];
            ix.add(rid, &code, flags);
            rows.insert(rid, (code, flags));
        }
        // Replace one vector, add a row between two existing ones, and change admission.
        for rid in [VecRid(15), VecRid(16)] {
            let code = codes[4].clone();
            ix.upsert(&CodeRow {
                rid,
                code: code.clone(),
                flags: hot,
            });
            rows.insert(rid, (code, hot));
        }
        ix.set_flags(VecRid(7), cold);
        rows.get_mut(&VecRid(7)).unwrap().1 = cold;
        ix.remove(VecRid(3));
        rows.remove(&VecRid(3));
        assert_eq!(ix.len(), rows.len() + 1, "the tombstone remains in the index");

        let short_query = &vectors[0][..dims / 2];
        for query in [short_query, &vectors[1], &space.code_center, &vec![1.0; dims]] {
            let query_code = centred_code(query, &space.code_center);
            let packed_bytes = dims.div_ceil(64) * 8;
            for deep in [false, true] {
                let admit = flag_admission(&filter, deep);
                let mut oracle: Vec<(u16, VecRid)> = rows
                    .iter()
                    .filter(|(_, (_, flags))| admits_flags(&filter, deep, *flags))
                    .map(|(&rid, (code, _))| {
                        let distance = (0..packed_bytes)
                            .map(|i| {
                                let a = code.get(i).copied().unwrap_or(0);
                                let b = query_code.get(i).copied().unwrap_or(0);
                                (a ^ b).count_ones() as u16
                            })
                            .sum();
                        (distance, rid)
                    })
                    .collect();
                oracle.sort_unstable();
                for k in (0..=rows.len() + 1).chain([usize::MAX]) {
                    let nearest = &oracle[..oracle.len().min(k)];
                    let ids: Vec<_> = nearest.iter().map(|&(_, rid)| rid).collect();
                    assert_eq!(
                        ix.candidates(query, k, &admit),
                        ids,
                        "distance order, dims={dims}, k={k}, deep={deep}"
                    );
                    let mut by_rid = nearest.to_vec();
                    by_rid.sort_unstable_by_key(|&(_, rid)| rid);
                    let actual = ix.shortlist(query, k, &admit);
                    assert_eq!(actual, by_rid, "row ID order and distances, dims={dims}, k={k}, deep={deep}");
                }
            }
        }
    }
}

#[test]
fn shortlist_of_many_blocks_matches_a_sort() {
    let (hot, staged) = (
        code_flags(Tier::Hot, Status::Active, false),
        code_flags(Tier::Hot, Status::Staged, false),
    );
    let admit = flag_admission(&MemoryFilter::current(0), false);
    let mut seed = 0x1b87_3593_cc9e_2d51;
    let query: Vec<f32> = (0..64).map(|_| rng(&mut seed)).collect();
    let space = test_space(64);
    let near = centred_code(&query, &space.code_center);
    // At random, and with the nearest rows first and last, so that blocks are passed over before and after others count.
    for order in 0..3 {
        let mut rows: Vec<(u32, Vec<u8>, u8)> = (0..3_000)
            .map(|i| {
                let code = centred_code(&(0..64).map(|_| rng(&mut seed)).collect::<Vec<_>>(), &space.code_center);
                let distance = code.iter().zip(&near).map(|(a, b)| (a ^ b).count_ones()).sum();
                (distance, code, if i % 5 == 0 { staged } else { hot })
            })
            .collect();
        match order {
            1 => rows.sort(),
            2 => rows.sort_by(|a, b| b.cmp(a)),
            _ => {}
        }
        let mut ix = CodeIndex::with_capacity(&space, rows.len());
        for (i, (_, code, flags)) in rows.iter().enumerate() {
            ix.add(VecRid(i as u64 + 1), code, *flags);
        }
        let mut sorted: Vec<_> = (1..)
            .zip(&rows)
            .filter(|(_, r)| r.2 == hot)
            .map(|(rid, r)| (r.0, VecRid(rid)))
            .collect();
        sorted.sort_unstable();
        for k in [1, 2, 63, 64, 65, 500, 2_399, 2_400, 2_401, 3_000] {
            let expected: Vec<_> = sorted.iter().take(k).map(|&(_, rid)| rid).collect();
            assert_eq!(ix.candidates(&query, k, &admit), expected, "order={order}, k={k}");
        }
    }
}
