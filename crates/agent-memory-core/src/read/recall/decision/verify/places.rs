//! Which memories the answer check reads.

use crate::storage::*;

/// The memories that the verifier reads, in the order of the ranking. A third of its `top` places are for those closest
/// to the question by meaning, the others for the best of the rest (AM-ADR-174): shared words and recent use count in the
/// ranking, too, and can put the one that answers just behind. Without `v_hits` these are the best `top`.
pub(in crate::read::recall::decision) fn candidates<'m>(ranked: &[&'m Memory], v_hits: &[(MemRid, f64)], top: usize) -> Vec<&'m Memory> {
    let closest = v_hits.iter().filter_map(|(rid, _)| ranked.iter().position(|m| m.rid == *rid));
    let read = places(ranked.len(), closest, top.clamp(2, 16));
    read.into_iter().map(|at| ranked[at]).collect()
}

/// `top` of the first `len` places, in order: the first third of `closest`, and the best of the others.
fn places(len: usize, closest: impl Iterator<Item = usize>, top: usize) -> Vec<usize> {
    let closest: Vec<usize> = closest.take(top / 3).collect();
    let others = (0..len).filter(|at| !closest.contains(at)).take(top - closest.len());
    let mut read: Vec<usize> = others.chain(closest.iter().copied()).collect();
    read.sort_unstable();
    read
}

#[cfg(test)]
mod tests {
    use super::places;

    fn read(len: usize, closest: &[usize], top: usize) -> Vec<usize> {
        places(len, closest.iter().copied(), top)
    }

    #[test]
    fn the_two_closest_are_read_and_the_best_of_the_others() {
        assert_eq!(read(24, &[0, 3, 9], 6), [0, 1, 2, 3, 4, 5], "both are among the best");
        assert_eq!(read(24, &[12, 9, 7], 6), [0, 1, 2, 3, 9, 12], "both are behind");
        assert_eq!(
            read(24, &[5, 10], 6),
            [0, 1, 2, 3, 5, 10],
            "the closest keeps its place when the second comes"
        );
        assert_eq!(read(24, &[10, 5], 6), [0, 1, 2, 3, 5, 10]);
    }

    #[test]
    fn no_more_is_read_than_there_are_places_or_memories() {
        assert_eq!(
            read(24, &[], 6),
            [0, 1, 2, 3, 4, 5],
            "the search by meaning found nothing or came late"
        );
        assert_eq!(read(3, &[2, 1], 6), [0, 1, 2]);
        assert!(read(0, &[], 6).is_empty());
        for (top, closest) in [(2, 0), (3, 1), (5, 1), (6, 2), (16, 5)] {
            let all = read(40, &[39, 38, 37, 36, 35, 34], top);
            assert_eq!((all.len(), all.iter().filter(|&&at| at > 20).count()), (top, closest), "{top}");
        }
    }
}
