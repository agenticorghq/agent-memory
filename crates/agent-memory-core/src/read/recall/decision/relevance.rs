//! Answer-bearing passage ranking. Source eligibility and support for a
//! statement are independent of this lexical score.

use std::borrow::Cow;

#[path = "relevance/weights.rs"]
mod weights;

pub(super) const THRESHOLD: f32 = weights::THRESHOLD;
pub(super) const RECALL_FLOOR: f32 = weights::RECALL_FLOOR;

const QUERY_BYTES: usize = 384;
const PASSAGE_BYTES: usize = 400;
const QUERY_TOKENS: usize = 48;
const PASSAGE_TOKENS: usize = 120;

pub(super) const FEATURES: usize = 19;
#[allow(dead_code)] // Also compiled alone by the offline evaluation.
pub(super) const EXACT_COVERAGE: usize = 0;
pub(super) const STEM_COVERAGE: usize = 1;
pub(super) type Features = [f32; FEATURES];

pub(super) fn score(query: &str, passage: &str) -> f32 {
    features(query, passage)
        .filter(|row| row[STEM_COVERAGE] > 0.0)
        .map_or(0.0, |row| probability(&row, weights::WEIGHTS))
}

pub(super) fn probability(row: &Features, weights: [f32; FEATURES + 1]) -> f32 {
    let logit = row
        .iter()
        .zip(&weights[1..])
        .fold(weights[0], |sum, (&feature, &weight)| sum + feature * weight);
    1.0 / (1.0 + (-logit).exp())
}

struct Word<'a> {
    lower: Cow<'a, str>,
    stem: usize,
    content: bool,
    proper: bool,
    number: bool,
}

impl Word<'_> {
    fn root(&self) -> &str {
        &self.lower[..self.stem]
    }
}

fn words(text: &str, max_tokens: usize) -> Option<Vec<Word<'_>>> {
    let mut result = Vec::new();
    for token in text.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()) {
        if result.len() == max_tokens {
            return None;
        }
        let proper =
            token.chars().next().is_some_and(char::is_uppercase) && (!result.is_empty() || token.chars().skip(1).any(char::is_uppercase));
        let number = token.bytes().all(|byte| byte.is_ascii_digit());
        let lower = if token.is_ascii() && !token.bytes().any(|byte| byte.is_ascii_uppercase()) {
            Cow::Borrowed(token)
        } else {
            Cow::Owned(token.to_lowercase())
        };
        result.push(Word {
            stem: root_len(&lower),
            content: !stop(&lower),
            lower,
            proper,
            number,
        });
    }
    Some(result)
}

fn root_len(word: &str) -> usize {
    if word.len() <= 3 || !word.bytes().all(|byte| byte.is_ascii_lowercase()) {
        return word.len();
    }
    // Light English suffix normalization. Leave names, inflection ambiguity,
    // irregular verbs and synonyms to the other signals and the caller.
    let mut root = word;
    if root.len() >= 5 && (root.ends_with("ies") || root.ends_with("ied")) {
        return root.len() - 3;
    }
    for suffix in ["ing", "ed", "es", "s"] {
        if let Some(base) = root.strip_suffix(suffix).filter(|base| {
            base.len() >= 3
                && !(suffix == "s" && (root.ends_with("ss") || root.ends_with("us")))
                && (suffix != "es" || base.ends_with(['s', 'x', 'z']) || base.ends_with("ch") || base.ends_with("sh"))
        }) {
            root = base;
            if matches!(suffix, "ing" | "ed") {
                let tail = root.as_bytes();
                if tail.len() > 3
                    && tail[tail.len() - 1] == tail[tail.len() - 2]
                    && matches!(tail[tail.len() - 1], b'b' | b'd' | b'g' | b'm' | b'n' | b'p' | b'r' | b't')
                {
                    root = &root[..root.len() - 1];
                }
            }
            break;
        }
    }
    if root.len() >= 5 {
        for suffix in ["ment", "ation", "tion"] {
            if let Some(base) = root.strip_suffix(suffix).filter(|base| base.len() >= 3) {
                return base.len();
            }
        }
    }
    if root.len() >= 4 && matches!(root.as_bytes().last(), Some(b'e' | b'y')) {
        root = &root[..root.len() - 1];
    }
    root.len()
}

fn stop(word: &str) -> bool {
    matches!(
        word,
        "a" | "an"
            | "the"
            | "and"
            | "or"
            | "but"
            | "of"
            | "at"
            | "in"
            | "on"
            | "to"
            | "for"
            | "by"
            | "from"
            | "with"
            | "as"
            | "into"
            | "over"
            | "than"
            | "that"
            | "this"
            | "these"
            | "those"
            | "there"
            | "here"
            | "is"
            | "are"
            | "was"
            | "were"
            | "be"
            | "been"
            | "being"
            | "have"
            | "has"
            | "had"
            | "do"
            | "does"
            | "did"
            | "can"
            | "could"
            | "will"
            | "would"
            | "should"
            | "may"
            | "might"
            | "must"
            | "what"
            | "which"
            | "who"
            | "whom"
            | "whose"
            | "where"
            | "when"
            | "why"
            | "how"
            | "i"
            | "me"
            | "my"
            | "we"
            | "us"
            | "our"
            | "you"
            | "your"
            | "he"
            | "him"
            | "his"
            | "she"
            | "her"
            | "it"
            | "its"
            | "they"
            | "them"
            | "their"
            | "s"
            | "t"
    )
}

fn negation(word: &Word<'_>) -> bool {
    matches!(
        &*word.lower,
        "no" | "not"
            | "never"
            | "without"
            | "cannot"
            | "neither"
            | "nor"
            | "didn"
            | "doesn"
            | "isn"
            | "wasn"
            | "weren"
            | "aren"
            | "wouldn"
            | "hasn"
            | "haven"
            | "hadn"
    )
}

#[derive(Clone, Copy)]
enum Slot {
    Open,
    Name,
    Date,
    Quantity,
}

fn slot(query: &[Word<'_>]) -> Slot {
    for pair in query.windows(2).take(7) {
        match (&*pair[0].lower, &*pair[1].lower) {
            ("what" | "which", "year" | "month" | "date" | "day") => return Slot::Date,
            ("how", "many" | "much" | "old" | "long" | "far" | "often" | "large")
            | ("what", "percentage" | "number" | "percent" | "proportion") => return Slot::Quantity,
            _ => {}
        }
    }
    for word in query.iter().take(6) {
        match &*word.lower {
            "who" | "whom" | "whose" | "where" => return Slot::Name,
            "when" => return Slot::Date,
            "what" | "which" | "why" | "how" => break,
            _ => {}
        }
    }
    Slot::Open
}

fn slot_cue(slot: Slot, word: &Word<'_>) -> bool {
    match slot {
        Slot::Open => false,
        Slot::Name => word.proper,
        Slot::Date => {
            word.number
                || matches!(
                    &*word.lower,
                    "january"
                        | "february"
                        | "march"
                        | "april"
                        | "may"
                        | "june"
                        | "july"
                        | "august"
                        | "september"
                        | "october"
                        | "november"
                        | "december"
                        | "spring"
                        | "summer"
                        | "autumn"
                        | "winter"
                )
        }
        Slot::Quantity => {
            word.number
                || matches!(
                    &*word.lower,
                    "zero"
                        | "one"
                        | "two"
                        | "three"
                        | "four"
                        | "five"
                        | "six"
                        | "seven"
                        | "eight"
                        | "nine"
                        | "ten"
                        | "hundred"
                        | "thousand"
                        | "million"
                        | "billion"
                        | "half"
                        | "quarter"
                )
        }
    }
}

pub(super) fn features(query: &str, passage: &str) -> Option<Features> {
    if query.len() > QUERY_BYTES || passage.len() > PASSAGE_BYTES {
        return None;
    }
    let query = words(query, QUERY_TOKENS)?;
    let passage = words(passage, PASSAGE_TOKENS)?;
    let slots = slot(&query);
    let query_content: Vec<_> = query.iter().filter(|word| word.content).collect();
    let content_count = query_content.len();
    let passage_content = passage.iter().filter(|word| word.content).count();
    if content_count == 0 || passage_content == 0 {
        return None;
    }

    let mut query_exact = 0;
    let mut query_root = 0;
    let mut missing_specific = 0;
    let mut weighted_matches = 0.0;
    let mut total_weight = 0.0;
    let mut passage_mask = [0u64; PASSAGE_TOKENS];
    let mut lcs = [0u8; PASSAGE_TOKENS + 1];
    let mut pairs_matched = 0;
    let mut previous_positions = [false; PASSAGE_TOKENS];
    for (i, word) in query_content.iter().enumerate() {
        let importance = 1.0 + word.lower.len().min(12) as f32 / 12.0;
        total_weight += importance;
        let mut exact = false;
        let mut root = false;
        let mut pair = false;
        let mut diagonal = 0;
        let mut last_preceding = None;
        for (j, token) in passage.iter().enumerate() {
            let equal = token.content && word.root() == token.root();
            let above = lcs[j + 1];
            lcs[j + 1] = if equal { diagonal + 1 } else { above.max(lcs[j]) };
            diagonal = above;
            if equal {
                passage_mask[j] |= 1 << i;
                exact |= word.lower == token.lower;
                root = true;
                pair |= last_preceding.is_some_and(|position| j - position <= 4);
            }
            if previous_positions[j] {
                last_preceding = Some(j);
            }
            previous_positions[j] = equal;
        }
        query_exact += usize::from(exact);
        query_root += usize::from(root);
        pairs_matched += usize::from(pair);
        missing_specific += usize::from((word.proper || word.number) && !root);
        if root {
            weighted_matches += importance;
        }
    }
    let passage_mask = &passage_mask[..passage.len()];
    let matched_positions = passage_mask.iter().filter(|&&m| m != 0).count();
    let tight = tight_alignment(passage_mask, query_root);
    let (near_novel, typed_novel) = novelty(&passage, passage_mask, slots);
    let negation_differs = query.iter().any(negation) != passage.iter().any(negation);
    let coverage = fraction(query_root, content_count);
    let density = fraction(matched_positions, passage_content);
    let ordered = fraction(lcs[passage.len()] as usize, content_count);
    let phrase = fraction(pairs_matched, content_count.saturating_sub(1));
    let novel = 1.0 - density;
    let specific_gap = (missing_specific as f32 / 3.0).min(1.0);

    Some([
        fraction(query_exact, content_count),
        coverage,
        weighted_matches / total_weight,
        density,
        ordered,
        phrase,
        tight,
        novel * coverage,
        near_novel,
        typed_novel,
        specific_gap,
        f32::from(u8::from(negation_differs)),
        content_count.min(12) as f32 / 12.0,
        passage_content.min(36) as f32 / 36.0,
        coverage * coverage,
        coverage * typed_novel,
        ordered * near_novel,
        specific_gap * coverage,
        coverage * tight,
    ])
}

fn fraction(count: usize, total: usize) -> f32 {
    count as f32 / total.max(1) as f32
}

fn tight_alignment(masks: &[u64], query_matches: usize) -> f32 {
    if query_matches < 2 {
        return 0.0;
    }
    let goal = masks.iter().fold(0, |all, mask| all | mask);
    let mut found = 0u64;
    let mut counts = [0u8; QUERY_TOKENS];
    let mut start = 0;
    let mut best = masks.len();
    for (end, &mask) in masks.iter().enumerate() {
        for bit in bits(mask) {
            counts[bit] += 1;
        }
        found |= mask;
        while found == goal {
            best = best.min(end + 1 - start);
            for bit in bits(masks[start]) {
                counts[bit] -= 1;
                if counts[bit] == 0 {
                    found &= !(1 << bit);
                }
            }
            start += 1;
        }
    }
    fraction(query_matches.min(best), best)
}

fn bits(mut mask: u64) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        if mask == 0 {
            return None;
        }
        let next = mask.trailing_zeros();
        mask &= mask - 1;
        Some(next as usize)
    })
}

fn novelty(passage: &[Word<'_>], masks: &[u64], slot: Slot) -> (f32, f32) {
    let mut near = 0.0;
    let mut typed: f32 = 0.0;
    let mut preceding = None;
    let mut following = masks.iter().enumerate().filter(|&(_, &mask)| mask != 0).peekable();
    for (position, word) in passage.iter().enumerate() {
        if masks[position] != 0 {
            preceding = Some(position);
            following.next();
            continue;
        }
        if !word.content {
            continue;
        }
        let before = preceding.map_or(usize::MAX, |index| position - index);
        let after = following.peek().map_or(usize::MAX, |(index, _)| index - position);
        let distance = before.min(after);
        if distance <= 8 {
            let proximity = 1.0 / (1.0 + (distance - 1) as f32 / 3.0);
            near += proximity;
            if slot_cue(slot, word) {
                typed = typed.max(proximity);
            }
        }
    }
    ((near / 6.0f32).min(1.0), typed)
}

#[cfg(test)]
mod tests {
    use super::{features, score, EXACT_COVERAGE, RECALL_FLOOR, THRESHOLD};

    #[test]
    fn answer_slot_can_outrank_higher_overlap() {
        let question = "Where did Mara archive the lease for Briar Hall?";
        let answer = "Mara archived the lease for Briar Hall at Pine Depot.";
        let distractor = "Mara discussed where to archive the lease for Briar Hall.";
        assert!(features(question, answer).unwrap()[EXACT_COVERAGE] < features(question, distractor).unwrap()[EXACT_COVERAGE]);
        assert!(score(question, answer) > score(question, distractor));
        assert!(score(question, answer) >= RECALL_FLOOR);
    }

    #[test]
    fn date_cue_breaks_overlap_tie() {
        let question = "When did Frida transfer the vinyl collection?";
        let answer = "Frida transferred the vinyl collection on 12 October.";
        let distractor = "Frida transferred the vinyl collection after her appointment.";
        assert_eq!(
            features(question, answer).unwrap()[EXACT_COVERAGE],
            features(question, distractor).unwrap()[EXACT_COVERAGE]
        );
        assert!(score(question, answer) > score(question, distractor));
    }

    #[test]
    fn cutoffs_and_empty_or_oversized_inputs() {
        let cutoffs = [RECALL_FLOOR, THRESHOLD];
        assert!((0.0..cutoffs[1]).contains(&cutoffs[0]) && cutoffs[1] < 1.0);

        let question = "When did Frida transfer the vinyl collection?";
        let answer = "Frida transferred the vinyl collection on 12 October.";
        assert!((0.0..=1.0).contains(&score(question, answer)));
        assert_eq!(score(question, "Marble supports brick."), 0.0);
        assert_eq!(score("What is it?", answer), 0.0);
        assert_eq!(score(question, ""), 0.0);
        assert_eq!(score(&format!("{question}{}", "é".repeat(200)), answer), 0.0);
        assert_eq!(score(question, &format!("{answer}{}", "é".repeat(200))), 0.0);
        assert_eq!(score(&format!("{question}{}", " a".repeat(48)), answer), 0.0);
        assert_eq!(score(question, &format!("{answer}{}", " a".repeat(120))), 0.0);
    }

    #[test]
    fn question_punctuation_does_not_change_ranking() {
        let question = "Where did Hollis gather the seeds";
        let answer = "Hollis gathered the seeds by Kestrel Creek.";
        assert_eq!(score(question, answer), score(&format!("{question}?"), answer));
    }
}
