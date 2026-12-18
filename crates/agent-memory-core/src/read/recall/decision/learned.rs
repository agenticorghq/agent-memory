//! Bounded textual alignment for a single plausible observation. The caller must
//! establish identity, roles, qualifiers, answer type, and source eligibility.

#[path = "learned/weights.rs"]
mod weights;

pub(super) const FEATURES: usize = 8;
const MAX_WORDS: usize = 48;
const MAX_QUERY_BYTES: usize = 384;
const MAX_OBSERVATION_BYTES: usize = 512;

type Features = [i8; FEATURES];

// The production path uses the equivalent symbolic rule. Keep inference
// available to the offline trainer and its controls.
#[allow(dead_code)]
pub(super) fn supports(query: &str, observation: &str) -> bool {
    features(query, observation).is_some_and(quantized_supports)
}

pub(super) fn symbolic(query: &str, observation: &str) -> bool {
    features(query, observation).is_some_and(symbolic_features)
}

pub(super) fn symbolic_features(row: Features) -> bool {
    [MISSING, NEAR, INVERTED, REBOUND, NEGATED, TENTATIVE]
        .into_iter()
        .all(|index| row[index] == 0)
}

fn quantized_supports(features: Features) -> bool {
    features
        .iter()
        .zip(weights::WEIGHTS)
        .map(|(&input, weight)| i32::from(input) * i32::from(weight))
        .sum::<i32>()
        >= 0
}

struct Words<'a> {
    tokens: [&'a str; MAX_WORDS],
    len: usize,
}

impl<'a> Words<'a> {
    fn parse(text: &'a str) -> Option<Self> {
        let mut words = Self {
            tokens: [""; MAX_WORDS],
            len: 0,
        };
        for token in text
            .split(|c: char| !c.is_alphanumeric() && !matches!(c, '\'' | '’'))
            .filter(|word| !word.is_empty())
        {
            *words.tokens.get_mut(words.len)? = token;
            words.len += 1;
        }
        Some(words)
    }

    fn as_slice(&self) -> &[&'a str] {
        &self.tokens[..self.len]
    }
}

fn one_of(word: &str, options: &[&str]) -> bool {
    options.iter().any(|option| word.eq_ignore_ascii_case(option))
}

fn auxiliary(word: &str) -> bool {
    one_of(
        word,
        &[
            "am", "is", "are", "was", "were", "be", "been", "do", "does", "did", "has", "have", "had",
        ],
    )
}

fn interrogative(word: &str) -> bool {
    one_of(word, &["what", "which", "where", "when", "who", "whom", "how"])
}

fn content(word: &str) -> bool {
    !auxiliary(word)
        && !interrogative(word)
        && !one_of(
            word,
            &[
                "a", "an", "the", "from", "by", "of", "at", "about", "as", "with", "without", "for", "to", "into", "in", "on", "inside",
                "outside", "near", "it", "its", "i", "me", "my", "we", "our", "they", "their", "he", "his", "she", "her", "you", "your",
                "that", "this", "and", "or", "not", "no", "never", "please", "tell", "can", "could", "will", "would", "should", "might",
                "may",
            ],
        )
}

fn negated(words: &[&str]) -> bool {
    words.iter().any(|word| {
        one_of(word, &["not", "no", "never", "neither", "cannot", "without"])
            || word
                .get(word.len().saturating_sub(3)..)
                .is_some_and(|tail| tail.eq_ignore_ascii_case("n't"))
            || word
                .get(word.len().saturating_sub(5)..)
                .is_some_and(|tail| tail.eq_ignore_ascii_case("n’t"))
    })
}

fn tentative(words: &[&str]) -> bool {
    words.iter().any(|word| {
        one_of(
            word,
            &[
                "will",
                "would",
                "might",
                "may",
                "should",
                "plan",
                "plans",
                "planned",
                "intends",
                "hoped",
                "scheduled",
                "proposed",
            ],
        )
    })
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Match {
    None,
    Near,
    Derived,
    Inflected,
    Exact,
}

fn word_match(asked: &str, observed: &str) -> Match {
    if asked.eq_ignore_ascii_case(observed) {
        return Match::Exact;
    }
    let prefix = asked
        .bytes()
        .zip(observed.bytes())
        .take_while(|(a, b)| a.is_ascii_alphabetic() && a.eq_ignore_ascii_case(b))
        .count();
    if prefix < 3 || !asked.is_ascii() || !observed.is_ascii() {
        return Match::None;
    }
    let (a, b) = (&asked[prefix..], &observed[prefix..]);
    let regular = ["", "e", "d", "s", "es", "ed", "ing"];
    let changed_y = |a: &str, b: &str| a.eq_ignore_ascii_case("y") && one_of(b, &["ies", "ied"]);
    if one_of(a, &regular) && one_of(b, &regular) || changed_y(a, b) || changed_y(b, a) {
        return Match::Inflected;
    }
    let nominal = ["al", "ance", "ence", "ation", "ication", "ion", "ition", "ment", "tion", "ure", "y"];
    let inflectable = |tail: &str| one_of(tail, &regular) || tail.eq_ignore_ascii_case("y");
    let endings = inflectable(a) && one_of(b, &nominal) || one_of(a, &nominal) && inflectable(b);
    if prefix >= 4 && endings {
        return Match::Derived;
    }
    if prefix >= 5 && prefix * 2 >= asked.len().max(observed.len()) {
        return Match::Near;
    }
    Match::None
}

fn binding(words: &[&str], position: usize) -> Option<&'static str> {
    let before = words[..position].iter().rev().find(|word| !one_of(word, &["a", "an", "the"]))?;
    ["from", "to", "with", "without", "against"]
        .into_iter()
        .find(|preposition| before.eq_ignore_ascii_case(preposition))
}

pub(super) const MISSING: usize = 1;
pub(super) const NEAR: usize = 2;
pub(super) const DERIVED: usize = 3;
pub(super) const INVERTED: usize = 4;
pub(super) const REBOUND: usize = 5;
pub(super) const NEGATED: usize = 6;
pub(super) const TENTATIVE: usize = 7;

pub(super) fn features(query: &str, observation: &str) -> Option<Features> {
    if query.len() > MAX_QUERY_BYTES || observation.len() > MAX_OBSERVATION_BYTES {
        return None;
    }
    let query = Words::parse(query)?;
    let evidence = Words::parse(observation)?;
    let (query, evidence) = (query.as_slice(), evidence.as_slice());
    let wh = query.iter().take(5).position(|word| interrogative(word))?;
    // In "which venue did ...", the requested type is an answer slot.
    // Keep words in larger phrases, including their explicit qualifiers.
    let answer_type = (one_of(query[wh], &["what", "which"]) && query.get(wh + 2).is_some_and(|word| auxiliary(word))).then_some(wh + 1);
    let mut matched_positions = [false; MAX_WORDS];
    let mut matches = 0;
    let mut missing = false;
    let mut derived = false;
    let mut near = false;
    let mut inverted = false;
    let mut rebound = false;
    let mut previous = None;
    let mut evidence_mask = [false; MAX_WORDS];
    // Compute content status once per evidence token for the pair scan.
    for (slot, word) in evidence_mask.iter_mut().zip(evidence) {
        *slot = content(word);
    }
    for (index, word) in query.iter().enumerate() {
        if Some(index) == answer_type || !content(word) {
            continue;
        }
        let mut best = Match::None;
        let mut position = 0;
        for (i, candidate) in evidence.iter().enumerate() {
            if !evidence_mask[i] || matched_positions[i] {
                continue;
            }
            let similarity = word_match(word, candidate);
            if similarity > best {
                best = similarity;
                position = i;
                if best == Match::Exact {
                    break;
                }
            }
        }
        if best == Match::None {
            missing = true;
            continue;
        }
        matches += 1;
        matched_positions[position] = true;
        near |= best == Match::Near;
        derived |= best == Match::Derived;
        inverted |= previous.is_some_and(|last| position < last);
        rebound |= binding(query, index).is_some_and(|expected| binding(evidence, position) != Some(expected));
        previous = Some(position);
    }
    let unused = evidence_mask
        .iter()
        .zip(matched_positions)
        .filter(|(candidate, used)| **candidate && !used)
        .count();
    if matches < 2 || unused == 0 {
        return None;
    }
    let mut inputs = [0; FEATURES];
    inputs[0] = 1;
    inputs[MISSING] = i8::from(missing);
    inputs[NEAR] = i8::from(near);
    inputs[DERIVED] = i8::from(derived);
    inputs[INVERTED] = i8::from(inverted);
    inputs[REBOUND] = i8::from(rebound);
    inputs[NEGATED] = i8::from(negated(query) != negated(evidence));
    inputs[TENTATIVE] = i8::from(!tentative(query) && tentative(evidence));
    Some(inputs)
}

#[cfg(test)]
mod tests {
    use super::supports;

    #[test]
    fn alignment_distinguishes_related_actions_and_reversed_roles() {
        let question = "Where did Olin assemble the maple cabinet with Thera";
        assert!(supports(
            question,
            "Olin completed assembly of the maple cabinet with Thera at Pier Studio."
        ));
        assert!(!supports(
            question,
            "Olin held an assemblage beside the maple cabinet with Thera at Pier Studio."
        ));
        assert!(!supports(
            question,
            "Thera completed assembly of the maple cabinet with Olin at Pier Studio."
        ));
        assert!(!supports(
            question,
            "Olin did not assemble the maple cabinet with Thera at Pier Studio."
        ));
        assert!(!supports(question, "Olin assembled the cabinet with Thera at Pier Studio."));
    }

    #[test]
    fn oversized_pairs_abstain_without_using_a_prefix() {
        let query = "Where did Olin assemble the maple cabinet with Thera?";
        let observation = "Olin completed assembly of the maple cabinet with Thera at Pier Studio.";
        assert!(supports(query, observation));
        assert!(!supports(query, &format!("{observation}{}", " ".repeat(512))));
        assert!(!supports(query, &format!("{observation}{}", " ab".repeat(48))));
        assert!(!supports(&format!("{query}{}", " ".repeat(384)), observation));
    }
}
