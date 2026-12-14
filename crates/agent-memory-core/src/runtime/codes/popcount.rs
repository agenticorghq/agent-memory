//! Hamming distances of the resident code index (storage §10.3) with the hardware popcount
//! picked at run time: on x86-64 `is_x86_feature_detected!("popcnt")` selects a scan compiled
//! with `#[target_feature(enable = "popcnt")]`, else the scalar fallback (the default x86-64
//! target has no POPCNT: S-3's 28 ms scan at 1M was the software popcount, 8.5 ms with the
//! instruction); on aarch64 `count_ones` is the `cnt` instruction in the baseline.
//!
//! SPEC: plan §3 says "vector search uses no unsafe: ... a scalar popcount scan", while storage
//! §10.3 picks the instruction at run time. The owner allowed `unsafe` for this one documented
//! case: this module is the core's only `unsafe` (listed in `.github/unsafe.allow`); the plan §3
//! allow-list needs the row `agent-memory-core/src/runtime/codes/popcount.rs`: calling a
//! `#[target_feature(enable = "popcnt")]` function after detecting the feature.

/// Appends the Hamming distance between `q` and each code of `codes` (rows of `words` u64).
pub fn distances(codes: &[u64], words: usize, q: &[u64], out: &mut Vec<u16>) {
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("popcnt") {
            // SAFETY: `distances_popcnt` only enables the `popcnt` target feature, and the CPU was
            // just detected to support it; the function has no other precondition.
            unsafe { distances_popcnt(codes, words, q, out) };
            return;
        }
    }
    distances_scalar(codes, words, q, out);
}

#[inline(always)]
fn scan(codes: &[u64], words: usize, q: &[u64], out: &mut Vec<u16>) {
    if words == 0 {
        return;
    }
    if let (6, &[q0, q1, q2, q3, q4, q5]) = (words, q) {
        // A 384-bit code fits six words. Unroll the word loop and extend the
        // output once so there is no capacity check per distance.
        let start = out.len();
        out.resize(start + codes.len() / 6, 0);
        for (d, code) in out[start..].iter_mut().zip(codes.chunks_exact(6)) {
            *d = ((code[0] ^ q0).count_ones()
                + (code[1] ^ q1).count_ones()
                + (code[2] ^ q2).count_ones()
                + (code[3] ^ q3).count_ones()
                + (code[4] ^ q4).count_ones()
                + (code[5] ^ q5).count_ones()) as u16;
        }
        return;
    }
    out.reserve(codes.len() / words);
    for code in codes.chunks_exact(words) {
        let d: u32 = code.iter().zip(q).map(|(a, b)| (a ^ b).count_ones()).sum();
        out.push(d as u16);
    }
}

/// The portable scan (the compiler's popcount for the build's baseline target).
pub fn distances_scalar(codes: &[u64], words: usize, q: &[u64], out: &mut Vec<u16>) {
    scan(codes, words, q, out);
}

/// The scan with the POPCNT instruction.
///
/// # Safety
/// The CPU must support the `popcnt` target feature.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "popcnt")]
unsafe fn distances_popcnt(codes: &[u64], words: usize, q: &[u64], out: &mut Vec<u16>) {
    scan(codes, words, q, out);
}

/// Whether the run-time check selects the hardware path on this machine.
pub fn hardware() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::arch::is_x86_feature_detected!("popcnt")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        cfg!(target_arch = "aarch64")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distance_scans_match_a_bit_by_bit_oracle() {
        let mut s = 0x2545_f491_4f6c_dd1du64;
        let mut next = || {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            s
        };
        for words in [1, 2, 5, 6, 7, 16] {
            // Incomplete tail words are ignored, as is any extra query word.
            let codes: Vec<u64> = (0..words * 257 + words - 1).map(|_| next()).collect();
            let query: Vec<u64> = (0..=words).map(|_| next()).collect();
            for q in [&query[..words - 1], &query[..words], &query[..]] {
                let expected: Vec<u16> = std::iter::once(1234)
                    .chain(codes.chunks_exact(words).map(|code| {
                        code.iter()
                            .zip(q)
                            .map(|(&a, &b)| (0..64).filter(|i| (a >> i) & 1 != (b >> i) & 1).count() as u16)
                            .sum()
                    }))
                    .collect();
                let (mut hw, mut sw) = (vec![1234], vec![1234]);
                distances(&codes, words, q, &mut hw);
                distances_scalar(&codes, words, q, &mut sw);
                assert_eq!(hw, expected, "dispatched path, words={words}, query words={}", q.len());
                assert_eq!(sw, expected, "portable path, words={words}, query words={}", q.len());
            }
        }
        let mut d = Vec::new();
        distances(&[0; 6], 6, &[u64::MAX; 6], &mut d);
        assert_eq!(d, vec![384]);
        eprintln!("hardware popcount: {}", hardware());
    }
}
