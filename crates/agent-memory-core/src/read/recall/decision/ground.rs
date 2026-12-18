//! Single-observation proof for a label or a simple factual question.
//! The caller supplies the authorized shortlist and chooses the operator.

use super::{learned, Decision, Memory, Snippet};
use crate::model::feedback::STOP;
use crate::read::recall::pack::GIST_MAX;
use crate::text::fts;

mod context;
mod episode;
mod passage;
mod semantic;
pub(super) use passage::beyond_prefix;

const MAX_QUERY_BYTES: usize = 384;
const MAX_TOKENS: usize = 48;
type Alignment = Option<fn(&str, &str) -> bool>;

/// Apply only the episode action proof to an already bound first-person question.
pub(super) fn placement(query: &str, statement: &str) -> bool {
    let question = words(query);
    let statement = words(statement);
    question.len() <= MAX_TOKENS && statement.len() <= MAX_TOKENS && episode::supports(&question, &statement)
}

pub(super) fn select(query: &str, names: &[String], rows: &[&Memory], snippets: &[(usize, &Snippet)]) -> Decision {
    let Some(proof) = Proof::parse(query, names) else {
        return Decision::Abstain;
    };
    let memories = rows
        .iter()
        .take(24)
        .filter(|m| {
            let text = &m.text;
            if text.len() <= GIST_MAX {
                return proof.supports(text, None, Some(learned::symbolic));
            }
            // Only completed clauses before the rendered cutoff can be used.
            let prefix = &text[..(0..=GIST_MAX).rev().find(|&i| text.is_char_boundary(i)).unwrap()];
            prefix
                .char_indices()
                .rfind(|&(i, c)| sentence_mark(text, i, c))
                .is_some_and(|(i, c)| proof.supports(&prefix[..i + c.len_utf8()], None, Some(learned::symbolic)))
        })
        .map(|m| m.rid)
        .collect();
    let selected = snippets
        .iter()
        .take(10)
        .filter(|(_, s)| proof.supports(&s.text, s.author_name.as_deref(), Some(learned::symbolic)))
        .map(|(i, _)| *i)
        .collect();
    Decision::selected(memories, selected)
}

/// Qualify a complete supplemental quote that the caller can include in the pack.
pub(super) fn supports(query: &str, names: &[String], text: &str) -> bool {
    Proof::parse(query, names).is_some_and(|proof| proof.supports(text, None, Some(learned::symbolic)))
}

#[derive(Clone, Debug)]
struct Word {
    raw: String,
    stem: String,
    capitalized: bool,
}

fn words(text: &str) -> Vec<Word> {
    fts::unicode61(text)
        .into_iter()
        .map(|token| Word {
            stem: fts::stem(&token.text),
            raw: token.text,
            capitalized: text[token.start..token.end].starts_with(char::is_uppercase),
        })
        .collect()
}

fn article(w: &Word) -> bool {
    matches!(w.raw.as_str(), "a" | "an" | "the")
}

fn content(w: &Word) -> bool {
    !STOP.contains(&w.raw.as_str()) && !matches!(w.raw.as_str(), "s" | "t" | "n" | "re" | "ll" | "ve" | "m" | "d")
}

fn links(w: &Word) -> bool {
    matches!(
        w.raw.as_str(),
        "at" | "in"
            | "on"
            | "by"
            | "from"
            | "to"
            | "with"
            | "for"
            | "of"
            | "via"
            | "into"
            | "onto"
            | "through"
            | "using"
            | "inside"
            | "outside"
            | "under"
            | "underneath"
            | "over"
            | "above"
            | "below"
            | "behind"
            | "beside"
            | "between"
            | "near"
            | "after"
            | "before"
            | "during"
            | "because"
            | "since"
            | "until"
            | "against"
            | "without"
            | "around"
    )
}

fn copula(w: &Word) -> bool {
    matches!(w.raw.as_str(), "am" | "is" | "are" | "was" | "were" | "be")
}

fn modal(w: &Word) -> bool {
    matches!(
        w.raw.as_str(),
        "will" | "would" | "can" | "could" | "should" | "must" | "may" | "might" | "shall"
    )
}

fn helper(w: &Word) -> bool {
    copula(w) || modal(w) || matches!(w.raw.as_str(), "do" | "does" | "did" | "have" | "has" | "had" | "been")
}

fn negative(w: &Word) -> bool {
    matches!(w.raw.as_str(), "not" | "never" | "no" | "cannot" | "n" | "t")
}

fn conditional(w: &Word) -> bool {
    matches!(w.raw.as_str(), "if" | "unless" | "assuming" | "provided" | "whether" | "although")
}

fn conjunction(w: &Word) -> bool {
    matches!(w.raw.as_str(), "and" | "or" | "but" | "while" | "although" | "when" | "whereas")
}

fn pronoun(w: &Word) -> bool {
    matches!(w.raw.as_str(), "i" | "you" | "we" | "he" | "she" | "they" | "it")
}

fn sentence_mark(text: &str, i: usize, c: char) -> bool {
    if c == '.' {
        let before = text.as_bytes().get(i.wrapping_sub(1));
        let after = text.as_bytes().get(i + 1);
        return before != Some(&b'.')
            && after != Some(&b'.')
            && !before.zip(after).is_some_and(|(a, b)| a.is_ascii_digit() && b.is_ascii_digit());
    }
    matches!(c, '!' | '?' | ';' | '\n' | '。' | '！' | '？')
}

fn same(a: &[Word], b: &[Word]) -> bool {
    a.iter()
        .filter(|w| !article(w))
        .map(|w| &w.stem)
        .eq(b.iter().filter(|w| !article(w)).map(|w| &w.stem))
}

// An observation can specify an extra modifier. Never let it drop a
// requested one, or move the requested term from the head to a modifier.
fn object_matches(required: &[Word], observed: &[Word]) -> bool {
    if same(required, observed) {
        return true;
    }
    let mut supplied = observed.iter().rev().filter(|w| !article(w));
    let mut asked = required.iter().rev().filter(|w| !article(w));
    let Some(head) = asked.next() else {
        return false;
    };
    if supplied.next().is_none_or(|word| word.stem != head.stem) {
        return false;
    }
    let mut remaining = 3;
    for modifier in asked {
        loop {
            let Some(word) = supplied.next() else {
                return false;
            };
            if modifier.stem == word.stem {
                break;
            }
            if remaining == 0 || !descriptive(word) {
                return false;
            }
            remaining -= 1;
        }
    }
    supplied.all(|w| {
        let accept = remaining > 0 && descriptive(w);
        remaining -= usize::from(accept);
        accept
    })
}

fn descriptive(w: &Word) -> bool {
    content(w) && !negative(w) && !links(w) && (!past(w) || w.raw.starts_with("un") && w.raw.ends_with("ed") && w.raw.len() > 5)
}

fn same_name(a: &[Word], b: &[Word]) -> bool {
    a.iter().map(|w| &w.raw).eq(b.iter().map(|w| &w.raw))
}

fn value(phrase: &[Word]) -> bool {
    phrase.iter().any(content)
        && !phrase.iter().any(|w| {
            matches!(
                w.raw.as_str(),
                "unknown" | "unclear" | "undetermined" | "unspecified" | "unconfirmed" | "unavailable" | "undisclosed" | "tbd"
            )
        })
}

fn past(w: &Word) -> bool {
    w.raw.ends_with("ed") || context::irregular(&w.raw).is_some() || matches!(w.raw.as_str(), "read" | "put" | "cut" | "set" | "hit")
}

fn predicate(w: &Word) -> &str {
    context::irregular(&w.raw).unwrap_or(match w.raw.as_str() {
        "goes" => "go",
        "buy" | "buys" => "buy",
        "say" | "says" => "say",
        _ => &w.stem,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Slot {
    Object,
    Actor,
    Place,
    Reason,
    Method,
    Time,
    YesNo,
}

struct Arguments<'a> {
    head: &'a [Word],
    qualifiers: Vec<(&'a Word, &'a [Word])>,
}

impl<'a> Arguments<'a> {
    fn parse(words: &'a [Word]) -> Self {
        let mut end = words.len();
        let mut qualifiers = Vec::new();
        for (i, w) in words.iter().enumerate().rev().filter(|(_, w)| links(w)) {
            qualifiers.push((w, &words[i + 1..end]));
            end = i;
        }
        Self {
            head: &words[..end],
            qualifiers,
        }
    }

    fn has(&self, link: &Word, phrase: &[Word]) -> bool {
        self.qualifiers.iter().any(|(candidate, text)| {
            (link.raw == candidate.raw || matches!((link.raw.as_str(), candidate.raw.as_str()), ("at" | "in", "at" | "in")))
                && same(phrase, text)
        })
    }

    fn fills(&self, slot: Slot, required: &Self) -> bool {
        self.qualifiers.iter().any(|(link, phrase)| {
            let filled = match slot {
                Slot::Time => context::temporal(link, phrase),
                Slot::Place => {
                    matches!(
                        link.raw.as_str(),
                        "at" | "in"
                            | "into"
                            | "near"
                            | "inside"
                            | "outside"
                            | "behind"
                            | "under"
                            | "beside"
                            | "from"
                            | "on"
                            | "onto"
                            | "above"
                            | "below"
                            | "between"
                            | "underneath"
                    ) && place(phrase)
                        || link.raw == "by"
                            && phrase.first().is_some_and(article)
                            && !phrase.get(1).is_some_and(|w| w.raw.ends_with("ing"))
                            && place(phrase)
                }
                Slot::Reason => link.raw == "because",
                Slot::Method => {
                    matches!(link.raw.as_str(), "via" | "using" | "with")
                        || link.raw == "by" && phrase.first().is_some_and(|w| w.raw == "hand" || w.raw.ends_with("ing"))
                }
                _ => false,
            };
            filled && value(phrase) && !required.has(link, phrase)
        })
    }
}

fn place(phrase: &[Word]) -> bool {
    let noun = phrase.iter().find(|w| !article(w));
    phrase
        .iter()
        .any(|w| w.capitalized || article(w) || matches!(w.raw.as_str(), "home" | "work" | "school"))
        && !noun.is_some_and(|w| {
            w.raw.chars().all(char::is_numeric)
                || context::time_word(&w.raw) && !phrase.iter().skip_while(|word| article(word)).skip(1).any(|word| word.capitalized)
        })
}

#[derive(Clone, Copy)]
enum Question {
    Label,
    Verb {
        slot: Slot,
        start: usize,
        auxiliary: Option<usize>,
        class_end: usize,
    },
    Copular {
        slot: Slot,
        start: usize,
    },
}

struct Proof<'a> {
    query: &'a str,
    words: Vec<Word>,
    names: Vec<Vec<Word>>,
    question: Question,
}

impl<'a> Proof<'a> {
    fn parse(query: &'a str, names: &[String]) -> Option<Self> {
        if query.len() > MAX_QUERY_BYTES {
            return None;
        }
        let query = query.trim();
        let mut words = words(query);
        if words.len() > MAX_TOKENS {
            return None;
        }
        let first = words.first()?.raw.as_str();
        let (slot, auxiliary) = match first {
            "who" => (Slot::Actor, words.iter().position(helper)),
            "what" | "which" => {
                let aux = words.iter().position(helper).or_else(|| {
                    (words.get(1)?.raw == "s"
                        && query
                            .get(..5)
                            .is_some_and(|p| p.eq_ignore_ascii_case("what'") || p.eq_ignore_ascii_case("what’")))
                    .then_some(1)
                });
                (Slot::Object, aux)
            }
            "where" => {
                let aux = if words.get(1).is_some_and(|w| w.raw == "s")
                    && (query.len() >= 6 && query.as_bytes()[..6].eq_ignore_ascii_case(b"where'")
                        || query.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("where")) && query[5..].starts_with('’'))
                {
                    Some(1)
                } else {
                    words.iter().position(helper)
                };
                (Slot::Place, aux)
            }
            "why" => (Slot::Reason, words.iter().position(helper)),
            "how" => (Slot::Method, words.iter().position(helper)),
            "when" => (Slot::Time, words.iter().position(helper)),
            "whose" | "whom" => return None,
            _ if helper(&words[0]) => (Slot::YesNo, Some(0)),
            _ => (Slot::YesNo, None),
        };
        let question = match auxiliary {
            Some(i) => {
                if i > 1 && slot != Slot::Object {
                    return None;
                }
                if words[i].raw == "s" {
                    words[i].raw = "is".into();
                }
                if i <= 1 && copula(&words[i]) && slot != Slot::Actor {
                    Question::Copular { slot, start: i + 1 }
                } else {
                    Question::Verb {
                        slot: if slot == Slot::Actor { Slot::Object } else { slot },
                        start: i + 1,
                        auxiliary: Some(i),
                        class_end: i,
                    }
                }
            }
            None if slot == Slot::Actor => Question::Verb {
                slot,
                start: 1,
                auxiliary: None,
                class_end: 0,
            },
            None if slot == Slot::YesNo => Question::Label,
            None => return None,
        };
        if !matches!(question, Question::Label)
            && !context::has_temporal_subordinate(&words)
            && words
                .iter()
                .enumerate()
                .any(|(i, w)| conditional(w) || conjunction(w) && !(i == 0 && w.raw == "when") || negative(w))
        {
            return None;
        }
        let names = names
            .iter()
            .take(24)
            .filter(|n| n.len() <= MAX_QUERY_BYTES)
            .map(|name| self::words(name))
            .collect();
        Some(Self {
            query,
            words,
            names,
            question,
        })
    }

    fn supports(&self, text: &str, author: Option<&str>, alignment: Alignment) -> bool {
        if text.len() > GIST_MAX {
            return false;
        }
        let author = author.filter(|name| name.len() <= MAX_QUERY_BYTES).map(words);
        sentences(text).any(|(sentence, end)| {
            let observed = words(sentence);
            if observed.len() > MAX_TOKENS || matches!(end, Some('?' | '？')) {
                return false;
            }
            if context::contextual_placement(self.query, &observed, &self.names) {
                return true;
            }
            if matches!(self.question, Question::Label) {
                return sentence
                    .split([',', ':', '(', ')'])
                    .any(|phrase| label(&self.words, &words(phrase)));
            }
            if let Some(ok) = context::account(&self.words, &observed, author.as_deref(), &self.names) {
                return ok;
            }
            if episode::supports(&self.words, &observed) {
                return true;
            }
            if context::placement(&self.words, &observed, &self.names) {
                return true;
            }
            if semantic::supports(&self.words, sentence, &observed, author.as_deref(), &self.names) {
                return true;
            }
            if context::has_temporal_subordinate(&self.words) {
                return false;
            }
            if observed
                .iter()
                .any(|w| conditional(w) || matches!(w.raw.as_str(), "when" | "while" | "or"))
            {
                return false;
            }
            let mut chunks = sentence.splitn(2, ',');
            let first = chunks.next().unwrap();
            let front = words(first);
            if let Some(main) = chunks.next() {
                // A leading prepositional adjunct modifies the following
                // clause. A comma between full clauses supplies no link.
                if front.first().is_some_and(links) && !front.iter().any(helper) {
                    let main = main.split(',').next().unwrap().trim();
                    return self.clause(main, &front, author.as_deref(), alignment);
                }
            }
            self.clause(first.trim(), &[], author.as_deref(), alignment)
        })
    }

    fn clause(&self, text: &str, front: &[Word], author: Option<&[Word]>, alignment: Alignment) -> bool {
        let words = words(text);
        // Keep a second coordinated assertion (including an unrelated value)
        // out of the first predicate's complement.
        let end = words.iter().position(conjunction).unwrap_or(words.len());
        let clause = &words[..end];
        if clause.is_empty() {
            return false;
        }
        match self.question {
            Question::Label => false,
            Question::Copular { slot, start } => self.copular(&self.words[start..], clause, front, slot),
            Question::Verb {
                slot,
                start,
                auxiliary,
                class_end,
            } => self.verbal(
                &self.words[start..],
                auxiliary.map(|i| &self.words[i]),
                &self.words[1..class_end.max(1)],
                clause,
                front,
                slot,
                author,
                alignment.map(|verify| (text, verify)),
            ),
        }
    }

    fn actor(&self, required: &[Word], observed: &[Word], author: Option<&[Word]>) -> bool {
        if required.is_empty() {
            return value(observed) || observed.first().is_some_and(|w| w.raw == "i" && author.is_some_and(value));
        }
        if required.len() == 1 && pronoun(&required[0]) {
            return same_name(required, observed);
        }
        let named = self.names.iter().any(|n| same_name(n, required));
        if !named {
            return if required.iter().any(|w| w.capitalized) {
                same_name(required, observed)
            } else {
                same(required, observed)
            };
        }
        self.names
            .iter()
            .any(|n| same_name(n, observed) || (observed.len() == 1 && observed[0].raw == "i" && author.is_some_and(|a| same_name(n, a))))
    }

    fn copular(&self, subject: &[Word], observed: &[Word], front: &[Word], slot: Slot) -> bool {
        let Some(i) = observed.iter().position(copula) else {
            return false;
        };
        if !value(subject) || observed.iter().any(|w| modal(w) || negative(w)) {
            return false;
        }
        let tail = Arguments::parse(&observed[i + 1..]);
        if slot == Slot::YesNo {
            // A qualifying phrase after the complete observed subject
            // can narrow a state. It cannot change which noun is the
            // subject, nor supply the state that follows the copula.
            let bound = observed[..i]
                .iter()
                .position(|w| matches!(w.raw.as_str(), "at" | "in" | "on" | "for"))
                .filter(|&j| j > 0 && value(&observed[j + 1..i]) && !observed[j + 1..i].iter().any(helper))
                .filter(|&j| {
                    subject.get(..j).is_some_and(|s| same(s, &observed[..j])) && same(Arguments::parse(&subject[j..]).head, tail.head)
                })
                .unwrap_or(i);
            let (bound, compound) = if bound == i {
                let part = observed[..i].iter().position(|w| matches!(w.raw.as_str(), "to" | "for" | "of"));
                match part {
                    Some(j)
                        if j > 0
                            && j + 1 < i
                            && subject.len() >= i
                            && same(&subject[..i - j - 1], &observed[j + 1..i])
                            && same(&subject[i - j - 1..i - 1], &observed[..j]) =>
                    {
                        (i - 1, true)
                    }
                    _ => (bound, false),
                }
            } else {
                (bound, false)
            };
            let Some((bearer, requested)) = subject.split_at_checked(bound) else {
                return false;
            };
            if !compound && !same(bearer, &observed[..bound]) || !value(bearer) {
                return false;
            }
            let state = Arguments::parse(requested);
            return value(state.head)
                && same(state.head, tail.head)
                && state.qualifiers.iter().all(|(link, phrase)| {
                    tail.has(link, phrase) || Arguments::parse(front).has(link, phrase) || context::named_time(link, phrase, front)
                });
        }
        // In a passive location or time question, inversion leaves the
        // participle after the subject. Require that same predicate in
        // the evidence before comparing the two subjects.
        let subject = match (slot, subject.split_last(), tail.head) {
            (Slot::Place | Slot::Time, Some((action, bearer)), [stated]) if past(action) && action.raw == stated.raw && value(bearer) => {
                bearer
            }
            _ => subject,
        };
        if !object_matches(subject, &observed[..i]) {
            return false;
        }
        match slot {
            Slot::Object => value(tail.head) && !same(subject, tail.head) && !observed[i + 1..].iter().any(helper),
            Slot::Place | Slot::Time => {
                let none = Arguments::parse(&[]);
                tail.fills(slot, &none) || Arguments::parse(front).fills(slot, &none)
            }
            _ => false,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn verbal(
        &self,
        query: &[Word],
        auxiliary: Option<&Word>,
        class: &[Word],
        observed: &[Word],
        front: &[Word],
        slot: Slot,
        author: Option<&[Word]>,
        alignment: Option<(&str, fn(&str, &str) -> bool)>,
    ) -> bool {
        let wanted_modal = auxiliary.filter(|w| modal(w)).map(|w| &w.raw);
        let actual_modal = observed.iter().find(|w| modal(w)).map(|w| &w.raw);
        if wanted_modal != actual_modal || slot != Slot::YesNo && observed.iter().any(negative) {
            return false;
        }
        // A lexical action must immediately follow the actor or its
        // auxiliaries. An actor mentioned by another action is insufficient.
        let observed_start = observed.iter().position(helper);
        let first_link = query.iter().position(links).unwrap_or(query.len());
        let actions = if slot == Slot::Actor { 0..1 } else { 1..first_link };
        actions.filter(|i| *i < query.len()).any(|i| {
            let (actor, verb) = (&query[..i], &query[i]);
            if !content(verb) || actor.iter().any(|w| helper(w) || links(w)) || i > 1 && pronoun(&actor[0]) {
                return false;
            }
            let required = Arguments::parse(&query[i + 1..]);
            if !actor.is_empty()
                && !required.head.is_empty()
                && !matches!(slot, Slot::Object | Slot::Actor | Slot::Method)
                && observed_start.is_some_and(|start| {
                    let [aux, action, rest @ ..] = &observed[start..] else {
                        return false;
                    };
                    copula(aux)
                        && !action.raw.ends_with("ing")
                        && predicate(verb) == predicate(action)
                        && same(required.head, &observed[..start])
                        && Arguments::parse(rest)
                            .qualifiers
                            .iter()
                            .any(|(link, phrase)| link.raw == "by" && self.actor(actor, phrase, author))
                        && answer(slot, &required, class, rest, front, true)
                })
            {
                return true;
            }
            let starts = observed_start.map_or(1..observed.len(), |start| start..start + 1);
            starts.into_iter().any(|start| {
                if !self.actor(actor, &observed[..start], author) {
                    return false;
                }
                let auxiliaries = &observed[start..];
                let j = auxiliaries.iter().take_while(|w| helper(w) || negative(w)).count();
                let Some((action, rest)) = auxiliaries[j..].split_first() else {
                    return false;
                };
                // A passive claim cannot be read as if its surface subject
                // carried out the action.
                if auxiliaries[..j].iter().any(copula) && !action.raw.ends_with("ing") {
                    return false;
                }
                if auxiliary.is_some_and(|w| w.raw == "did") && !past(action) && !auxiliaries[..j].iter().any(|w| w.raw == "did") {
                    return false;
                }
                if predicate(verb) == predicate(action) {
                    return answer(slot, &required, class, rest, front, false)
                        || slot == Slot::Place && context::venue(verb, &required, rest, front);
                }
                let Some((source, verify)) = alignment else {
                    return false;
                };
                nominal_action(verb, action, rest)
                    .is_some_and(|tail| answer(slot, &required, class, tail, front, false) && verify(self.query, source))
            })
        })
    }
}

fn nominal_action<'a>(verb: &Word, light: &Word, rest: &'a [Word]) -> Option<&'a [Word]> {
    if !matches!(
        predicate(light),
        "give" | "make" | "perform" | "complet" | "conduct" | "provid" | "do" | "carry"
    ) {
        return None;
    }
    let rest = if rest.first().is_some_and(article) { &rest[1..] } else { rest };
    let [noun, link, tail @ ..] = rest else {
        return None;
    };
    // A plausible nominalization preserves the action root. Semantic
    // alignment cannot supply an actor, object, modifier, or answer value.
    let prefix = verb.raw.bytes().zip(noun.raw.bytes()).take_while(|(a, b)| a == b).count();
    (prefix >= 4
        && prefix * 3 >= verb.raw.len() * 2
        && matches!(link.raw.as_str(), "of" | "for" | "to")
        && ["tion", "ment", "ance", "ence", "ure", "al", "ly", "ing"]
            .iter()
            .any(|suffix| noun.raw.ends_with(suffix)))
    .then_some(tail)
}

fn answer(slot: Slot, required: &Arguments<'_>, class: &[Word], observed: &[Word], front: &[Word], passive: bool) -> bool {
    let tail = Arguments::parse(observed);
    let front = Arguments::parse(front);
    let mut bound_object = false;
    for (link, phrase) in &required.qualifiers {
        if phrase.is_empty() && slot == Slot::Object && !bound_object {
            bound_object = tail
                .qualifiers
                .iter()
                .any(|(candidate, text)| link.raw == candidate.raw && value(text) && (class.is_empty() || label(class, text)));
            if !bound_object {
                return false;
            }
        } else if !value(phrase) || !(tail.has(link, phrase) || front.has(link, phrase)) {
            return false;
        }
    }
    if !passive && !required.head.is_empty() && !object_matches(required.head, tail.head) {
        return false;
    }
    match slot {
        Slot::Object => required.head.is_empty() && (bound_object || value(tail.head) && (class.is_empty() || label(class, tail.head))),
        Slot::Actor | Slot::YesNo => true,
        Slot::Place | Slot::Reason | Slot::Method | Slot::Time => tail.fills(slot, required) || front.fills(slot, required),
    }
}

fn label(query: &[Word], observed: &[Word]) -> bool {
    let anchors: Vec<_> = query.iter().filter(|w| !article(w)).collect();
    if !anchors.iter().any(|w| content(w)) {
        return false;
    }
    let visible: Vec<_> = observed.iter().filter(|w| !article(w)).collect();
    visible
        .windows(anchors.len())
        .any(|window| window.iter().zip(&anchors).all(|(a, b)| a.stem == b.stem))
}

fn sentences(text: &str) -> impl Iterator<Item = (&str, Option<char>)> {
    spans(text).map(move |(start, end, mark)| (&text[start..end], mark))
}

fn spans(text: &str) -> impl Iterator<Item = (usize, usize, Option<char>)> + '_ {
    let mut start = 0;
    let mut skip_next = text.starts_with("...");
    let mut chars = text.char_indices().filter(move |&(i, c)| sentence_mark(text, i, c));
    std::iter::from_fn(move || {
        for (i, c) in chars.by_ref() {
            let from = start;
            start = i + c.len_utf8();
            if !std::mem::take(&mut skip_next) {
                return Some((from, i, Some(c)));
            }
        }
        let from = start;
        start = text.len();
        (!skip_next && from < text.len() && !text[from..].ends_with("...")).then_some((from, text.len(), None))
    })
}

#[cfg(test)]
mod tests;
