//! The lexical tokenizer of the core (storage §10.3 rule 6): a port of SQLite FTS5's
//! `porter unicode61 remove_diacritics 2` (`fts5_tokenize.c` and `fts5_unicode2.c`, public
//! domain), so the core scores frequent terms with exactly the terms FTS5 indexes, and the memory
//! backend's BM25 agrees with the SQLite backend's. A parity test against FTS5's own tokenization
//! runs in `agent-memory-store-sqlite/tests/fts_parity.rs` on a committed word list.
//!
//! `unicode61` with the default categories `L* N* Co`: runs of token characters, folded to lower
//! case with diacritics removed (the "complex" removal of option 2); combining marks inside a
//! token are dropped. `porter` then stems each token of 3 to 64 bytes (Porter's 1980 algorithm as
//! FTS5 implements it, on bytes).

use super::fts_tables::{DIA, DIA_CHAR, FOLD, FOLD_OFF, UNICODE_BLOCK, UNICODE_DATA, UNICODE_MAP};

/// One token: its indexed form and the byte range of the input it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FtsToken {
    pub text: String,
    pub start: usize,
    pub end: usize,
}

/// `sqlite3Fts5UnicodeCategory`: the general category index (0-31) of a code point.
fn category(c: u32) -> usize {
    if c >= 1 << 20 {
        return 0;
    }
    let (mut lo, mut hi) = (
        usize::from(UNICODE_BLOCK[(c >> 16) as usize]),
        usize::from(UNICODE_BLOCK[1 + (c >> 16) as usize]),
    );
    let key = (c & 0xFFFF) as u16;
    let mut res: Option<usize> = None;
    while hi > lo {
        let t = (hi + lo) / 2;
        if key >= UNICODE_MAP[t] {
            res = Some(t);
            lo = t + 1;
        } else {
            hi = t;
        }
    }
    let Some(r) = res else { return 0 };
    if u32::from(key) >= u32::from(UNICODE_MAP[r]) + u32::from(UNICODE_DATA[r] >> 5) {
        return 0;
    }
    let ret = usize::from(UNICODE_DATA[r] & 0x1F);
    if ret != 30 {
        return ret;
    }
    if (key - UNICODE_MAP[r]) & 1 != 0 {
        5
    } else {
        9
    }
}

/// The token categories of `L* N* Co` (`sqlite3Fts5UnicodeCatParse`; index 0 is always set).
const fn token_categories() -> [bool; 32] {
    let mut a = [false; 32];
    let on = [0usize, 5, 6, 7, 8, 9, 30, 13, 14, 15, 31];
    let mut i = 0;
    while i < on.len() {
        a[on[i]] = true;
        i += 1;
    }
    a
}

const TOKEN_CATEGORY: [bool; 32] = token_categories();

/// `sqlite3Fts5UnicodeAscii`: which ASCII bytes are token characters.
fn ascii_token_chars() -> [bool; 128] {
    let mut out = [false; 128];
    let (mut i, mut t) = (0usize, 0usize);
    while i < 128 {
        let tok = TOKEN_CATEGORY[usize::from(UNICODE_DATA[t] & 0x1F)];
        let n = usize::from(UNICODE_DATA[t] >> 5) + i;
        while i < 128 && i < n {
            out[i] = tok;
            i += 1;
        }
        t += 1;
    }
    out[0] = false;
    out
}

fn is_alnum(c: u32) -> bool {
    TOKEN_CATEGORY[category(c)]
}

/// `sqlite3Fts5UnicodeIsdiacritic`.
fn is_diacritic(c: u32) -> bool {
    const MASK0: u32 = 0x0802_9FDF;
    const MASK1: u32 = 0x0003_61F8;
    if !(768..=817).contains(&c) {
        return false;
    }
    if c < 768 + 32 {
        MASK0 & (1 << (c - 768)) != 0
    } else {
        MASK1 & (1 << (c - 768 - 32)) != 0
    }
}

/// `fts5_remove_diacritic`.
fn remove_diacritic(c: u32, complex: bool) -> u32 {
    let key = (c << 3) | 7;
    let (mut res, mut lo, mut hi) = (0usize, 0i64, DIA.len() as i64 - 1);
    while hi >= lo {
        let t = ((hi + lo) / 2) as usize;
        if key >= u32::from(DIA[t]) {
            res = t;
            lo = t as i64 + 1;
        } else {
            hi = t as i64 - 1;
        }
    }
    let ch = DIA_CHAR[res];
    if !complex && ch & 0x80 != 0 {
        return c;
    }
    let base = u32::from(DIA[res]);
    if c > (base >> 3) + (base & 7) {
        c
    } else {
        u32::from(ch & 0x7F)
    }
}

/// `sqlite3Fts5UnicodeFold` with diacritic removal `remove` (0, 1 or 2).
fn fold(c: u32, remove: u8) -> u32 {
    if c < 128 {
        return if (u32::from(b'A')..=u32::from(b'Z')).contains(&c) {
            c + 32
        } else {
            c
        };
    }
    if c < 65536 {
        let (mut lo, mut hi, mut res) = (0i64, FOLD.len() as i64 - 1, 0usize);
        while hi >= lo {
            let t = ((hi + lo) / 2) as usize;
            if c >= u32::from(FOLD[t].0) {
                res = t;
                lo = t as i64 + 1;
            } else {
                hi = t as i64 - 1;
            }
        }
        let (code, flags, range) = (u32::from(FOLD[res].0), u32::from(FOLD[res].1), u32::from(FOLD[res].2));
        let mut ret = c;
        if c < code + range && (1 & flags & (code ^ c)) == 0 {
            ret = (c + u32::from(FOLD_OFF[(flags >> 1) as usize])) & 0xFFFF;
        }
        if remove != 0 {
            ret = remove_diacritic(ret, remove == 2);
        }
        return ret;
    }
    if (66560..66600).contains(&c) {
        return c + 40;
    }
    c
}

/// `FTS5_READ_UTF8` on a valid string: U+FFFE and U+FFFF read as U+FFFD.
fn read_char(c: char) -> u32 {
    let v = c as u32;
    if v & 0xFFFF_FFFE == 0xFFFE {
        0xFFFD
    } else {
        v
    }
}

/// `unicode61 remove_diacritics 2` without stemming: the folded tokens and their byte ranges.
pub fn unicode61(text: &str) -> Vec<FtsToken> {
    let ascii = ascii_token_chars();
    let mut out = Vec::new();
    let mut chars = text.char_indices().peekable();
    loop {
        // Skip separators up to the first token character.
        let start = loop {
            let Some(&(i, c)) = chars.peek() else { return out };
            let tok = if c.is_ascii() { ascii[c as usize] } else { is_alnum(read_char(c)) };
            if tok {
                break i;
            }
            chars.next();
        };
        let mut word: Vec<u32> = Vec::new();
        let mut end = start;
        while let Some(&(i, c)) = chars.peek() {
            if c.is_ascii() {
                if !ascii[c as usize] {
                    break;
                }
                word.push(u32::from(c.to_ascii_lowercase()));
            } else {
                let v = read_char(c);
                if !(is_alnum(v) || is_diacritic(v)) {
                    // FTS5 consumes the separator here; the skip loop would drop it anyway.
                    chars.next();
                    break;
                }
                let f = fold(v, 2);
                if f != 0 {
                    word.push(f);
                }
            }
            chars.next();
            end = i + c.len_utf8();
        }
        let s: String = word.into_iter().filter_map(char::from_u32).collect();
        out.push(FtsToken { text: s, start, end });
    }
}

/// `porter` over `unicode61 remove_diacritics 2`: the terms FTS5 indexes for `text`.
pub fn tokenize(text: &str) -> Vec<FtsToken> {
    let mut v = unicode61(text);
    for t in &mut v {
        t.text = stem(&t.text);
    }
    v
}

/// The indexed terms of `text`, in order.
pub fn terms(text: &str) -> Vec<String> {
    tokenize(text).into_iter().map(|t| t.text).collect()
}

/// Porter-stems one `unicode61` token as FTS5 does (tokens outside 3..=64 bytes pass through).
pub fn stem(token: &str) -> String {
    let b = token.as_bytes();
    if b.len() > 64 || b.len() < 3 {
        return token.to_string();
    }
    let mut buf = b.to_vec();
    porter(&mut buf);
    String::from_utf8(buf).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

fn is_vowel(c: u8, y_is_vowel: bool) -> bool {
    matches!(c, b'a' | b'e' | b'i' | b'o' | b'u') || (y_is_vowel && c == b'y')
}

/// `fts5PorterGobbleVC`: the length of the leading `[C]VC` run, or 0.
fn gobble_vc(z: &[u8], prev_cons: bool) -> usize {
    let mut cons = prev_cons;
    let mut i = 0;
    while i < z.len() {
        cons = !is_vowel(z[i], cons);
        if !cons {
            break;
        }
        i += 1;
    }
    i += 1;
    while i < z.len() {
        cons = !is_vowel(z[i], cons);
        if cons {
            return i + 1;
        }
        i += 1;
    }
    0
}

fn m_gt0(z: &[u8]) -> bool {
    gobble_vc(z, false) != 0
}

fn m_gt1(z: &[u8]) -> bool {
    let n = gobble_vc(z, false);
    n != 0 && gobble_vc(&z[n..], true) != 0
}

fn m_eq1(z: &[u8]) -> bool {
    let n = gobble_vc(z, false);
    n != 0 && gobble_vc(&z[n..], true) == 0
}

/// `*o`: the stem ends consonant-vowel-consonant, the last not `w`, `x` or `y`.
fn ostar(z: &[u8]) -> bool {
    let Some(&last) = z.last() else { return false };
    if matches!(last, b'w' | b'x' | b'y') {
        return false;
    }
    let (mut mask, mut cons) = (0u8, false);
    for &c in z {
        cons = !is_vowel(c, cons);
        mask = ((mask << 1) + u8::from(cons)) & 7;
    }
    mask == 5
}

fn m_gt1_s_or_t(z: &[u8]) -> bool {
    matches!(z.last(), Some(b's' | b't')) && m_gt1(z)
}

/// `*v*`: the stem contains a vowel.
fn has_vowel(z: &[u8]) -> bool {
    z.iter().enumerate().any(|(i, &c)| is_vowel(c, i > 0))
}

type Cond = fn(&[u8]) -> bool;

/// One step of rules tried in order: the first whose suffix matches (with the stem longer than
/// nothing) stops the step; its output replaces the suffix when its condition holds.
fn apply_step(buf: &mut Vec<u8>, rules: &[(&[u8], Cond, &[u8])]) -> Option<bool> {
    let n = buf.len();
    for (suffix, cond, output) in rules {
        if n > suffix.len() && buf.ends_with(suffix) {
            let stem = n - suffix.len();
            if cond(&buf[..stem]) {
                buf.truncate(stem);
                buf.extend_from_slice(output);
                return Some(true);
            }
            return Some(false);
        }
    }
    None
}

const STEP2: &[(&[u8], Cond, &[u8])] = &[
    (b"ational", m_gt0, b"ate"),
    (b"tional", m_gt0, b"tion"),
    (b"enci", m_gt0, b"ence"),
    (b"anci", m_gt0, b"ance"),
    (b"izer", m_gt0, b"ize"),
    (b"logi", m_gt0, b"log"),
    (b"bli", m_gt0, b"ble"),
    (b"alli", m_gt0, b"al"),
    (b"entli", m_gt0, b"ent"),
    (b"eli", m_gt0, b"e"),
    (b"ousli", m_gt0, b"ous"),
    (b"ization", m_gt0, b"ize"),
    (b"ation", m_gt0, b"ate"),
    (b"ator", m_gt0, b"ate"),
    (b"alism", m_gt0, b"al"),
    (b"iveness", m_gt0, b"ive"),
    (b"fulness", m_gt0, b"ful"),
    (b"ousness", m_gt0, b"ous"),
    (b"aliti", m_gt0, b"al"),
    (b"iviti", m_gt0, b"ive"),
    (b"biliti", m_gt0, b"ble"),
];

const STEP3: &[(&[u8], Cond, &[u8])] = &[
    (b"ical", m_gt0, b"ic"),
    (b"ness", m_gt0, b""),
    (b"icate", m_gt0, b"ic"),
    (b"iciti", m_gt0, b"ic"),
    (b"ful", m_gt0, b""),
    (b"ative", m_gt0, b""),
    (b"alize", m_gt0, b"al"),
];

const STEP4: &[(&[u8], Cond, &[u8])] = &[
    (b"al", m_gt1, b""),
    (b"ance", m_gt1, b""),
    (b"ence", m_gt1, b""),
    (b"er", m_gt1, b""),
    (b"ic", m_gt1, b""),
    (b"able", m_gt1, b""),
    (b"ible", m_gt1, b""),
    (b"ant", m_gt1, b""),
    (b"ement", m_gt1, b""),
    (b"ment", m_gt1, b""),
    (b"ent", m_gt1, b""),
    (b"ion", m_gt1_s_or_t, b""),
    (b"ou", m_gt1, b""),
    (b"ism", m_gt1, b""),
    (b"ate", m_gt1, b""),
    (b"iti", m_gt1, b""),
    (b"ous", m_gt1, b""),
    (b"ive", m_gt1, b""),
    (b"ize", m_gt1, b""),
];

/// Step 1b: `eed` → `ee` (m > 0); `ed`, `ing` removed when the stem has a vowel (then true).
fn step1b(buf: &mut Vec<u8>) -> bool {
    let n = buf.len();
    if n > 3 && buf.ends_with(b"eed") {
        if m_gt0(&buf[..n - 3]) {
            buf.truncate(n - 1);
        }
        return false;
    }
    for suffix in [&b"ed"[..], &b"ing"[..]] {
        if n > suffix.len() && buf.ends_with(suffix) {
            if has_vowel(&buf[..n - suffix.len()]) {
                buf.truncate(n - suffix.len());
                return true;
            }
            return false;
        }
    }
    false
}

/// The Porter steps on a token of 3 to 64 bytes (`fts5PorterCb`).
fn porter(buf: &mut Vec<u8>) {
    // Step 1a.
    let n = buf.len();
    if buf[n - 1] == b's' {
        if buf[n - 2] == b'e' {
            if (n > 4 && buf[n - 4] == b's' && buf[n - 3] == b's') || (n > 3 && buf[n - 3] == b'i') {
                buf.truncate(n - 2);
            } else {
                buf.truncate(n - 1);
            }
        } else if buf[n - 2] != b's' {
            buf.truncate(n - 1);
        }
    }
    // Step 1b.
    if step1b(buf) {
        let step1b2: &[(&[u8], Cond, &[u8])] = &[(b"at", |_| true, b"ate"), (b"bl", |_| true, b"ble"), (b"iz", |_| true, b"ize")];
        if apply_step(buf, step1b2) != Some(true) {
            let n = buf.len();
            let c = buf[n - 1];
            if !is_vowel(c, false) && c != b'l' && c != b's' && c != b'z' && n >= 2 && c == buf[n - 2] {
                buf.truncate(n - 1);
            } else if m_eq1(buf) && ostar(buf) {
                buf.push(b'e');
            }
        }
    }
    // Step 1c.
    let n = buf.len();
    if buf[n - 1] == b'y' && has_vowel(&buf[..n - 1]) {
        buf[n - 1] = b'i';
    }
    // Steps 2 to 4.
    apply_step(buf, STEP2);
    apply_step(buf, STEP3);
    apply_step(buf, STEP4);
    // Step 5a.
    let n = buf.len();
    if buf[n - 1] == b'e' && (m_gt1(&buf[..n - 1]) || (m_eq1(&buf[..n - 1]) && !ostar(&buf[..n - 1]))) {
        buf.truncate(n - 1);
    }
    // Step 5b.
    let n = buf.len();
    if n > 1 && buf[n - 1] == b'l' && buf[n - 2] == b'l' && m_gt1(&buf[..n - 1]) {
        buf.truncate(n - 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn porter_examples() {
        let cases = [
            ("caresses", "caress"),
            ("ponies", "poni"),
            ("cats", "cat"),
            ("feed", "feed"),
            ("agreed", "agre"),
            ("plastered", "plaster"),
            ("motoring", "motor"),
            ("sing", "sing"),
            ("conflated", "conflat"),
            ("hopping", "hop"),
            ("filing", "file"),
            ("happy", "happi"),
            ("relational", "relat"),
            ("generalization", "gener"),
            ("running", "run"),
            ("services", "servic"),
            ("deploys", "deploi"),
            ("as", "as"),
        ];
        for (w, s) in cases {
            assert_eq!(stem(w), s, "{w}");
        }
    }

    #[test]
    fn unicode61_splits_folds_and_offsets() {
        let t = unicode61("Auth_Service signs JWTs; Élan ÜBER-naïve 2.1");
        let words: Vec<&str> = t.iter().map(|x| x.text.as_str()).collect();
        assert_eq!(words, ["auth", "service", "signs", "jwts", "elan", "uber", "naive", "2", "1"]);
        assert_eq!((t[0].start, t[0].end), (0, 4));
        assert_eq!(&"Auth_Service signs"[t[2].start..t[2].end], "signs");
        assert_eq!(terms("Running services"), ["run", "servic"]);
    }
}
