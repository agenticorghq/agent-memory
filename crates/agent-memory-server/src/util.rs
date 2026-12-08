//! Small helpers: random bytes from the system's source, base64url, time-ordered ids.

use ring::rand::{SecureRandom, SystemRandom};

/// `N` random bytes from the operating system's CSPRNG.
pub fn random<const N: usize>() -> [u8; N] {
    let mut out = [0u8; N];
    // The OS source does not fail on a working system; a failure would be a defect we must not
    // paper over with weak randomness.
    SystemRandom::new().fill(&mut out).expect("the system random source");
    out
}

const URL_SAFE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// Base64url without padding.
pub fn base64url(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().fold(0u32, |acc, b| (acc << 8) | u32::from(*b)) << (8 * (3 - chunk.len()));
        for i in 0..=chunk.len() {
            out.push(char::from(URL_SAFE[((n >> (18 - 6 * i)) & 63) as usize]));
        }
    }
    out
}

const CROCKFORD: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";

/// A 26-character lower-case Crockford id: 48 bits of time then 80 random bits (a ULID).
pub fn ulid(now_ms: i64) -> String {
    let rand: [u8; 10] = random();
    // Time in the high 48 bits, the ten random bytes in the low 80.
    let mut low = 0u128;
    for b in rand {
        low = (low << 8) | u128::from(b);
    }
    let v = (u128::from(now_ms.max(0) as u64 & 0xffff_ffff_ffff) << 80) | low;
    (0..26)
        .map(|i| char::from(CROCKFORD[((v >> (125 - 5 * i)) & 31) as usize]))
        .collect()
}

/// `<prefix>_<ulid>`.
pub fn new_id(prefix: &str, now_ms: i64) -> String {
    format!("{prefix}_{}", ulid(now_ms))
}

/// The user-code alphabet: no vowels, no look-alike characters (access §6.3).
const CODE_ALPHABET: &[u8] = b"BCDFGHJKMNPQRSTVWXZ23456789";

/// `WDJB-MJHT`: eight characters from the alphabet without vowels or look-alikes.
pub fn user_code() -> String {
    let mut out = String::with_capacity(9);
    let mut bytes: [u8; 8] = random();
    // Rejection sampling keeps the distribution uniform over the 27 characters.
    let limit = 256 - (256 % CODE_ALPHABET.len());
    let mut i = 0;
    while out.len() < 9 {
        if out.len() == 4 {
            out.push('-');
            continue;
        }
        if i == bytes.len() {
            bytes = random();
            i = 0;
        }
        let b = usize::from(bytes[i]);
        i += 1;
        if b < limit {
            out.push(char::from(CODE_ALPHABET[b % CODE_ALPHABET.len()]));
        }
    }
    out
}

/// Normalises a typed user code: upper case, no dash or spaces.
pub fn normalize_code(code: &str) -> String {
    code.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64url_matches_the_documented_token_length() {
        assert_eq!(base64url(&[0u8; 32]).len(), 43);
        assert_eq!(
            base64url(&(0u8..32).collect::<Vec<_>>()),
            "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8"
        );
        assert_eq!(base64url(b"f"), "Zg");
        assert_eq!(base64url(b"fo"), "Zm8");
        assert_eq!(base64url(b"foo"), "Zm9v");
        assert_eq!(base64url(&[0xfb, 0xff]), "-_8");
    }

    #[test]
    fn ids_and_codes_have_their_shapes() {
        let id = ulid(1_772_355_600_000);
        assert_eq!(id.len(), 26);
        assert!(id.bytes().all(|b| CROCKFORD.contains(&b)));
        assert!(ulid(1) < ulid(1_772_355_600_000), "time-ordered");
        let code = user_code();
        assert_eq!(code.len(), 9);
        assert_eq!(&code[4..5], "-");
        assert!(code.bytes().filter(|b| *b != b'-').all(|b| CODE_ALPHABET.contains(&b)), "{code}");
        assert_eq!(normalize_code("wdjb-mjht"), "WDJBMJHT");
    }
}
