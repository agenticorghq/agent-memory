//! General English lexical-semantic lookup compiled from Princeton WordNet 3.0.
//!
//! Pure-Rust, zero-dependency, O(log N) binary search over `semantic.bin`
//! (regenerated via `tools/m19/wordnet/generate_semantic.rs`). Works identically
//! whether vector embeddings are enabled or disabled.

use std::borrow::Cow;
use std::cmp::Ordering;

static SEMANTIC: &[u8] = include_bytes!("semantic.bin");

const FLAG_DOC: u8 = 1 << 0;
const FLAG_STORAGE_V: u8 = 1 << 1;
const FLAG_CONTAINER_N: u8 = 1 << 2;
#[allow(dead_code)]
const FLAG_PROVENANCE_V: u8 = 1 << 3;
const FLAG_STATIVE_PLAN_V: u8 = 1 << 4;
#[allow(dead_code)]
const FLAG_REPORT_V: u8 = 1 << 5;
const FLAG_PREF_V: u8 = 1 << 6;
const FLAG_HAS_CONFLICT: u8 = 1 << 7;

#[inline(never)]
fn semantic_bytes() -> &'static [u8] {
    std::hint::black_box(SEMANTIC)
}

#[inline(never)]
fn read_u32(offset: usize) -> usize {
    let data = semantic_bytes();
    u32::from_le_bytes(data[offset..offset + 4].try_into().expect("semantic table u32")) as usize
}

fn exc_count() -> usize {
    read_u32(4)
}

fn word_count() -> usize {
    read_u32(8)
}

fn exc_table_offset() -> usize {
    read_u32(12)
}

fn word_table_offset() -> usize {
    read_u32(16)
}

#[inline(never)]
fn lookup_exc(word: &str) -> Option<&'static str> {
    let data = semantic_bytes();
    let mut low = 0;
    let mut high = exc_count();
    let table = exc_table_offset();
    while low < high {
        let mid = low + (high - low) / 2;
        let start = read_u32(table + mid * 4);
        let end = read_u32(table + (mid + 1) * 4);
        let rec = &data[start..end];
        let sep = rec.iter().position(|&b| b == 0)?;
        match rec[..sep].cmp(word.as_bytes()) {
            Ordering::Less => low = mid + 1,
            Ordering::Greater => high = mid,
            Ordering::Equal => return std::str::from_utf8(&rec[sep + 1..]).ok(),
        }
    }
    None
}

struct Entry<'a> {
    flags: u8,
    syns: &'a [u8],
    pars: &'a [u8],
    ants: &'a [u8],
    conflict_class: u8,
}

#[inline(never)]
fn exact(word: &str) -> Option<Entry<'static>> {
    if word.len() < 2 || word.len() > 28 || !word.bytes().all(|b| b.is_ascii_lowercase()) {
        return None;
    }
    let data = semantic_bytes();
    let mut low = 0;
    let mut high = word_count();
    let table = word_table_offset();
    while low < high {
        let mid = low + (high - low) / 2;
        let start = read_u32(table + mid * 4);
        let end = read_u32(table + (mid + 1) * 4);
        let rec = &data[start..end];
        let sep = rec.iter().position(|&b| b == 0)?;
        match rec[..sep].cmp(word.as_bytes()) {
            Ordering::Less => low = mid + 1,
            Ordering::Greater => high = mid,
            Ordering::Equal => {
                let flags = rec[sep + 1];
                let ns = usize::from(rec[sep + 2]);
                let np = usize::from(rec[sep + 3]);
                let na = usize::from(rec[sep + 4]);
                let s0 = sep + 5;
                let s1 = s0 + ns * 2;
                let p1 = s1 + np * 2;
                let a1 = p1 + na * 2;
                let conflict_class = if flags & FLAG_HAS_CONFLICT != 0 { rec[a1] } else { 0 };
                return Some(Entry {
                    flags,
                    syns: &rec[s0..s1],
                    pars: &rec[s1..p1],
                    ants: &rec[p1..a1],
                    conflict_class,
                });
            }
        }
    }
    None
}

fn ids(encoded: &[u8]) -> impl Iterator<Item = u16> + '_ {
    encoded.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]]))
}

fn intersects(a: &[u8], b: &[u8]) -> bool {
    ids(a).any(|x| ids(b).any(|y| x == y))
}

fn normalize_ascii(word: &str) -> Cow<'_, str> {
    if word.bytes().all(|b| b.is_ascii_lowercase()) {
        Cow::Borrowed(word)
    } else {
        Cow::Owned(word.to_ascii_lowercase())
    }
}

/// Resolve an English surface word to its WordNet base lemma via the irregular
/// exception table (`verb.exc`, `noun.exc`, `adj.exc`) and attested regular
/// inflection stripping.
pub(in crate::read::recall) fn lemma(word: &str) -> Cow<'_, str> {
    let lower = normalize_ascii(word);
    let w = lower.as_ref();
    if let Some(base) = lookup_exc(w) {
        return Cow::Borrowed(base);
    }
    if exact(w).is_some() {
        return lower;
    }
    if let Some(base) = regular_lemma(w) {
        return Cow::Owned(base);
    }
    lower
}

fn regular_lemma(w: &str) -> Option<String> {
    if w.len() < 4 || !w.bytes().all(|b| b.is_ascii_lowercase()) {
        return None;
    }
    // Plural / 3rd-person singular / past / progressive / comparative endings.
    if let Some(stem) = w.strip_suffix("ies").or_else(|| w.strip_suffix("ied")) {
        if stem.len() >= 2 {
            let cand = format!("{stem}y");
            if exact(&cand).is_some() {
                return Some(cand);
            }
        }
    }
    if let Some(stem) = w.strip_suffix("ing") {
        if stem.len() >= 3 {
            if exact(stem).is_some() {
                return Some(stem.to_owned());
            }
            let with_e = format!("{stem}e");
            if exact(&with_e).is_some() {
                return Some(with_e);
            }
            let b = stem.as_bytes();
            if b.len() >= 4 && b[b.len() - 1] == b[b.len() - 2] {
                let dedup = &stem[..stem.len() - 1];
                if exact(dedup).is_some() {
                    return Some(dedup.to_owned());
                }
            }
        }
    }
    if let Some(stem) = w.strip_suffix("ed") {
        if stem.len() >= 3 {
            if exact(stem).is_some() {
                return Some(stem.to_owned());
            }
            let with_e = format!("{stem}e");
            if exact(&with_e).is_some() {
                return Some(with_e);
            }
            let b = stem.as_bytes();
            if b.len() >= 4 && b[b.len() - 1] == b[b.len() - 2] {
                let dedup = &stem[..stem.len() - 1];
                if exact(dedup).is_some() {
                    return Some(dedup.to_owned());
                }
            }
        }
    }
    if let Some(stem) = w.strip_suffix("es") {
        if stem.len() >= 2 {
            if exact(stem).is_some() {
                return Some(stem.to_owned());
            }
            let with_e = format!("{stem}e");
            if exact(&with_e).is_some() {
                return Some(with_e);
            }
        }
    }
    if let Some(stem) = w.strip_suffix('s').filter(|s| !s.ends_with('s') && s.len() >= 2) {
        if exact(stem).is_some() {
            return Some(stem.to_owned());
        }
    }
    None
}

fn entry_candidates(word: &str) -> [Option<Entry<'static>>; 3] {
    let lower = normalize_ascii(word);
    let w = lower.as_ref();
    let first = exact(w);
    let second = lookup_exc(w).filter(|&b| b != w).and_then(exact);
    let third = regular_lemma(w).filter(|b| b != w).and_then(|b| exact(&b));
    [first, second, third]
}

fn has_flag(word: &str, flag: u8) -> bool {
    entry_candidates(word).into_iter().flatten().any(|e| e.flags & flag != 0)
}

fn has_flag_or_compound(word: &str, flag: u8) -> bool {
    if has_flag(word, flag) {
        return true;
    }
    let lower = normalize_ascii(word);
    let w = lower.as_ref();
    if w.len() >= 6 && w.bytes().all(|b| b.is_ascii_lowercase()) && exact(w).is_none() {
        for split in 3..=w.len() - 3 {
            let (head, tail) = w.split_at(split);
            if exact(head).is_some() && has_flag(tail, flag) {
                return true;
            }
        }
    }
    false
}

pub(in crate::read::recall) fn is_document(word: &str) -> bool {
    has_flag_or_compound(word, FLAG_DOC)
}

pub(in crate::read::recall) fn is_storage_verb(word: &str) -> bool {
    has_flag(word, FLAG_STORAGE_V)
}

pub(in crate::read::recall) fn is_container_noun(word: &str) -> bool {
    has_flag_or_compound(word, FLAG_CONTAINER_N)
}

#[allow(dead_code)]
pub(in crate::read::recall) fn is_provenance_verb(word: &str) -> bool {
    has_flag(word, FLAG_PROVENANCE_V)
}

pub(in crate::read::recall) fn is_stative_or_plan_verb(word: &str) -> bool {
    has_flag(word, FLAG_STATIVE_PLAN_V)
}

#[allow(dead_code)]
pub(in crate::read::recall) fn is_report_verb(word: &str) -> bool {
    has_flag(word, FLAG_REPORT_V)
}

pub(in crate::read::recall) fn is_preference_verb(word: &str) -> bool {
    has_flag(word, FLAG_PREF_V)
}

fn strip_neg_prefix(w: &str) -> Option<&str> {
    for prefix in ["non", "un", "in", "im", "dis"] {
        if let Some(rest) = w.strip_prefix(prefix).filter(|r| r.len() >= 4) {
            return Some(rest);
        }
    }
    None
}

fn same_root(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let shared = a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count();
    shared >= 5 && shared * 3 >= a.len().min(b.len()) * 2
}

/// True when two words are lexical opposites via WordNet direct (`!`) or
/// indirect (`& -> ! -> &`) antonyms, or productive English negative prefixes
/// (`un-`, `in-`, `im-`, `non-`, `dis-`, e.g. `repaired` / `unrepairable`).
pub(in crate::read::recall) fn opposite(a: &str, b: &str) -> bool {
    let la = lemma(a);
    let lb = lemma(b);
    let (xa, xb) = (la.as_ref(), lb.as_ref());
    if xa == xb {
        return false;
    }
    if strip_neg_prefix(xa).is_some_and(|base| same_root(base, xb)) || strip_neg_prefix(xb).is_some_and(|base| same_root(base, xa)) {
        return true;
    }
    let ea_list = entry_candidates(a);
    let eb_list = entry_candidates(b);
    for ea in ea_list.iter().flatten() {
        for eb in eb_list.iter().flatten() {
            if ids(ea.ants).any(|id| ids(eb.ants).any(|other| (id ^ 1) == other)) {
                return true;
            }
        }
    }
    false
}

/// True when two distinct concrete words belong to the same mutually exclusive
/// category (e.g. weekdays, months, colors, directions, kitchen appliances)
/// without being synonyms. Blocks unsafe paraphrase merges like `proofer` / `oven`.
pub(in crate::read::recall) fn siblings_conflict(a: &str, b: &str) -> bool {
    let la = lemma(a);
    let lb = lemma(b);
    if la == lb {
        return false;
    }
    if opposite(a, b) {
        return true;
    }
    let ea_list = entry_candidates(a);
    let eb_list = entry_candidates(b);
    for ea in ea_list.iter().flatten() {
        for eb in eb_list.iter().flatten() {
            if ea.conflict_class != 0 && ea.conflict_class == eb.conflict_class && !intersects(ea.syns, eb.syns) {
                return true;
            }
        }
    }
    false
}

/// True when two English words are synonyms, derivationally linked (`+`), or
/// connected by a direct 1-2 hop specific hypernym/troponym edge in WordNet 3.0,
/// while rejecting antonyms and mutually exclusive sibling categories.
pub(in crate::read::recall) fn related(a: &str, b: &str) -> bool {
    let la = lemma(a);
    let lb = lemma(b);
    if la == lb {
        return true;
    }
    if opposite(a, b) || siblings_conflict(a, b) {
        return false;
    }
    let ea_list = entry_candidates(a);
    let eb_list = entry_candidates(b);
    for ea in ea_list.iter().flatten() {
        for eb in eb_list.iter().flatten() {
            if intersects(ea.syns, eb.syns) || intersects(ea.pars, eb.syns) || intersects(eb.pars, ea.syns) {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ships_magic_and_wordnet_license() {
        assert_eq!(&SEMANTIC[..4], b"WNS1");
        let wc = word_count();
        let end = read_u32(word_table_offset() + wc * 4);
        assert_eq!(&SEMANTIC[end..], include_bytes!("LICENSE.txt"));
        assert!(SEMANTIC.len() <= 1_500 * 1024);
    }

    #[test]
    fn resolves_irregular_and_regular_lemmas() {
        for (surface, expected) in [
            ("hung", "hang"),
            ("slid", "slide"),
            ("kept", "keep"),
            ("left", "leave"),
            ("built", "build"),
            ("wrote", "write"),
            ("geese", "goose"),
            ("stows", "stow"),
            ("stashed", "stash"),
            ("headphones", "headphone"),
            ("photographs", "photograph"),
        ] {
            assert_eq!(lemma(surface).as_ref(), expected, "{surface}");
        }
    }

    #[test]
    fn recognizes_general_synonyms_derivations_documents_and_antonyms() {
        for (a, b) in [
            ("spare", "extra"),
            ("mending", "repair"),
            ("stitching", "sewing"),
            ("photographs", "prints"),
            ("headset", "headphones"),
            ("install", "installation"),
            ("distribute", "distribution"),
            ("accept", "acceptance"),
            ("diagnose", "diagnostics"),
            ("clipped", "attached"),
            ("label", "mark"),
        ] {
            assert!(related(a, b), "expected related({a:?}, {b:?})");
        }
        for c in ["assortment", "collection", "drawer", "lunchbox", "tin", "cabinet", "shelf"] {
            assert!(is_container_noun(c), "expected container noun: {c}");
        }
        for v in ["stows", "stashed", "stores", "hangs", "tucks", "stacks", "clips", "keeps"] {
            assert!(is_storage_verb(v), "expected storage verb: {v}");
        }
        for v in ["bought", "purchased", "ordered", "borrowed", "hired"] {
            assert!(is_provenance_verb(v), "expected provenance verb: {v}");
        }
        for v in ["logged", "stated", "confirmed", "recorded", "reported", "listed"] {
            assert!(is_report_verb(v), "expected report verb: {v}");
        }
        for v in ["prefers", "likes", "wants", "insists", "favors"] {
            assert!(is_preference_verb(v), "expected preference verb: {v}");
        }
        for v in ["planned", "intended", "discussed", "proposed", "scheduled"] {
            assert!(is_stative_or_plan_verb(v), "expected stative/plan verb: {v}");
        }
        for doc in ["docket", "printout", "tally", "report", "record", "receipt", "ledger", "invoice"] {
            assert!(is_document(doc), "expected document: {doc}");
        }
        for (a, b) in [
            ("intact", "broken"),
            ("repaired", "unrepairable"),
            ("open", "closed"),
            ("visible", "invisible"),
            ("on", "off"),
            ("pass", "fail"),
            ("present", "absent"),
        ] {
            assert!(opposite(a, b), "expected opposite({a:?}, {b:?})");
        }
    }

    #[test]
    fn rejects_unrelated_and_conflicting_siblings() {
        for (a, b) in [
            ("proofer", "oven"),
            ("red", "blue"),
            ("monday", "thursday"),
            ("saturday", "sunday"),
            ("north", "south"),
            ("battery", "charger"),
        ] {
            assert!(!related(a, b), "must NOT be related({a:?}, {b:?})");
        }
        for (a, b) in [("red", "blue"), ("monday", "thursday"), ("saturday", "sunday"), ("north", "south")] {
            assert!(siblings_conflict(a, b), "expected sibling conflict({a:?}, {b:?})");
        }
    }
}
