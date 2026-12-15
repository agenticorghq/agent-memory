//! Proof for simple first-person questions within an already authorized,
//! unscoped observation read. The grammar binds a speaker's own assertion
//! to one action and one missing argument, without borrowing another clause.

use super::{attribute, fts, ground, passage_window, terms, Kind, MemRid, Memory, Snippet};
use crate::model::{enums::Trust, memory::Origin};
use crate::read::recall::pack::GIST_MAX;

mod possessive;
mod reference;

const QUERY_MAX: usize = 384;
const WORD_MAX: usize = 48;

#[derive(Default)]
pub(super) struct Selection {
    pub statements: Vec<(MemRid, String)>,
    pub episode: Option<usize>,
    /// An explicit denial or incompatible values preclude another route.
    pub blocked: bool,
}

pub(super) fn resolve(query: &str, rows: &[&Memory], snippets: &[(usize, &Snippet)], users: &[bool]) -> Option<Selection> {
    if query.len() > QUERY_MAX {
        return None;
    }
    let body = query.trim().trim_end_matches(['?', '？', '.', '。']).trim_end();
    let words = words(body)?;
    let (words, embedded) = without_wrapper(&words);
    let possessive = possessive::Question::parse(words);
    let action = if possessive.is_none() {
        let question = Question::parse(words, embedded)?;
        // Measurements and other typed slots retain their existing proof.
        if attribute::parse(query, &terms(query)).is_some() {
            return None;
        }
        Some(question)
    } else {
        None
    };
    let mut selected = Vec::new();
    let mut value = None;
    for m in rows.iter().take(24).filter(|m| self_report(m)) {
        let mut previous = None;
        let mut cursor = 0;
        let window = passage_window(&m.text);
        for (start, sentence) in sentences(&m.text) {
            let adjacent = previous.filter(|_| window[cursor..start].trim().is_empty());
            previous = Some(start);
            cursor = start + sentence.len();
            let Some(clause) = assertion(sentence) else {
                continue;
            };
            let direct = possessive
                .as_ref()
                .and_then(|question| question.answer(clause))
                .or_else(|| action.as_ref().and_then(|question| question.answer(clause)));
            let Some((answer, passage)) = direct.map(|a| (a, sentence)).or_else(|| {
                let question = action.as_ref()?;
                if let Some((first, second)) = clause.split_once([',', ';']) {
                    if let Some(answer) = reference::resolve(question, first, second.trim()) {
                        return Some((answer, sentence));
                    }
                }
                let from = adjacent?;
                let pair = &window[from..cursor];
                if pair.len() > GIST_MAX {
                    return None;
                }
                let setup = assertion(window[from..start].trim())?;
                Some((reference::resolve(question, setup, clause)?, pair))
            }) else {
                continue;
            };
            let Answer::Value(answer) = answer else {
                return Some(Selection {
                    blocked: true,
                    ..Selection::default()
                });
            };
            if value.as_ref().is_some_and(|prior| prior != &answer) {
                return Some(Selection {
                    blocked: true,
                    ..Selection::default()
                });
            }
            value = Some(answer);
            if selected.len() < 3 && !selected.iter().any(|(id, _)| *id == m.rid) {
                selected.push((m.rid, passage.to_owned()));
            }
        }
    }
    // The episode lane has its own budget and source filters. A placement
    // may be recorded only there. Neither a rejected property nor conflicting
    // reports can reach this proof.
    let episode = action
        .filter(|q| selected.is_empty() && matches!(q.slot, Slot::Place) && q.tense == Tense::Past)
        .map_or(Ok(None), |q| q.placement(query, snippets, users));
    Some(Selection {
        statements: selected,
        blocked: episode.is_err(),
        episode: episode.ok().flatten(),
    })
}

fn self_report(m: &Memory) -> bool {
    matches!(m.trust, Trust::Admin | Trust::Person)
        && matches!(m.origin, Origin::Remember | Origin::Capture)
        && matches!(m.kind(), Kind::Observation | Kind::Fact | Kind::Event)
        && m.triple.is_none()
        && m.source.is_none()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tense {
    Present,
    Past,
    Surface,
}

#[derive(Clone, Copy)]
enum Slot {
    Object,
    Place,
    Method,
}

struct Question<'a> {
    speaker: &'a str,
    tense: Tense,
    current: bool,
    verb: &'a str,
    stem: String,
    class: &'a [Word<'a>],
    head: &'a [Word<'a>],
    qualifiers: Vec<(&'a str, &'a [Word<'a>])>,
    gap: Option<&'a str>,
    slot: Slot,
}

enum Answer {
    Value(String),
    Denied,
}

impl<'a> Question<'a> {
    // Distinguish missing evidence from evidence against reopening the question.
    fn placement(&self, query: &str, snippets: &[(usize, &Snippet)], users: &[bool]) -> Result<Option<usize>, ()> {
        let mut support = None;
        for &(index, snippet) in snippets {
            if users.get(index) != Some(&true) || snippet.text.starts_with("...") || snippet.text.ends_with("...") {
                continue;
            }
            for (_, sentence) in sentences(&snippet.text) {
                let Some(clause) = assertion(sentence) else { continue };
                if !clause
                    .split_whitespace()
                    .next()
                    .is_some_and(|s| s.eq_ignore_ascii_case(self.speaker))
                {
                    continue;
                }
                if matches!(self.answer(clause), Some(Answer::Denied)) {
                    return Err(());
                }
                if ground::placement(query, clause) {
                    // A second placement needs temporal resolution.
                    if support.is_some() {
                        return Err(());
                    }
                    support = Some(index);
                }
            }
        }
        Ok(support)
    }

    fn parse(words: &'a [Word<'a>], embedded: bool) -> Option<Self> {
        let (ask, rest) = words.split_first()?;
        let i = rest
            .iter()
            .position(|w| matches!(w.lower(), "did" | "do") || embedded && speaker(w.raw))?;
        let (tense, actor, tail) = match &rest[i..] {
            [aux, actor, tail @ ..] if matches!(aux.lower(), "did" | "do") => {
                let tense = if aux.lower() == "did" { Tense::Past } else { Tense::Present };
                (tense, actor, tail)
            }
            [actor, tail @ ..] if embedded && speaker(actor.raw) => (Tense::Surface, actor, tail),
            _ => return None,
        };
        let (current, tail) = current(tail);
        let (verb, object) = tail.split_first()?;
        let class = &rest[..i];
        let slot = match ask.lower() {
            "what" | "which" if class.is_empty() || noun(class) => Slot::Object,
            "where" if class.is_empty() => Slot::Place,
            "how" if class.is_empty() && tense == Tense::Past => Slot::Method,
            _ => return None,
        };
        if !speaker(actor.raw)
            || words.iter().any(|w| nonfactual(w.lower()) || negative(w.lower()))
            || !action(verb.lower())
            || current && tense == Tense::Past
        {
            return None;
        }
        let (head, mut qualifiers) = arguments(object);
        let gap = qualifiers.last().filter(|(_, phrase)| phrase.is_empty()).map(|(link, _)| *link);
        if gap.is_some() {
            qualifiers.pop();
        }
        if !head.is_empty() && !noun(head)
            || qualifiers.iter().any(|(_, words)| words.is_empty())
            || matches!(slot, Slot::Object) && gap.is_none() && !head.is_empty()
            || matches!(slot, Slot::Place) && gap.is_some_and(|link| !locative(link))
            || matches!(slot, Slot::Method) && gap.is_some()
        {
            return None;
        }
        Some(Self {
            speaker: actor.lower(),
            tense,
            current,
            verb: verb.lower(),
            stem: fts::stem(verb.lower()),
            class,
            head,
            qualifiers,
            gap,
            slot,
        })
    }

    fn answer(&self, body: &str) -> Option<Answer> {
        let actor = body.split_whitespace().next()?;
        if !speaker(actor) || !actor.eq_ignore_ascii_case(self.speaker) {
            return None;
        }
        let words = words(body)?;
        let (current, rest) = current(&words[1..]);
        if self.current && !current || current && self.tense == Tense::Past {
            return None;
        }
        let (rest, tense, denied) = match rest {
            [aux, not, tail @ ..] if matches!(aux.lower(), "did" | "do") && not.lower() == "not" => {
                (tail, Some(aux.lower() == "did"), true)
            }
            [aux, tail @ ..] if matches!(aux.lower(), "didn't" | "didn’t" | "don't" | "don’t") => {
                (tail, Some(matches!(aux.lower(), "didn't" | "didn’t")), true)
            }
            [adverb, tail @ ..] if adverb.lower() == "never" => (tail, None, true),
            _ => (rest, None, false),
        };
        let [verb, tail @ ..] = rest else {
            return None;
        };
        if tail.iter().any(|w| nonfactual(w.lower()) || negative(w.lower())) || !self.matches_action(verb.lower(), tense) {
            return None;
        }
        let (head, qualifiers) = arguments(tail);
        let direct_answer = matches!(self.slot, Slot::Object) && self.gap.is_none();
        if !direct_answer && !same(self.head, head) {
            return None;
        }
        let mut available = qualifiers.as_slice();
        for (link, required) in &self.qualifiers {
            let (i, _) = available
                .iter()
                .enumerate()
                .find(|(_, (observed, phrase))| link == observed && same(required, phrase))?;
            available = &available[i + 1..];
        }
        if denied {
            return Some(Answer::Denied);
        }
        // Exclude the bound qualifiers from the missing slot. For example,
        // knowing where I bought supplies from cannot tell you where I kept them.
        let mut unbound = qualifiers.iter().filter(|(link, phrase)| {
            !self
                .qualifiers
                .iter()
                .any(|(required, words)| required == link && same(words, phrase))
        });
        let (relation, observed) = if direct_answer {
            ("", head)
        } else {
            let (link, phrase) = unbound.next()?;
            if self.gap.is_some_and(|gap| gap != *link) || !noun(phrase) {
                return None;
            }
            let filled = match self.slot {
                Slot::Object => true,
                Slot::Place => locative(link) && place(phrase),
                Slot::Method => *link == "using" || *link == "by" && phrase[0].lower().ends_with("ing"),
            };
            if !filled || unbound.clone().any(|(link, _)| locative(link)) {
                return None;
            }
            (*link, *phrase)
        };
        if !noun(observed) || !self.class.is_empty() && !same(self.class, &observed[observed.len().saturating_sub(self.class.len())..]) {
            return None;
        }
        let mut value = phrase_key(relation, observed);
        // A partitive can distinguish two otherwise identical values.
        // "A bag of rice" and "a bag of flour" are different reports.
        for (link, words) in unbound.take_while(|(link, _)| *link == "of") {
            value.push(' ');
            value.push_str(&phrase_key(link, words));
        }
        Some(Answer::Value(value))
    }

    fn matches_action(&self, observed: &str, auxiliary: Option<bool>) -> bool {
        let invariant = matches!(observed, "cut" | "hit" | "put" | "read" | "set" | "shut" | "split");
        let past = self.verb != observed && observed.ends_with("ed") || irregular(observed).is_some();
        let same_tense = match (self.tense, auxiliary) {
            (Tense::Past, Some(past)) => past,
            (Tense::Present, Some(past)) => !past,
            (Tense::Past, None) => past || invariant,
            (Tense::Present, None) | (Tense::Surface, _) => observed == self.verb,
        };
        same_tense && (observed == self.verb || fts::stem(irregular(observed).unwrap_or(observed)) == self.stem)
    }
}

fn speaker(word: &str) -> bool {
    matches!(word, "I" | "i" | "We" | "we")
}

fn without_wrapper<'a>(mut words: &'a [Word<'a>]) -> (&'a [Word<'a>], bool) {
    let start = words.len();
    for prefix in [
        &["please"][..],
        &["could", "you", "remind", "me"][..],
        &["can", "you", "remind", "me"][..],
        &["remind", "me"][..],
    ] {
        if words.len() > prefix.len() && words.iter().map(Word::lower).zip(prefix.iter().copied()).all(|(a, b)| a == b) {
            words = &words[prefix.len()..];
        }
    }
    (words, start - words.len() >= 2)
}

fn assertion(sentence: &str) -> Option<&str> {
    if sentence.len() > GIST_MAX || sentence.ends_with(['?', '？', '…']) || sentence.ends_with("...") {
        return None;
    }
    let body = sentence.trim_end_matches(['.', '!', '。', '！']);
    // Keep the full sentence in the quote when parsing its assertion.
    Some(
        body.split_once(", ")
            .filter(|(intro, _)| {
                ["yes", "actually", "by the way", "for reference"]
                    .iter()
                    .any(|s| intro.eq_ignore_ascii_case(s))
            })
            .map_or(body, |(_, clause)| clause),
    )
}

fn current<'a>(words: &'a [Word<'a>]) -> (bool, &'a [Word<'a>]) {
    let leading = words.first().is_some_and(|w| w.lower() == "currently");
    let words = &words[usize::from(leading)..];
    let trailing = words.last().is_some_and(|w| w.lower() == "currently");
    (leading || trailing, &words[..words.len() - usize::from(trailing)])
}

struct Word<'a> {
    raw: &'a str,
    lower: String,
}

impl Word<'_> {
    fn lower(&self) -> &str {
        &self.lower
    }
}

fn words(text: &str) -> Option<Vec<Word<'_>>> {
    if text.contains(['\n', '\r', '\u{2028}', '\u{2029}']) {
        return None;
    }
    let words: Vec<_> = text
        .split_whitespace()
        .take(WORD_MAX + 1)
        .map(|raw| Word {
            raw,
            lower: raw.to_lowercase(),
        })
        .collect();
    (words.len() <= WORD_MAX
        && words.iter().all(|w| {
            w.raw.starts_with(char::is_alphanumeric)
                && w.raw.ends_with(|c: char| c.is_alphanumeric() || c == '’' || c == '\'')
                && w.raw.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '\'' | '’' | '.'))
        }))
    .then_some(words)
}

fn nonfactual(word: &str) -> bool {
    [
        "if",
        "unless",
        "whether",
        "assuming",
        "provided",
        "although",
        "though",
        "except",
        "when",
        "while",
        "until",
        "or",
        "and",
        "but",
        "maybe",
        "probably",
        "possibly",
        "apparently",
        "supposedly",
        "might",
        "would",
        "could",
        "should",
        "can",
        "will",
        "must",
        "may",
        "recently",
        "formerly",
        "previously",
        "usually",
        "normally",
        "sometimes",
        "instead",
    ]
    .contains(&word)
}

fn negative(word: &str) -> bool {
    matches!(word, "no" | "not" | "never" | "without") || word.ends_with("n't") || word.ends_with("n’t")
}

fn action(word: &str) -> bool {
    word.bytes().all(|c| c.is_ascii_lowercase())
        && ![
            "do", "be", "is", "am", "are", "was", "were", "have", "had", "prefer", "like", "love", "hate", "say", "think", "feel", "guess",
            "suggest", "imagine", "remember", "want", "hope", "plan", "intend", "expect", "consider", "not", "never", "choose", "decide",
            "start", "try",
        ]
        .contains(&word)
}

fn irregular(word: &str) -> Option<&'static str> {
    Some(match word {
        "went" | "gone" => "go",
        "made" => "make",
        "wrote" | "written" => "write",
        "took" | "taken" => "take",
        "got" | "gotten" => "get",
        "bought" => "buy",
        "sold" => "sell",
        "brought" => "bring",
        "gave" | "given" => "give",
        "ran" => "run",
        "sent" => "send",
        "held" => "hold",
        "kept" => "keep",
        "met" => "meet",
        "found" => "find",
        "saw" | "seen" => "see",
        "left" => "leave",
        "lost" => "lose",
        "won" => "win",
        "stood" => "stand",
        "sat" => "sit",
        "built" => "build",
        "drove" | "driven" => "drive",
        "ate" | "eaten" => "eat",
        "drank" | "drunk" => "drink",
        "wore" | "worn" => "wear",
        _ => return None,
    })
}

fn locative(link: &str) -> bool {
    matches!(
        link,
        "at" | "in" | "on" | "near" | "from" | "to" | "into" | "inside" | "outside" | "below" | "above" | "behind" | "under" | "beside"
    )
}

fn preposition(word: &str) -> bool {
    locative(word)
        || matches!(
            word,
            "with" | "using" | "by" | "for" | "of" | "during" | "before" | "after" | "since" | "through" | "about" | "as" | "because"
        )
}

type Phrases<'a> = Vec<(&'a str, &'a [Word<'a>])>;

fn arguments<'a>(words: &'a [Word<'a>]) -> (&'a [Word<'a>], Phrases<'a>) {
    let mut phrases = Vec::new();
    let mut end = words.len();
    for (i, word) in words.iter().enumerate().rev().filter(|(_, w)| preposition(w.lower())) {
        phrases.push((word.lower(), &words[i + 1..end]));
        end = i;
    }
    phrases.reverse();
    (&words[..end], phrases)
}

fn article(word: &Word<'_>) -> bool {
    matches!(word.lower(), "a" | "an" | "the")
}

fn without_article<'a>(phrase: &'a [Word<'a>]) -> &'a [Word<'a>] {
    &phrase[usize::from(phrase.first().is_some_and(article))..]
}

fn noun(phrase: &[Word<'_>]) -> bool {
    let phrase = without_article(phrase);
    !phrase.is_empty()
        && !phrase.iter().any(|w| {
            [
                "unknown",
                "unclear",
                "somewhere",
                "someone",
                "something",
                "anything",
                "unavailable",
                "undetermined",
                "unspecified",
                "tbd",
                "it",
                "this",
                "that",
                "these",
                "those",
                "i",
                "you",
                "we",
                "they",
                "he",
                "she",
                "them",
                "him",
                "here",
                "there",
                "slowly",
                "quickly",
                "carefully",
                "yesterday",
                "today",
                "tomorrow",
            ]
            .contains(&w.lower())
        })
        && !phrase
            .last()
            .is_some_and(|w| matches!(w.lower(), "my" | "our" | "your" | "their" | "some" | "any"))
}

fn place(phrase: &[Word<'_>]) -> bool {
    noun(phrase)
        && phrase
            .iter()
            .any(|w| article(w) || w.raw.starts_with(char::is_uppercase) || matches!(w.lower(), "home" | "work" | "school" | "my" | "our"))
        && !phrase.iter().any(|w| {
            [
                "monday",
                "tuesday",
                "wednesday",
                "thursday",
                "friday",
                "saturday",
                "sunday",
                "january",
                "february",
                "march",
                "april",
                "may",
                "june",
                "july",
                "august",
                "september",
                "october",
                "november",
                "december",
                "spring",
                "summer",
                "autumn",
                "winter",
                "morning",
                "afternoon",
                "evening",
                "night",
                "noon",
                "midnight",
                "hurry",
                "rush",
                "rain",
            ]
            .contains(&w.lower())
        })
}

fn same(a: &[Word<'_>], b: &[Word<'_>]) -> bool {
    without_article(a)
        .iter()
        .map(Word::lower)
        .eq(without_article(b).iter().map(Word::lower))
}

fn phrase_key(relation: &str, words: &[Word<'_>]) -> String {
    std::iter::once(relation)
        .chain(without_article(words).iter().map(Word::lower))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Bound the scan without accepting the truncated tail. An inner quote
/// has its own speaker even when punctuation precedes a first-person verb.
fn sentences(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let window = passage_window(text);
    let end = window.len();
    let mut start = 0;
    let mut quoted = None;
    let mut chars = window.char_indices().peekable();
    let mut previous = None;
    let mut line_start = 0;
    let mut marked_line = false;
    std::iter::from_fn(move || {
        while let Some((i, c)) = chars.next() {
            let next = chars.peek().map(|(_, c)| *c).or_else(|| text[i + c.len_utf8()..].chars().next());
            let before = previous.replace(c);
            if c == '\n' {
                marked_line = false;
                line_start = i + 1;
            }
            if quoted == Some(c) && !(matches!(c, '\'' | '’') && next.is_some_and(char::is_alphanumeric)) {
                quoted = None;
                continue;
            }
            if quoted.is_some() {
                continue;
            }
            // Attribution labels and Markdown quotes can continue across
            // sentences on a single line.
            if c == ':' || c == '>' && text[line_start..i].trim().is_empty() {
                marked_line = true;
            }
            quoted = match c {
                '"' | '«' | '“' | '‘' | '「' | '『' => Some(match c {
                    '«' => '»',
                    '“' => '”',
                    '‘' => '’',
                    '「' => '」',
                    '『' => '』',
                    _ => c,
                }),
                '\'' if !before.is_some_and(char::is_alphanumeric) => Some(c),
                _ => None,
            };
            let mark = match c {
                '.' if before != Some('.') && next.is_none_or(char::is_whitespace) => {
                    let token = text[start..i].split_whitespace().next_back().unwrap_or_default();
                    !matches!(token, "Mr" | "Mrs" | "Ms" | "Dr" | "St" | "Prof")
                        && !(token.len() == 1 && token.starts_with(char::is_uppercase))
                }
                '!' | '?' | '。' | '！' | '？' => !next.is_some_and(|c| matches!(c, '!' | '?' | '！' | '？' | '.')),
                _ => false,
            };
            if mark {
                let part = text[start..i + c.len_utf8()].trim_start();
                start = i + c.len_utf8();
                if !marked_line {
                    return Some((start - part.len(), part.trim_end()));
                }
            }
        }
        let tail = text[start..end].trim_start();
        start = end;
        (end == text.len() && quoted.is_none() && !marked_line && !tail.is_empty()).then_some((end - tail.len(), tail.trim_end()))
    })
}

#[cfg(test)]
mod tests;
