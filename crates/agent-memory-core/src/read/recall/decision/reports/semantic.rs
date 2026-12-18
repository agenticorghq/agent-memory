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
            let touches_topic = np_stems.iter().any(|s| topic.contains(s))
                || np.iter().any(|w| topic.iter().any(|tw| lex::related(&w.text, tw)));
            if all_in_pos && (touches_topic || np_stems.len() >= 2) {
                return true;
            }
        }
    }

    // 4. "nobody <V>" vs affirmative delivery/hand-off/attendance ("nobody answered ... brought back" vs "handed to the resident")
    if neg_tokens.iter().any(|t| matches!(t.text.as_str(), "nobody" | "noone")) {
        let neg_brought_back = neg_tokens.windows(2).any(|w| w[0].text == "brought" || w[1].text == "back")
            && neg_tokens.iter().any(|t| t.text == "back");
        let pos_handed = pos_tokens
            .iter()
            .any(|t| matches!(t.text.as_str(), "handed" | "delivered" | "gave" | "received" | "accepted" | "attended"));
        if neg_brought_back && pos_handed {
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
        has_pair(tokens, &["stayed", "stay", "remained", "remain", "kept", "left", "switched", "turned"], "on")
    };
    let off = |tokens: &[FtsToken]| {
        has_pair(tokens, &["stayed", "stay", "remained", "remain", "kept", "switched", "turned", "went", "shut", "powered"], "off")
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
    let agreement = query
        .iter()
        .any(|t| matches!(t.text.as_str(), "agree" | "disagree" | "conflict" | "contradict" | "settle" | "confirm"));

    // 1. Explicit exclusion clause ("used X" vs "used Y and no X" / "in oven three, with no trays in oven two")
    //    works for both which/what and yes/no questions!
    if polarity_contradiction(ac, bc, &a.words, &b.words, topic) || polarity_contradiction(bc, ac, &b.words, &a.words, topic) {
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

    if !yes_no && !agreement {
        return false;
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
            "north" | "south" | "east" | "west" | "left" | "right" | "upper" | "lower" | "inner" | "outer" | "front" | "back" | "top" | "bottom"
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
                    && (lex::opposite(&ta.text, &tb.text)
                        || alternatives::opposite(&fts::stem(&ta.text), &fts::stem(&tb.text)))
            })
    });
    raw_opposes
}
