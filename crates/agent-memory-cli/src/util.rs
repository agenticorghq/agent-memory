//! Small helpers: ids from the system's random source.

use ring::rand::{SecureRandom, SystemRandom};

const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// A 26-character ULID (48 bits of time, 80 random bits, Crockford base 32): the idempotency key
/// of a write and the id of a spool record, time-ordered so the spool replays oldest first.
pub fn ulid(now_ms: i64) -> String {
    let mut rand = [0u8; 10];
    // A failure of the OS source would be a defect we must not paper over with weak randomness.
    SystemRandom::new().fill(&mut rand).expect("the system random source");
    let low = rand.iter().fold(0u128, |acc, b| (acc << 8) | u128::from(*b));
    let v = (u128::from(now_ms.max(0) as u64 & 0xffff_ffff_ffff) << 80) | low;
    (0..26)
        .map(|i| char::from(CROCKFORD[((v >> (125 - 5 * i)) & 31) as usize]))
        .collect()
}

/// `n` random bytes.
pub fn random_hex(n: usize) -> String {
    let mut b = vec![0u8; n];
    SystemRandom::new().fill(&mut b).expect("the system random source");
    agent_memory_proto::proof::hex(&b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ulids_are_26_characters_and_time_ordered() {
        let a = ulid(1_000);
        let b = ulid(2_000);
        assert_eq!(a.len(), 26);
        assert!(a < b);
        assert!(a.bytes().all(|c| CROCKFORD.contains(&c)));
        assert_ne!(ulid(1_000), ulid(1_000));
    }
}
