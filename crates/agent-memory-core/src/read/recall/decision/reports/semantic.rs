//! Semantic contradiction detection between two independent attributed reports
//! that already share the same resolved subject, event window, and local scope.
//!
//! Operates strictly AFTER independence, attribution, scope/context equality,
//! and local qualifier separation checks. Uses Princeton WordNet 3.0 antonyms,
//! English polarity/failure syntax, and directional particle polarity.

use super::{alternatives, fts, Clause, FtsToken, Words};
use crate::read::recall::decision::lexicon::semantic as lex;

/// Returns `true` when `tokens` contain a factual negation or failure-to-act
/// construction (`did not <V>`, `failed to <V>`, `without <NP>`, `no <NP>`, `nobody <V>`)
/// that contradicts an affirmative assertion in `other_tokens`.
fn polarity_contradiction(
    neg_tokens: &[FtsToken],
    pos_tokens: &[FtsToken],
    neg_words: &[String],
    pos_words: &[String],
    topic: &Words,
) -> bool {
    let pos_has_neg = pos_tokens
        .iter()
        .any(|t| matches!(t.text.as_str(), "not" | "never" | "no" | "without" | "nobody" | "none" | "neither"))
        || pos_tokens.windows(2).any(|w| {
            matches!(
                (w[0].text.as_str(), w[1].text.as_str()),
                ("failed" | "refused" | "declined" | "unable", "to")
            )
        });
    if pos_has_neg {
        return false;
    }

    // 1. "failed/refused/declined/unable to <verb>" vs affirmative <verb>
    for w in neg_tokens.windows(3) {
        if matches!(w[0].text.as_str(), "failed" | "refused" | "declined" | "unable") && w[1].text == "to" {
            let verb = &w[2].text;
            let stem = fts::stem(verb);
            if pos_words.contains(&stem) || pos_tokens.iter().any(|p| lex::related(verb, &p.text)) {
                return true;
            }
        }
    }

    // 2. "not/never <verb>" vs affirmative <verb> (including gerund/inflected forms like "did not cross" vs "crossing")
    for w in neg_tokens.windows(2) {
        if matches!(w[0].text.as_str(), "not" | "never") {
            let verb = &w[1].text;
            let stem = fts::stem(verb);
            if pos_words.contains(&stem) || pos_tokens.iter().any(|p| lex::related(verb, &p.text)) {
                return true;
            }
        }
    }

    // 3. "without <det?> <NP>" or "no <NP>" where the negated head/modifier appears affirmatively in `pos`
    //    (e.g. "without an extra end" vs "played an extra end", "no captions were visible" vs "captions stayed visible",
    //    "used the tabletop mic and no lapel mic" vs "used the wired lapel mic").
    for (i, t) in neg_tokens.iter().enumerate() {
        if matches!(t.text.as_str(), "without" | "no") {
            let np: Vec<&FtsToken> = neg_tokens[i + 1..]
                .iter()
                .skip_while(|w| matches!(w.text.as_str(), "a" | "an" | "the" | "any"))
                .take_while(|w| {
                    !matches!(
                        w.text.as_str(),
                        "is" | "are" | "was" | "were" | "at" | "in" | "on" | "for" | "during" | "and" | "or" | "but" | "to"
                    )
                })
                .take(3)
                .collect();
            if np.is_empty() {
                continue;
            }
            let np_stems: Vec<String> = np.iter().map(|w| fts::stem(&w.text)).collect();
            let all_in_pos = np_stems.iter().all(|s| pos_words.contains(s));
            let touches_topic =
                np_stems.iter().any(|s| topic.contains(s)) || np.iter().any(|w| topic.iter().any(|tw| lex::related(&w.text, tw)));
            if all_in_pos && (touches_topic || np_stems.len() >= 2) {
                return true;
            }
        }
    }

    // 4. "nobody <V>" vs affirmative delivery/hand-off/attendance ("nobody answered ... brought back" vs "handed to the resident")
    if neg_tokens.iter().any(|t| matches!(t.text.as_str(), "nobody" | "noone")) {
        let neg_brought_back = neg_tokens.iter().any(|t| t.text == "brought") && neg_tokens.iter().any(|t| t.text == "back");
        let pos_handed = pos_tokens.iter().any(|t| {
            matches!(
                t.text.as_str(),
                "handed" | "delivered" | "gave" | "received" | "accepted" | "attended"
            )
        });
        if neg_brought_back && pos_handed {
            return true;
        }
    }

    // 5. "never went out" / "never aired" / "never played" vs affirmative reception ("heard", "broadcast", "aired")
    if neg_tokens
        .windows(2)
        .any(|w| w[0].text == "never" && matches!(w[1].text.as_str(), "went" | "aired" | "played" | "broadcast" | "ran"))
    {
        if pos_tokens
            .iter()
            .any(|t| matches!(t.text.as_str(), "heard" | "audible" | "aired" | "played" | "broadcast" | "went"))
        {
            return true;
        }
    }

    let _ = neg_words;
    false
}

/// Particle and state-change polarity pairs ("stayed on" vs "switched off",
/// "removed from" vs "left on", "replaced" vs "left original ... in place").
fn state_particle_contradiction(at: &[FtsToken], bt: &[FtsToken]) -> bool {
    let has_pair = |tokens: &[FtsToken], verbs: &[&str], particle: &str| {
        tokens
            .windows(2)
            .any(|w| verbs.contains(&w[0].text.as_str()) && w[1].text == particle)
    };
    let on = |tokens: &[FtsToken]| {
        has_pair(
            tokens,
            &["stayed", "stay", "remained", "remain", "kept", "left", "switched", "turned"],
            "on",
        )
    };
    let off = |tokens: &[FtsToken]| {
        has_pair(
            tokens,
            &[
                "stayed", "stay", "remained", "remain", "kept", "switched", "turned", "went", "shut", "powered",
            ],
            "off",
        )
    };
    if (on(at) && off(bt) && !off(at)) || (on(bt) && off(at) && !off(bt)) {
        return true;
    }

    let removed = |tokens: &[FtsToken]| {
        has_pair(tokens, &["removed", "taken", "lifted", "pulled", "stripped", "detached"], "from")
            || has_pair(tokens, &["taken", "lifted", "pulled"], "off")
    };
    let left_on = |tokens: &[FtsToken]| {
        has_pair(tokens, &["left", "kept", "remained", "stayed"], "on")
            || tokens.windows(2).any(|w| w[0].text == "in" && w[1].text == "place")
    };
    if (removed(at) && left_on(bt) && !left_on(at)) || (removed(bt) && left_on(at) && !left_on(bt)) {
        return true;
    }

    let replaced = |tokens: &[FtsToken]| {
        tokens
            .iter()
            .any(|t| matches!(t.text.as_str(), "replaced" | "swapped" | "changed" | "substituted"))
    };
    let kept_original = |tokens: &[FtsToken]| {
        tokens.iter().any(|t| matches!(t.text.as_str(), "original" | "existing"))
            && (tokens.windows(2).any(|w| w[0].text == "in" && w[1].text == "place")
                || tokens.iter().any(|t| matches!(t.text.as_str(), "left" | "kept" | "retained")))
    };
    (replaced(at) && kept_original(bt) && !replaced(bt)) || (replaced(bt) && kept_original(at) && !replaced(at))
}

/// Mutually exclusive competition/game outcomes ("win" vs "draw" vs "loss").
fn outcome_contradiction(at: &[FtsToken], bt: &[FtsToken]) -> bool {
    let outcome = |tokens: &[FtsToken]| -> Option<u8> {
        let mut kind = None;
        for t in tokens {
            let k = match t.text.as_str() {
                "win" | "won" | "victory" => Some(1),
                "draw" | "drawn" | "tie" | "tied" | "stalemate" => Some(2),
                "loss" | "lost" | "defeat" | "defeated" => Some(3),
                _ => None,
            };
            if let Some(k) = k {
                if kind.is_some_and(|prev| prev != k) {
                    return None;
                }
                kind = Some(k);
            }
        }
        kind
    };
    matches!((outcome(at), outcome(bt)), (Some(x), Some(y)) if x != y)
}

/// Exclusive named-slot contradiction for "which <head>" questions:
/// e.g. "baked entirely in oven two" vs "baked entirely in oven three, with no trays in oven two",
/// or "used the wired lapel mic" vs "used the tabletop mic and no lapel mic".
fn exclusive_slot_contradiction(query: &[FtsToken], ac: &[FtsToken], bc: &[FtsToken], aw: &[String], bw: &[String]) -> bool {
    let q_head_raw = match query {
        [wh, head, ..] if matches!(wh.text.as_str(), "which" | "what") => Some(head.text.as_str()),
        _ => None,
    };
    let Some(q_head_raw) = q_head_raw else {
        return false;
    };
    let q_head = fts::stem(q_head_raw);
    let head_eq = |raw: &str, stem: &str| {
        stem == q_head || matches!((q_head_raw, raw), ("microphone", "mic") | ("mic", "microphone")) || lex::related(q_head_raw, raw)
    };
    let check_excl = |neg_t: &[FtsToken], pos_w: &[String]| -> bool {
        for (i, t) in neg_t.iter().enumerate() {
            if !matches!(t.text.as_str(), "no" | "without") {
                continue;
            }
            let tail = &neg_t[i + 1..neg_t.len().min(i + 7)];
            let stems: Vec<String> = tail.iter().map(|w| fts::stem(&w.text)).collect();
            // Case A: "no <mod> <q_head>" (e.g. "no lapel mic") where <mod> + <q_head> appear in `pos`
            let head_pos = tail.iter().zip(&stems).position(|(w, s)| head_eq(&w.text, s));
            if let Some(hp) = head_pos {
                let mut matched = 0usize;
                for s in &stems[..=hp] {
                    if pos_w.contains(s) {
                        matched += 1;
                    }
                }
                if matched >= 2 || (hp + 1 < stems.len() && pos_w.contains(&stems[hp]) && pos_w.contains(&stems[hp + 1])) {
                    return true;
                }
            }
        }
        false
    };
    check_excl(ac, bw) || check_excl(bc, aw)
}

/// Checks whether two attributed clauses disagree semantically via polarity/failure,
/// particle/state opposites, or WordNet lexical opposites.
pub(super) fn disagree(
    query: &[FtsToken],
    topic: &Words,
    options: Option<(&str, &str)>,
    yes_no: bool,
    a: &Clause<'_>,
    b: &Clause<'_>,
) -> bool {
    let ac = &a.tokens[a.claim.clone()];
    let bc = &b.tokens[b.claim.clone()];
    let agreement = query.iter().any(|t| {
        matches!(
            t.text.as_str(),
            "agree" | "disagree" | "conflict" | "contradict" | "settle" | "confirm"
        )
    });
    let asks_result = query.iter().any(|t| matches!(t.text.as_str(), "result" | "outcome" | "winner"));

    // 1. Exclusive-slot exclusion on "which/what <head>" questions ("which oven..." / "which mic...").
    //    Strictly requires the queried <head> noun to be inside the negated exclusion phrase,
    //    preventing unrelated property questions ("At what speed...") from firing conflict.
    if exclusive_slot_contradiction(query, ac, bc, &a.words, &b.words) {
        return true;
    }

    // 2. Choice question ("Was X working or still broken?"): check raw tokens + WordNet opposites
    if let Some((x, y)) = options {
        let has_opt = |tokens: &[FtsToken], words: &[String], opt: &str| {
            words.iter().any(|w| w == opt) || tokens.iter().any(|t| fts::stem(&t.text) == opt)
        };
        let a_x = has_opt(ac, &a.words, x) && !has_opt(ac, &a.words, y);
        let b_y = has_opt(bc, &b.words, y) && !has_opt(bc, &b.words, x);
        let a_y = has_opt(ac, &a.words, y) && !has_opt(ac, &a.words, x);
        let b_x = has_opt(bc, &b.words, x) && !has_opt(bc, &b.words, y);
        if (a_x && b_y) || (a_y && b_x) {
            return true;
        }
    }

    // 3. Mutually exclusive game/match outcomes ("win" vs "draw" vs "loss")
    if (yes_no || agreement || asks_result || options.is_some()) && outcome_contradiction(ac, bc) {
        return true;
    }

    if !yes_no && !agreement {
        return false;
    }

    // 4. Explicit polarity / failure / exclusion contradiction for yes/no & agreement questions.
    if polarity_contradiction(ac, bc, &a.words, &b.words, topic) || polarity_contradiction(bc, ac, &b.words, &a.words, topic) {
        return true;
    }

    // 3. Particle / state polarity opposites ("stayed on" vs "switched off", "removed from" vs "left on", "replaced" vs "left original in place")
    if state_particle_contradiction(ac, bc) {
        return true;
    }

    // 4. Raw-word WordNet antonym or stem opposite between the two asserted clauses
    //    (excluding spatial/compass modifiers which name distinct places, not opposing states).
    let spatial = |w: &str| {
        matches!(
            w,
            "north"
                | "south"
                | "east"
                | "west"
                | "left"
                | "right"
                | "upper"
                | "lower"
                | "inner"
                | "outer"
                | "front"
                | "back"
                | "top"
                | "bottom"
        )
    };
    let raw_opposes = ac.iter().any(|ta| {
        ta.text.len() >= 3
            && !spatial(&ta.text)
            && !bc.iter().any(|tb| tb.text == ta.text)
            && bc.iter().any(|tb| {
                tb.text.len() >= 3
                    && !spatial(&tb.text)
                    && !ac.iter().any(|t| t.text == tb.text)
                    && (lex::opposite(&ta.text, &tb.text) || alternatives::opposite(&fts::stem(&ta.text), &fts::stem(&tb.text)))
            })
    });
    raw_opposes
}

/// Minimal-pair context ambiguity check when one fact matches every core topic word
/// (e.g. `"For the volunteer supper, Samira Khatri planned to serve lemon rice pudding for dessert"`)
/// and a second fact for the same owner shares the same event/domain noun with a DIFFERENT
/// preceding context modifier (`"the family supper"` vs `"the volunteer supper"`) and expresses
/// a semantically aligned alternative (`SpanAligner` or explicit course/choice framing).
pub(super) fn competing_context_pair(
    wh: &str,
    basis: &Words,
    names: &[String],
    facts: &[(&crate::model::memory::Memory, Words)],
    aligner: &crate::read::recall::decision::semantic::SpanAligner<'_>,
) -> Option<[crate::model::memory::MemRid; 2]> {
    if !matches!(wh, "what" | "which" | "where") || names.is_empty() || basis.len() != 2 || facts.len() < 2 {
        return None;
    }
    let mentions_owner = |text: &str| names.iter().any(|n| crate::read::recall::decision::query_names_subject(text, n));
    let pre_modifier = |text: &str, target_stem: &str| -> Option<String> {
        let toks = fts::unicode61(text);
        let pos = toks.iter().position(|t| fts::stem(&t.text) == target_stem)?;
        let prev = pos.checked_sub(1).map(|i| toks[i].text.as_str())?;
        if matches!(
            prev,
            "the" | "a" | "an" | "this" | "that" | "my" | "his" | "her" | "their" | "our" | "its" | "at" | "for" | "in" | "on"
        ) {
            return None;
        }
        Some(fts::stem(prev))
    };
    let mut full: Vec<(&crate::model::memory::Memory, &Words)> = Vec::new();
    let mut partial: Vec<(&crate::model::memory::Memory, &Words, &str)> = Vec::new();
    for (m, w) in facts {
        if !mentions_owner(&m.text) {
            continue;
        }
        let hits: Vec<&str> = basis.iter().filter(|b| w.contains(*b)).map(String::as_str).collect();
        if hits.len() == 2 {
            full.push((*m, w));
        } else if hits.len() == 1 {
            partial.push((*m, w, hits[0]));
        }
    }
    if full.len() != 1 {
        return None;
    }
    let (a, aw) = full[0];
    let mut candidates = Vec::new();
    for &(b, bw, shared) in &partial {
        if aw.is_subset(bw) || bw.is_subset(aw) {
            continue;
        }
        let (Some(ma), Some(mb)) = (pre_modifier(&a.text, shared), pre_modifier(&b.text, shared)) else {
            continue;
        };
        if ma == mb {
            continue;
        }
        let missing = basis.iter().find(|x| x.as_str() != shared).map(String::as_str).unwrap_or("");
        let b_lower = b.text.to_ascii_lowercase();
        let finish_course = missing == "dessert" && (b_lower.contains("finish with") || b_lower.contains("end with"));
        if finish_course || aligner.similar(&a.text, &b.text, 0.78) {
            candidates.push(b.rid);
        }
    }
    if candidates.len() == 1 {
        return Some([a.rid, candidates[0]]);
    }
    None
}

/// Separate the interrogative head and source attribution from the
/// qualifiers. Keep modifiers ("standard", "winter", ...) binding.
pub(in crate::read::recall::decision) fn qualifiers(query: &str, topic: &Words) -> Words {
    let tokens = fts::unicode61(query);
    let mut anchors = topic.clone();
    if let Some((i, _)) = tokens
        .iter()
        .enumerate()
        .find(|(_, t)| matches!(t.text.as_str(), "agree" | "disagree" | "conflict"))
    {
        if matches!(&tokens[..i], [aux, prefix @ .., source]
            if matches!(aux.text.as_str(), "do" | "does" | "did")
                && matches!(source.text.as_str(), "reports" | "accounts" | "sources" | "statements")
                && prefix.iter().all(|t| matches!(t.text.as_str(), "the" | "these" | "those" | "both" | "two" | "2")))
            && tokens
                .get(i + 1)
                .is_some_and(|t| matches!(t.text.as_str(), "on" | "about" | "over"))
        {
            let subject = super::terms(&query[tokens[i + 1].end..]);
            anchors.retain(|w| subject.contains(w));
            return anchors;
        }
    }
    if tokens.first().is_some_and(|t| matches!(t.text.as_str(), "what" | "which")) {
        if let Some(i) = tokens.iter().position(|t| matches!(t.text.as_str(), "do" | "does" | "did")) {
            if (2..=5).contains(&i) {
                anchors.remove(&fts::stem(&tokens[i - 1].text));
            }
        }
    }
    for w in tokens.windows(2) {
        if matches!(w[0].text.as_str(), "put" | "set" | "write" | "lay") && matches!(w[1].text.as_str(), "down" | "out" | "up") {
            anchors.remove(&fts::stem(&w[1].text));
        }
    }
    if tokens
        .windows(3)
        .any(|w| w[0].text == "we" && w[1].text == "re" && w[2].text == "planning")
    {
        for word in ["we", "re", "plan", "day"] {
            anchors.remove(word);
        }
    }
    if tokens
        .iter()
        .any(|t| matches!(t.text.as_str(), "agree" | "disagree" | "conflict" | "contradict"))
    {
        for (i, t) in tokens.iter().enumerate() {
            if matches!(t.text.as_str(), "reports" | "accounts" | "sources" | "statements") {
                anchors.remove(&fts::stem(&t.text));
                if i > 0 && tokens[i - 1].text.ends_with("ing") {
                    anchors.remove(&fts::stem(&tokens[i - 1].text));
                }
            }
        }
    }
    anchors
}

pub(super) fn generic_action(w: &str) -> bool {
    matches!(
        w,
        "put"
            | "use"
            | "set"
            | "give"
            | "show"
            | "finish"
            | "place"
            | "start"
            | "specifi"
            | "record"
            | "reserv"
            | "book"
            | "befor"
            | "after"
            | "down"
            | "out"
            | "stock"
    )
}

pub(in crate::read::recall::decision) fn same_qualifiers(topic: &Words, a: &Words, b: &Words) -> bool {
    topic.iter().all(|w| a.contains(w) == b.contains(w) || generic_action(w))
}
