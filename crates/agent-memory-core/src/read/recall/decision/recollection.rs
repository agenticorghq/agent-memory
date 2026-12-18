//! Candidate quotations for a qualified conversational lead. The caller
//! controls eligibility, ranking, status and delivery of the original source.

use super::{fts, passage_window, Memory};
use crate::model::{
    enums::{Sensitivity, Status, Trust},
    feedback::STOP,
    memory::Origin,
};
use crate::read::recall::pack::GIST_MAX;

const QUERY_BYTES: usize = 384;
const QUERY_TOKENS: usize = 48;
const PASSAGES_PER_ROW: usize = 2;
pub(super) mod dialogue;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Purpose {
    Discussion,
    Guidance,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Speaker {
    Any,
    Individual,
    Group,
    Assistant,
}

pub(super) struct Request {
    purpose: Purpose,
    speaker: Speaker,
    topic: Vec<String>,
}

#[cfg(test)]
fn passages(query: &str, memory: &Memory) -> Vec<String> {
    Request::parse(query).map_or_else(Vec::new, |request| candidates(&request, memory))
}

pub(super) fn candidates(request: &Request, memory: &Memory) -> Vec<String> {
    if memory.is_rule()
        || memory.stale
        || memory.sensitivity != Sensitivity::Normal
        || memory.status != Status::Active
        || memory.triple.is_some()
        || memory.source.is_some()
        || !matches!(memory.origin, Origin::Remember | Origin::Capture | Origin::Extracted)
        || !matches!(memory.trust, Trust::Admin | Trust::Person | Trust::Agent)
    {
        return Vec::new();
    }
    let mut found = Vec::new();
    for passage in sentences(&memory.text) {
        let words = fts::unicode61(passage);
        let tokens: Vec<_> = words.iter().map(|w| w.text.as_str()).collect();
        let focus: Vec<_> = tokens.iter().copied().filter_map(anchor).collect();
        let anchored = request.aligned(&focus);
        if tokens.first().is_some_and(|w| matches!(*w, "actually" | "correction" | "instead"))
            || tokens.windows(3).any(|p| matches!(p, ["changed", "my" | "our", "mind"]))
            || anchored
                && (tokens
                    .iter()
                    .any(|w| contrary(w, request.purpose) || matches!(*w, "planned" | "planning" | "intend" | "intended"))
                    || tokens.windows(2).any(|p| matches!(p, ["used", "to"])))
        {
            // A correction may refer back without restating the topic.
            return Vec::new();
        }
        if found.len() == PASSAGES_PER_ROW
            || !anchored
            || passage.len() > GIST_MAX
            || passage.contains(['…', '\u{fffd}', '“', '”', '"', '\n', '\r', ':', '：'])
            || passage.contains("...")
            || !speaker_matches(request, &tokens, &focus, memory)
        {
            continue;
        }
        // Keep topic and content together. A title, repeated prompt, or
        // two separate actions sharing some of the same words is weak.
        let clauses = passage.split([',', '，', ';', '；']).flat_map(|clause| {
            let words = fts::unicode61(clause);
            let mut pieces = Vec::new();
            let mut piece = Vec::new();
            for word in &words {
                if matches!(word.text.as_str(), "and" | "or" | "then") {
                    pieces.push(std::mem::take(&mut piece));
                } else if let Some(word) = anchor(&word.text) {
                    piece.push(word);
                }
            }
            pieces.push(piece);
            pieces
        });
        let limit = if request.speaker == Speaker::Any { usize::MAX } else { 1 };
        if !clauses
            .take(limit)
            .any(|clause| clause.iter().any(|w| !request.topic.contains(w)) && request.aligned(&clause))
            || tokens
                .first()
                .is_some_and(|w| matches!(*w, "who" | "what" | "which" | "when" | "where" | "why" | "how"))
            || passage.ends_with(['?', '？'])
        {
            continue;
        }
        if !found.contains(&passage) {
            found.push(passage);
        }
    }
    found.into_iter().map(str::to_owned).collect()
}

impl Request {
    pub(super) fn parse(query: &str) -> Option<Self> {
        if query.len() > QUERY_BYTES {
            return None;
        }
        let body = query.trim().trim_end_matches(['?', '？', '!', '！', '.', '。']).trim_end();
        let words = fts::unicode61(body);
        if words.len() > QUERY_TOKENS || body.contains(['?', '？', '!', '！', ':', '：', ';', '；']) {
            return None;
        }
        let tokens: Vec<_> = words.iter().map(|w| w.text.as_str()).collect();
        let tokens = tokens.strip_suffix(&["please"]).unwrap_or(&tokens);
        let (purpose, topic, speaker) = if let Some((setup, question)) = body.split_once(['.', '。']) {
            // A standalone request for guidance can inherit one user's
            // explicitly stated goal. It cannot inherit a factual question.
            let split = words.partition_point(|word| word.end <= setup.len());
            if question.contains(['.', '。']) || !guidance(opening(&tokens[split..])).is_some_and(<[_]>::is_empty) {
                return None;
            }
            let ["i" | "we", setup @ ..] = &tokens[..split] else {
                return None;
            };
            let start = setup.iter().position(|w| matches!(*w, "to" | "with" | "about"))?;
            if setup[..start]
                .iter()
                .any(|w| contrary(w, Purpose::Guidance) || matches!(*w, "remember" | "recall" | "whether"))
            {
                return None;
            }
            (Purpose::Guidance, &setup[start + 1..], Speaker::Any)
        } else {
            let tokens = opening(tokens);
            if let Some(topic) = guidance(tokens) {
                (Purpose::Guidance, topic, Speaker::Any)
            } else {
                let (topic, speaker) = discussion(tokens)?;
                (Purpose::Discussion, topic, speaker)
            }
        };
        let speaker = match (speaker, topic.first()) {
            (Speaker::Any, Some(&"my")) if purpose != Purpose::Guidance => Speaker::Individual,
            (Speaker::Any, Some(&"our")) if purpose != Purpose::Guidance => Speaker::Group,
            _ => speaker,
        };
        if topic.iter().any(|w| {
            contrary(w, purpose)
                || matches!(
                    *w,
                    "who" | "which" | "what" | "when" | "where" | "why" | "whose" | "how" | "is" | "are" | "was" | "were" | "did"
                )
        }) || topic
            .windows(2)
            .any(|p| p[0] == "and" && matches!(p[1], "tell" | "give" | "show" | "list"))
        {
            return None;
        }
        let topic: Vec<_> = topic.iter().copied().filter_map(anchor).collect();
        let first = topic.first()?;
        topic.iter().any(|word| word != first).then_some(Self { purpose, speaker, topic })
    }

    fn aligned(&self, observed: &[String]) -> bool {
        if observed.windows(self.topic.len()).any(|words| words == self.topic) {
            return true;
        }
        // Advice can describe a solution in a different order than the
        // problem. Keep an ordered phrase and independent support elsewhere
        // in the same clause. Repeated occurrences count only once.
        if !self.open_goal() || !self.topic.windows(2).any(|p| observed.windows(2).any(|s| p == s)) {
            return false;
        }
        let hits = self
            .topic
            .iter()
            .enumerate()
            .filter(|(i, w)| !self.topic[..*i].contains(w) && observed.contains(w))
            .count();
        hits >= 3 && hits * 2 > self.topic.len()
    }

    pub(super) fn open_goal(&self) -> bool {
        self.purpose == Purpose::Guidance && self.speaker == Speaker::Any && self.topic.len() >= 4
    }
}

fn opening<'a>(tokens: &'a [&'a str]) -> &'a [&'a str] {
    let tokens = tokens.strip_prefix(&["please"]).unwrap_or(tokens);
    if let ["can" | "could" | "would", "you", rest @ ..] = tokens {
        rest.strip_prefix(&["please"]).unwrap_or(rest)
    } else {
        tokens
    }
}

fn discussion<'a>(tokens: &'a [&'a str]) -> Option<(&'a [&'a str], Speaker)> {
    let speaker = match tokens {
        ["what", "did" | "have", "we", rest @ ..] => rest
            .first()
            .filter(|w| matches!(fts::stem(w).as_str(), "discuss" | "talk" | "chat"))
            .map(|_| Speaker::Any)?,
        ["what", "did" | "have", "you", rest @ ..] => rest
            .first()
            .filter(|w| matches!(fts::stem(w).as_str(), "recommend" | "suggest"))
            .map(|_| Speaker::Assistant)?,
        ["what", "do", "you", "remember", ..] => Speaker::Any,
        ["remind", "me", ..] | ["recap" | "summarize", ..] => Speaker::Any,
        _ => return None,
    };
    let sep = tokens.iter().position(|w| matches!(*w, "about" | "on" | "regarding"))?;
    let frame = &tokens[..sep];
    if frame.iter().any(|w| contrary(w, Purpose::Discussion))
        || frame
            .iter()
            .skip(1)
            .any(|w| matches!(*w, "what" | "which" | "where" | "when" | "why" | "how"))
    {
        return None;
    }
    let topic = &tokens[sep + 1..];
    let personal = matches!(topic.first(), Some(&("my" | "our"))) && speaker != Speaker::Assistant;
    if matches!(tokens[0], "remind" | "recap" | "summarize")
        && !personal
        && !frame
            .iter()
            .any(|w| matches!(fts::stem(w).as_str(), "discuss" | "convers" | "chat" | "talk"))
    {
        return None;
    }
    Some((topic, speaker))
}

fn guidance<'a>(tokens: &'a [&'a str]) -> Option<&'a [&'a str]> {
    let topic = match tokens {
        ["how", "can" | "could" | "should", "i" | "we", rest @ ..]
        | ["what", "should", "i" | "we", "do" | "try", rest @ ..]
        | ["recommend" | "suggest", rest @ ..]
        | ["what", "can" | "could" | "would" | "do", "you", "recommend" | "suggest", rest @ ..] => rest,
        ["any" | "some", noun, rest @ ..] if guidance_noun(noun) => rest,
        ["do", "you", "have", "any" | "some", noun, rest @ ..] if guidance_noun(noun) => rest,
        _ => return None,
    };
    let topic = match topic {
        ["on" | "about" | "for" | "with" | "to", rest @ ..] => rest,
        _ => topic,
    };
    Some(topic)
}

fn guidance_noun(word: &str) -> bool {
    guidance_stem(&fts::stem(word))
}

fn guidance_stem(stem: &str) -> bool {
    matches!(stem, "advic" | "idea" | "recommend" | "suggest" | "tip")
}

fn anchor(word: &str) -> Option<String> {
    (word.len() > 2 && word.chars().any(char::is_alphabetic) && !STOP.contains(&word) && !matches!(word, "way" | "ways" | "regarding"))
        .then(|| fts::stem(word))
        .filter(|stem| !guidance_stem(stem))
}

fn contrary(word: &str, purpose: Purpose) -> bool {
    matches!(
        word,
        "no" | "not"
            | "never"
            | "cannot"
            | "t"
            | "neither"
            | "nor"
            | "if"
            | "unless"
            | "whether"
            | "instead"
            | "but"
            | "whereas"
            | "however"
            | "avoid"
            | "might"
            | "may"
            | "maybe"
            | "perhaps"
            | "suppose"
            | "guess"
            | "assuming"
    ) || purpose != Purpose::Guidance && matches!(word, "would" | "could" | "will")
}

fn speaker_matches(request: &Request, words: &[&str], focus: &[String], memory: &Memory) -> bool {
    let first = words.first().copied().unwrap_or_default();
    let writer = matches!(memory.origin, Origin::Capture | Origin::Remember);
    let person = writer && matches!(memory.trust, Trust::Person | Trust::Admin);
    let assistant = writer && memory.trust == Trust::Agent;
    if matches!(request.speaker, Speaker::Individual | Speaker::Group)
        && (words
            .iter()
            .any(|w| matches!(*w, "who" | "what" | "which" | "where" | "why" | "when" | "how"))
            || words
                .windows(2)
                .any(|p| matches!(p, ["was" | "were", "told"] | ["according", "to"])))
    {
        return false;
    }
    match request.speaker {
        Speaker::Individual => person && (first == "i" || first == "my" && focus.starts_with(&request.topic)),
        Speaker::Group => person && (first == "we" || first == "our" && focus.starts_with(&request.topic)),
        Speaker::Assistant => assistant && first == "i" && words.get(1).is_some_and(|w| guidance_noun(w)),
        Speaker::Any => !matches!(first, "i" | "my" | "we" | "our") || person || assistant && first == "i",
    }
}

fn sentences(text: &str) -> impl Iterator<Item = &str> {
    let window = passage_window(text);
    let mut start = 0;
    window
        .char_indices()
        .filter(move |&(i, c)| match c {
            '.' => !text[..i].ends_with('.') && text[i + 1..].chars().next().is_none_or(char::is_whitespace),
            '!' | '?' | '。' | '！' | '？' => true,
            _ => false,
        })
        .map(|(i, c)| i + c.len_utf8())
        .chain((window.len() == text.len()).then_some(window.len()))
        .map(move |end| {
            let passage = window[start..end].trim();
            start = end;
            passage
        })
        .filter(|passage| !passage.is_empty())
}

#[cfg(test)]
mod tests;
