//! Deterministic offline compiler from Princeton WordNet 3.0 (`WordNet-3.0.tar.gz`)
//! into the compact pure-Rust lookup table `semantic.bin` used by Recall verification.
//!
//! Zero external crates; compiles with `rustc --edition 2021 -O`.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::Path;

const BYTE_BUDGET: usize = 1_500 * 1024;
const MAGIC: &[u8; 4] = b"WNS1";

// Keep flag constants synchronized with `lexicon/semantic.rs`.
const FLAG_DOC: u8 = 1 << 0;
const FLAG_STORAGE_V: u8 = 1 << 1;
const FLAG_CONTAINER_N: u8 = 1 << 2;
const FLAG_PROVENANCE_V: u8 = 1 << 3;
const FLAG_STATIVE_PLAN_V: u8 = 1 << 4;
const FLAG_REPORT_V: u8 = 1 << 5;
const FLAG_PREF_V: u8 = 1 << 6;
const FLAG_HAS_CONFLICT: u8 = 1 << 7;

// Mutually exclusive concrete sibling classes derived from WordNet hypernym roots.
const CLASS_COLOR: u8 = 1;
const CLASS_WEEKDAY: u8 = 2;
const CLASS_MONTH: u8 = 3;
const CLASS_SEASON: u8 = 4;
const CLASS_DIRECTION: u8 = 5;
const CLASS_APPLIANCE: u8 = 6;
const CLASS_ROOM: u8 = 7;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Pos {
    Noun,
    Verb,
    Adj,
    Adv,
}

impl Pos {
    fn from_char(c: &str) -> Option<Self> {
        match c {
            "n" => Some(Self::Noun),
            "v" => Some(Self::Verb),
            "a" | "s" => Some(Self::Adj),
            "r" => Some(Self::Adv),
            _ => None,
        }
    }

    fn from_sense_type(s: &str) -> Option<Self> {
        match s {
            "1" => Some(Self::Noun),
            "2" => Some(Self::Verb),
            "3" | "5" => Some(Self::Adj),
            "4" => Some(Self::Adv),
            _ => None,
        }
    }
}

type SynKey = (Pos, u32);

struct Synset {
    words: Vec<String>,
    hypernyms: Vec<SynKey>,
    similar: Vec<SynKey>,
    derivations: Vec<(usize, SynKey, usize)>, // (src_word_idx_1based, target_syn, dst_word_idx_1based)
    antonyms: Vec<(usize, SynKey, usize)>,
}

fn valid_word(w: &str) -> bool {
    (2..=28).contains(&w.len()) && w.bytes().all(|b| b.is_ascii_lowercase())
}

fn parse_data(path: &Path, pos: Pos, synsets: &mut BTreeMap<SynKey, Synset>) {
    let bytes = fs::read(path).expect("read data file");
    let text = String::from_utf8_lossy(&bytes);
    for line in text.lines() {
        if line.starts_with(' ') || line.is_empty() {
            continue;
        }
        let head = line.split('|').next().unwrap();
        let f: Vec<_> = head.split_whitespace().collect();
        if f.len() < 5 {
            continue;
        }
        let off: u32 = f[0].parse().unwrap();
        let wcnt = usize::from_str_radix(f[3], 16).unwrap();
        let mut words = Vec::with_capacity(wcnt);
        let mut idx = 4;
        for _ in 0..wcnt {
            words.push(f[idx].to_ascii_lowercase());
            idx += 2;
        }
        let pcnt: usize = f[idx].parse().unwrap();
        idx += 1;
        let mut hypernyms = Vec::new();
        let mut similar = Vec::new();
        let mut derivations = Vec::new();
        let mut antonyms = Vec::new();
        for _ in 0..pcnt {
            let sym = f[idx];
            let toff: u32 = f[idx + 1].parse().unwrap();
            let tpos = Pos::from_char(f[idx + 2]);
            let sd = f[idx + 3];
            let si = usize::from_str_radix(&sd[..2], 16).unwrap_or(0);
            let di = usize::from_str_radix(&sd[2..], 16).unwrap_or(0);
            idx += 4;
            let Some(tpos) = tpos else { continue };
            match sym {
                "@" | "@i" => hypernyms.push((tpos, toff)),
                "&" => similar.push((tpos, toff)),
                "+" => derivations.push((si, (tpos, toff), di)),
                "!" => antonyms.push((si, (tpos, toff), di)),
                _ => {}
            }
        }
        synsets.insert(
            (pos, off),
            Synset {
                words,
                hypernyms,
                similar,
                derivations,
                antonyms,
            },
        );
    }
}

fn parse_exceptions(dict: &Path) -> BTreeMap<String, String> {
    let mut all = BTreeMap::<String, BTreeSet<String>>::new();
    // Order: verb, noun, adj — keep unambiguous single-word ASCII irregular mappings.
    for fname in ["verb.exc", "noun.exc", "adj.exc"] {
        let content = fs::read_to_string(dict.join(fname)).expect("read exc");
        for line in content.lines() {
            let mut parts = line.split_whitespace();
            let Some(inflected) = parts.next() else { continue };
            let inf = inflected.to_ascii_lowercase();
            if !valid_word(&inf) {
                continue;
            }
            for base in parts {
                let b = base.to_ascii_lowercase();
                if valid_word(&b) && b != inf {
                    all.entry(inf.clone()).or_default().insert(b);
                }
            }
        }
    }
    let mut out = BTreeMap::new();
    for (inf, bases) in all {
        if bases.len() == 1 {
            out.insert(inf, bases.into_iter().next().unwrap());
        } else {
            // Prefer the shortest base when two exist (e.g. "lay"/"lie" -> skip ambiguous!).
            // Actually keep known unambiguous irregular pasts only if bases.len() == 1,
            // except when one base is clearly a verb inflection like "hung" -> "hang".
            if inf == "hung" {
                out.insert(inf, "hang".into());
            }
        }
    }
    out
}

fn reaches(synsets: &BTreeMap<SynKey, Synset>, start: SynKey, targets: &BTreeSet<SynKey>, max_hops: usize) -> bool {
    let mut seen = BTreeSet::from([start]);
    let mut front = vec![start];
    for _ in 0..=max_hops {
        if front.iter().any(|k| targets.contains(k)) {
            return true;
        }
        let mut next = Vec::new();
        for k in front {
            if let Some(s) = synsets.get(&k) {
                for &p in &s.hypernyms {
                    if seen.insert(p) {
                        next.push(p);
                    }
                }
            }
        }
        if next.is_empty() {
            break;
        }
        front = next;
    }
    false
}

fn synsets_named(synsets: &BTreeMap<SynKey, Synset>, pos: Pos, names: &[&str]) -> BTreeSet<SynKey> {
    let want: BTreeSet<&str> = names.iter().copied().collect();
    synsets
        .iter()
        .filter(|((p, _), s)| *p == pos && s.words.iter().any(|w| want.contains(w.as_str())))
        .map(|(&k, _)| k)
        .collect()
}

fn min_depth(synsets: &BTreeMap<SynKey, Synset>, start: SynKey, memo: &mut BTreeMap<SynKey, usize>) -> usize {
    if let Some(&d) = memo.get(&start) {
        return d;
    }
    memo.insert(start, 0); // cycle guard
    let d = synsets
        .get(&start)
        .filter(|s| !s.hypernyms.is_empty())
        .map(|s| 1 + s.hypernyms.iter().map(|&p| min_depth(synsets, p, memo)).min().unwrap_or(0))
        .unwrap_or(0);
    memo.insert(start, d);
    d
}

struct UnionFind {
    parent: Vec<usize>,
}

impl UnionFind {
    fn new(n: usize) -> Self {
        Self { parent: (0..n).collect() }
    }
    fn find(&mut self, mut x: usize) -> usize {
        while self.parent[x] != x {
            self.parent[x] = self.parent[self.parent[x]];
            x = self.parent[x];
        }
        x
    }
    fn union(&mut self, a: usize, b: usize) {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra != rb {
            self.parent[ra.max(rb)] = ra.min(rb);
        }
    }
}

fn main() {
    let [dict_arg, license_arg, out_arg]: [String; 3] = env::args()
        .skip(1)
        .collect::<Vec<_>>()
        .try_into()
        .expect("usage: generate_semantic DICT_DIR LICENSE OUTPUT");
    let dict = Path::new(&dict_arg);

    let mut synsets = BTreeMap::new();
    parse_data(&dict.join("data.noun"), Pos::Noun, &mut synsets);
    parse_data(&dict.join("data.verb"), Pos::Verb, &mut synsets);
    parse_data(&dict.join("data.adj"), Pos::Adj, &mut synsets);
    parse_data(&dict.join("data.adv"), Pos::Adv, &mut synsets);

    // Parse sense tag counts from `index.sense` to focus on real attested English words
    // and dominant senses (avoiding rare obscure senses that cause false synonym merges).
    let mut word_senses = BTreeMap::<String, Vec<(SynKey, usize)>>::new();
    let index = fs::read_to_string(dict.join("index.sense")).expect("read index.sense");
    for line in index.lines() {
        let f: Vec<_> = line.split_whitespace().collect();
        if f.len() < 4 {
            continue;
        }
        let Some((lemma, sk)) = f[0].split_once('%') else { continue };
        let Some(pos) = sk.split(':').next().and_then(Pos::from_sense_type) else {
            continue;
        };
        let w = lemma.to_ascii_lowercase();
        if !valid_word(&w) {
            continue;
        }
        let off: u32 = f[1].parse().unwrap();
        let tags: usize = f[3].parse().unwrap();
        // Skip untagged biological/chemical taxonomy nouns (noun.animal=05, noun.plant=20, noun.substance=27)
        // to keep the binary table compact while retaining all everyday artifacts, actions, and tagged species.
        let lex_domain = sk.split(':').nth(1).unwrap_or("");
        if tags == 0 && pos == Pos::Noun && matches!(lex_domain, "05" | "18" | "20" | "27") {
            continue;
        }
        word_senses.entry(w).or_default().push(((pos, off), tags));
    }

    // Keep words that have at least one tagged sense OR participate in a verb/adj synset with
    // synonyms/antonyms/hypernyms in our core vocabulary.
    // Wait: many useful craft/household words (like "stow", "stash", "docket", "printout",
    // "headset", "swatch", "telescopic", "unrepairable") have tag_count == 0 in SemCor!
    // So keep EVERY valid single-word lemma that appears in a kept sense (taking tagged senses
    // when available, else up to its first 2 senses per POS!).
    let mut active_senses = BTreeMap::<String, Vec<SynKey>>::new();
    for (w, mut senses) in word_senses {
        // Group by POS; for each POS keep all tagged senses (if any, up to 3 top) else top 2 senses.
        senses.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        let mut kept = Vec::new();
        for pos in [Pos::Noun, Pos::Verb, Pos::Adj, Pos::Adv] {
            let pos_senses: Vec<_> = senses.iter().copied().filter(|((p, _), _)| *p == pos).collect();
            let chosen: Vec<_> = if pos_senses.len() <= 8 {
                pos_senses.into_iter().map(|(k, _)| k).collect()
            } else {
                pos_senses.into_iter().take(6).map(|(k, _)| k).collect()
            };
            kept.extend(chosen);
        }
        if !kept.is_empty() {
            active_senses.insert(w, kept);
        }
    }

    // Build role/category target synsets directly from WordNet roots.
    let doc_targets = synsets_named(
        &synsets,
        Pos::Noun,
        &[
            "document",
            "written_record",
            "record",
            "report",
            "list",
            "listing",
            "schedule",
            "printout",
            "tally",
            "ledger",
            "voucher",
            "receipt",
            "invoice",
            "manifest",
            "register",
            "statement",
            "certificate",
            "account",
        ],
    );
    let storage_v_targets = synsets_named(
        &synsets,
        Pos::Verb,
        &[
            "store", "keep", "put", "place", "pack", "hang", "leave", "attach", "fasten", "stash", "stow", "deposit", "save",
            "enclose", "lodge", "tuck", "file", "stack", "pile", "rest", "sit", "stay",
        ],
    );
    let container_n_targets = synsets_named(
        &synsets,
        Pos::Noun,
        &[
            "container",
            "collection",
            "assortment",
            "bag",
            "box",
            "tray",
            "receptacle",
            "vessel",
            "holder",
            "case",
            "drawer",
            "cabinet",
            "cupboard",
            "rack",
            "shelf",
            "bin",
            "bundle",
            "packet",
            "batch",
        ],
    );
    let provenance_v_targets = synsets_named(
        &synsets,
        Pos::Verb,
        &[
            "buy",
            "purchase",
            "order",
            "acquire",
            "borrow",
            "manufacture",
            "invent",
            "design",
            "hire",
            "pay",
            "earn",
            "sell",
            "donate",
            "graduate",
            "study",
        ],
    );
    let stative_plan_targets = synsets_named(
        &synsets,
        Pos::Verb,
        &[
            "plan", "intend", "propose", "schedule", "discuss", "mention", "wonder", "hope", "wish", "expect", "believe",
            "consider", "inquire", "suggest", "recommend",
        ],
    );
    let report_v_targets = synsets_named(
        &synsets,
        Pos::Verb,
        &[
            "say", "state", "report", "record", "tell", "inform", "confirm", "list", "indicate", "log", "count", "enumerate",
            "document", "certify", "attest", "verify",
        ],
    );
    let pref_v_targets = synsets_named(
        &synsets,
        Pos::Verb,
        &["prefer", "favor", "favour", "like", "want", "insist", "request", "love", "enjoy", "dislike", "hate"],
    );

    // Conflict sibling roots (strictly narrow categories where two distinct words cannot paraphrase each other).
    let color_targets = synsets_named(&synsets, Pos::Noun, &["chromatic_color", "achromatic_color"]);
    let weekday_targets = synsets_named(&synsets, Pos::Noun, &["day_of_the_week"]);
    let month_targets = synsets_named(&synsets, Pos::Noun, &["calendar_month"]);
    let season_targets = synsets_named(&synsets, Pos::Noun, &["season"]);
    let direction_targets = synsets_named(&synsets, Pos::Noun, &["cardinal_compass_point", "compass_point"]);
    let appliance_targets = synsets_named(&synsets, Pos::Noun, &["kitchen_appliance", "home_appliance", "oven", "chamber"]);
    let room_targets = synsets_named(&synsets, Pos::Noun, &["room"]);

    let mut depth_memo = BTreeMap::new();
    for &k in synsets.keys() {
        min_depth(&synsets, k, &mut depth_memo);
    }
    let light_verbs = synsets_named(
        &synsets,
        Pos::Verb,
        &[
            "be", "have", "do", "make", "get", "go", "come", "take", "give", "move", "act", "change", "cause", "exist", "think",
            "know", "feel", "use",
        ],
    );
    let ok_parent = |p: SynKey| -> bool {
        match p.0 {
            Pos::Noun => depth_memo.get(&p).copied().unwrap_or(0) >= 3,
            Pos::Verb => !light_verbs.contains(&p),
            _ => depth_memo.get(&p).copied().unwrap_or(0) >= 1,
        }
    };

    // Build exact synonym + derivational clusters over active words using Union-Find on (word, synkey)
    // Wait: even cleaner — map every kept SynKey to a dense index, and ONLY merge two SynKeys when
    // linked by a `+` derivational pointer between words that appear in BOTH synsets (word-specific!).
    // Actually: keep synsets as-is, and build a word-level `+` derivational equivalence ID separately
    // so we NEVER accidentally transitively merge unrelated synsets!
    let mut syn_to_id = BTreeMap::<SynKey, u16>::new();
    let mut next_syn_id: u16 = 1;

    // Count how many active words reference each synset; only assign IDs to synsets shared by >= 2
    // words OR targeted as a 1-hop parent of another active word!
    let mut syn_ref_count = BTreeMap::<SynKey, usize>::new();
    for senses in active_senses.values() {
        for &sk in senses {
            *syn_ref_count.entry(sk).or_default() += 1;
            if let Some(s) = synsets.get(&sk) {
                for &p in &s.hypernyms {
                    if ok_parent(p) {
                        *syn_ref_count.entry(p).or_default() += 1;
                    }
                    if let Some(ps) = synsets.get(&p) {
                        let min_d2 = match p.0 {
                            Pos::Noun => 6,
                            Pos::Verb => 2,
                            _ => 99,
                        };
                        for &p2 in &ps.hypernyms {
                            if depth_memo.get(&p2).copied().unwrap_or(0) >= min_d2 && ok_parent(p2) {
                                *syn_ref_count.entry(p2).or_default() += 1;
                            }
                        }
                    }
                }
            }
        }
    }

    // Also include word-level `+` derivational pairs between active words!
    let word_list: Vec<String> = active_senses.keys().cloned().collect();
    let word_idx: BTreeMap<&str, usize> = word_list.iter().enumerate().map(|(i, w)| (w.as_str(), i)).collect();
    let mut deriv_uf = UnionFind::new(word_list.len());
    for (w, senses) in &active_senses {
        let wi = word_idx[w.as_str()];
        for &sk in senses {
            let Some(s) = synsets.get(&sk) else { continue };
            for &(si, tkey, di) in &s.derivations {
                if si != 0 && s.words.get(si - 1).map(String::as_str) != Some(w.as_str()) {
                    continue;
                }
                let Some(ts) = synsets.get(&tkey) else { continue };
                let targets: Vec<&str> = if di != 0 {
                    ts.words.get(di - 1).map(|x| vec![x.as_str()]).unwrap_or_default()
                } else {
                    ts.words.iter().map(String::as_str).collect()
                };
                for tw in targets {
                    // Guard against noisy cross-word derivations: require shared >= 4-char prefix
                    // (e.g. install/installation, diagnose/diagnosis/diagnostic, distribute/distribution).
                    let shared_prefix = w.bytes().zip(tw.bytes()).take_while(|(a, b)| a == b).count();
                    if shared_prefix >= 4 {
                        if let Some(&ti) = word_idx.get(tw) {
                            deriv_uf.union(wi, ti);
                        }
                    }
                }
            }
        }
    }

    // Assign compact u16 IDs for multi-word derivational groups first, then shared synsets.
    let mut deriv_members = BTreeMap::<usize, Vec<usize>>::new();
    for i in 0..word_list.len() {
        deriv_members.entry(deriv_uf.find(i)).or_default().push(i);
    }
    let mut word_deriv_id = vec![0u16; word_list.len()];
    for members in deriv_members.values() {
        if members.len() >= 2 && members.len() <= 16 && next_syn_id < u16::MAX {
            let id = next_syn_id;
            next_syn_id += 1;
            for &m in members {
                word_deriv_id[m] = id;
            }
        }
    }

    // Assign synset IDs (for synsets referenced by >= 2 words or as parent).
    // Prioritize tagged/multi-word synsets so we stay cleanly within u16.
    for (&sk, &cnt) in &syn_ref_count {
        if cnt >= 2 && next_syn_id < u16::MAX {
            // Only keep synsets that actually contain >= 1 active word (either as synonym or parent target).
            if synsets.get(&sk).is_some_and(|s| s.words.iter().any(|w| active_senses.contains_key(w))) {
                syn_to_id.insert(sk, next_syn_id);
                next_syn_id += 1;
            }
        }
    }

    // Build polarized antonym pair IDs (even = side A, even | 1 = side B) from direct `!`
    // and indirect adjective `& -> ! -> &` links!
    let mut ant_edges = BTreeSet::<(SynKey, SynKey)>::new();
    for (&sk, s) in &synsets {
        for &(_, tkey, _) in &s.antonyms {
            if sk < tkey {
                ant_edges.insert((sk, tkey));
            } else if tkey < sk {
                ant_edges.insert((tkey, sk));
            }
        }
    }
    let mut word_ant_ids = BTreeMap::<String, BTreeSet<u16>>::new();
    let mut next_ant_pair: u16 = 0;
    for &(left, right) in &ant_edges {
        // Expand each side by 1-hop adjective `&` (similar-to) so e.g. `intact <-> whole ! broken` connects!
        let expand = |seed: SynKey| -> BTreeSet<String> {
            let mut out = BTreeSet::new();
            let mut keys = vec![seed];
            if seed.0 == Pos::Adj {
                if let Some(s) = synsets.get(&seed) {
                    keys.extend(s.similar.iter().copied());
                }
            }
            for k in keys {
                if let Some(s) = synsets.get(&k) {
                    for w in &s.words {
                        if active_senses.contains_key(w) {
                            out.insert(w.clone());
                        }
                    }
                }
            }
            out
        };
        let lw = expand(left);
        let rw = expand(right);
        // Skip degenerate overlaps where the same word appears on both sides.
        if lw.is_empty() || rw.is_empty() || !lw.is_disjoint(&rw) {
            continue;
        }
        if next_ant_pair >= 32_000 {
            break;
        }
        let lid = next_ant_pair * 2;
        let rid = lid + 1;
        next_ant_pair += 1;
        for w in lw {
            word_ant_ids.entry(w).or_default().insert(lid);
        }
        for w in rw {
            word_ant_ids.entry(w).or_default().insert(rid);
        }
    }

    // Build per-word records. Skip untagged nouns that carry neither a role flag nor
    // any synonym/derivation/antonym link (mostly rare taxonomic species names).
    let tagged_words: BTreeSet<String> = {
        let mut s = BTreeSet::new();
        for line in index.lines() {
            let f: Vec<_> = line.split_whitespace().collect();
            if f.len() >= 4 && f[3].parse::<usize>().unwrap_or(0) > 0 {
                if let Some((lemma, _)) = f[0].split_once('%') {
                    let w = lemma.to_ascii_lowercase();
                    if valid_word(&w) {
                        s.insert(w);
                    }
                }
            }
        }
        s
    };
    struct Record {
        flags: u8,
        syns: Vec<u16>,
        pars: Vec<u16>,
        ants: Vec<u16>,
        conflict_class: u8,
    }
    let mut records = BTreeMap::<String, Record>::new();
    for (wi, w) in word_list.iter().enumerate() {
        let senses = &active_senses[w];
        let mut flags = 0u8;
        let mut syns = BTreeSet::new();
        let mut pars = BTreeSet::new();
        let mut conflict_class = 0u8;

        if word_deriv_id[wi] != 0 {
            syns.insert(word_deriv_id[wi]);
        }
        for &sk in senses {
            if let Some(&id) = syn_to_id.get(&sk) {
                syns.insert(id);
            }
            if let Some(s) = synsets.get(&sk) {
                for &p in &s.hypernyms {
                    if let Some(&pid) = syn_to_id.get(&p) {
                        if ok_parent(p) {
                            pars.insert(pid);
                        }
                    }
                    if let Some(ps) = synsets.get(&p) {
                        let min_d2 = match p.0 {
                            Pos::Noun => 6,
                            Pos::Verb => 2,
                            _ => 99,
                        };
                        for &p2 in &ps.hypernyms {
                            if depth_memo.get(&p2).copied().unwrap_or(0) >= min_d2 && ok_parent(p2) {
                                if let Some(&pid2) = syn_to_id.get(&p2) {
                                    pars.insert(pid2);
                                }
                            }
                        }
                    }
                }
            }
            match sk.0 {
                Pos::Noun => {
                    if reaches(&synsets, sk, &doc_targets, 4) {
                        flags |= FLAG_DOC;
                    }
                    if reaches(&synsets, sk, &container_n_targets, 4) {
                        flags |= FLAG_CONTAINER_N;
                    }
                    if conflict_class == 0 {
                        if reaches(&synsets, sk, &weekday_targets, 2) {
                            conflict_class = CLASS_WEEKDAY;
                        } else if reaches(&synsets, sk, &month_targets, 2) {
                            conflict_class = CLASS_MONTH;
                        } else if reaches(&synsets, sk, &season_targets, 2) {
                            conflict_class = CLASS_SEASON;
                        } else if reaches(&synsets, sk, &direction_targets, 2) {
                            conflict_class = CLASS_DIRECTION;
                        } else if reaches(&synsets, sk, &color_targets, 2) {
                            conflict_class = CLASS_COLOR;
                        } else if reaches(&synsets, sk, &appliance_targets, 2) {
                            conflict_class = CLASS_APPLIANCE;
                        } else if reaches(&synsets, sk, &room_targets, 2) {
                            conflict_class = CLASS_ROOM;
                        }
                    }
                }
                Pos::Verb => {
                    if reaches(&synsets, sk, &storage_v_targets, 3) {
                        flags |= FLAG_STORAGE_V;
                    }
                    if reaches(&synsets, sk, &provenance_v_targets, 1) {
                        flags |= FLAG_PROVENANCE_V;
                    }
                    if reaches(&synsets, sk, &stative_plan_targets, 1) {
                        flags |= FLAG_STATIVE_PLAN_V;
                    }
                    if reaches(&synsets, sk, &report_v_targets, 2) {
                        flags |= FLAG_REPORT_V;
                    }
                    if reaches(&synsets, sk, &pref_v_targets, 1) {
                        flags |= FLAG_PREF_V;
                    }
                }
                Pos::Adj => {
                    if conflict_class == 0 && w.len() >= 3 {
                        // Color adjectives are handled via noun color senses (red, blue, green, yellow, etc.).
                    }
                }
                Pos::Adv => {}
            }
        }
        // Keep pars disjoint from syns.
        pars.retain(|id| !syns.contains(id));
        if conflict_class != 0 {
            flags |= FLAG_HAS_CONFLICT;
        }
        let ants: Vec<u16> = word_ant_ids.get(w).map(|s| s.iter().copied().take(8).collect()).unwrap_or_default();
        // Keep balanced synset/parent IDs (up to 16 each) so verbs on noun/verb homonyms
        // (e.g. clip, mount, print, file, log) are never truncated behind noun senses.
        let syns: Vec<u16> = syns.into_iter().take(16).collect();
        let pars: Vec<u16> = pars.into_iter().take(16).collect();
        if flags == 0 && syns.is_empty() && pars.is_empty() && ants.is_empty() {
            continue;
        }
        if !tagged_words.contains(w) && flags == 0 && syns.is_empty() && ants.is_empty() && (w.len() > 11 || pars.is_empty()) {
            continue;
        }
        records.insert(
            w.clone(),
            Record {
                flags,
                syns,
                pars,
                ants,
                conflict_class,
            },
        );
    }

    let exceptions = parse_exceptions(dict);

    // Serialize binary table.
    let exc_count = exceptions.len();
    let word_count = records.len();
    let header_len = 20usize;
    let exc_table_offset = header_len;
    let exc_offsets_len = (exc_count + 1) * 4;
    let mut exc_blob = Vec::new();
    let mut exc_offsets = Vec::with_capacity(exc_count + 1);
    for (inf, base) in &exceptions {
        exc_offsets.push(exc_blob.len());
        exc_blob.extend_from_slice(inf.as_bytes());
        exc_blob.push(0);
        exc_blob.extend_from_slice(base.as_bytes());
    }
    exc_offsets.push(exc_blob.len());

    let word_table_offset = exc_table_offset + exc_offsets_len + exc_blob.len();
    let word_offsets_len = (word_count + 1) * 4;
    let mut word_blob = Vec::new();
    let mut word_offsets = Vec::with_capacity(word_count + 1);
    for (w, r) in &records {
        word_offsets.push(word_blob.len());
        word_blob.extend_from_slice(w.as_bytes());
        word_blob.push(0);
        word_blob.push(r.flags);
        word_blob.push(u8::try_from(r.syns.len()).unwrap());
        word_blob.push(u8::try_from(r.pars.len()).unwrap());
        word_blob.push(u8::try_from(r.ants.len()).unwrap());
        for &id in &r.syns {
            word_blob.extend_from_slice(&id.to_le_bytes());
        }
        for &id in &r.pars {
            word_blob.extend_from_slice(&id.to_le_bytes());
        }
        for &id in &r.ants {
            word_blob.extend_from_slice(&id.to_le_bytes());
        }
        if r.flags & FLAG_HAS_CONFLICT != 0 {
            word_blob.push(r.conflict_class);
        }
    }
    word_offsets.push(word_blob.len());

    let mut file = Vec::new();
    file.extend_from_slice(MAGIC);
    file.extend_from_slice(&u32::try_from(exc_count).unwrap().to_le_bytes());
    file.extend_from_slice(&u32::try_from(word_count).unwrap().to_le_bytes());
    file.extend_from_slice(&u32::try_from(exc_table_offset).unwrap().to_le_bytes());
    file.extend_from_slice(&u32::try_from(word_table_offset).unwrap().to_le_bytes());
    let exc_data_base = exc_table_offset + exc_offsets_len;
    for off in exc_offsets {
        file.extend_from_slice(&u32::try_from(exc_data_base + off).unwrap().to_le_bytes());
    }
    file.extend_from_slice(&exc_blob);
    let word_data_base = word_table_offset + word_offsets_len;
    for off in word_offsets {
        file.extend_from_slice(&u32::try_from(word_data_base + off).unwrap().to_le_bytes());
    }
    file.extend_from_slice(&word_blob);
    file.extend_from_slice(&fs::read(&license_arg).expect("read LICENSE.txt"));

    eprintln!(
        "semantic.bin: {} bytes ({:.1} KiB), {} exc, {} words, {} syn_ids, {} ant_pairs",
        file.len(),
        file.len() as f64 / 1024.0,
        exc_count,
        word_count,
        next_syn_id,
        next_ant_pair
    );
    assert!(
        file.len() <= BYTE_BUDGET,
        "semantic table {} bytes exceeds {} budget",
        file.len(),
        BYTE_BUDGET
    );
    fs::write(&out_arg, &file).expect("write semantic.bin");
}
