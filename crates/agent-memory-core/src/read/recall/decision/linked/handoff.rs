//! A stranded recipient or an assigned task has an explicit grammatical slot.

use super::{assertion, fts, place_marker, place_value, FtsToken};

pub(super) struct Question {
    subjects: Vec<Vec<FtsToken>>,
    action: String,
    argument: Argument,
}

enum Argument {
    Recipient(Vec<String>),
    Task(Vec<String>),
}

fn name_len(tokens: &[FtsToken], names: &[Vec<FtsToken>]) -> Option<usize> {
    names.iter().filter(|n| !n.is_empty() && prefix(tokens, n)).map(Vec::len).max()
}

fn prefix(part: &[FtsToken], name: &[FtsToken]) -> bool {
    part.get(..name.len())
        .is_some_and(|tokens| tokens.iter().map(|t| &t.text).eq(name.iter().map(|t| &t.text)))
}

fn action(word: &str) -> String {
    let base = match word {
        "gave" | "given" => "give",
        "sent" => "send",
        "left" => "leave",
        "kept" => "keep",
        "told" => "tell",
        "brought" => "bring",
        _ => word,
    };
    fts::stem(base)
}

fn argument(tokens: &[FtsToken]) -> Vec<String> {
    tokens
        .iter()
        .filter(|t| !matches!(t.text.as_str(), "a" | "an" | "the"))
        .map(|w| fts::stem(&w.text))
        .collect()
}

// A task can include a destination that was left open in the question.
// Consume the full verb and object before accepting that extra phrase.
fn task_matches(task: &[String], words: &[FtsToken]) -> bool {
    if argument(words) == task {
        return true;
    }
    let Some(i) = words.iter().rposition(|t| matches!(t.text.as_str(), "to" | "at" | "into" | "onto")) else {
        return false;
    };
    let place = &words[i + 1..];
    matches!(place, [article, _, ..] if matches!(article.text.as_str(), "a" | "an" | "the"))
        && !place.iter().any(|t| matches!(t.text.as_str(), "and" | "then" | "if" | "unless"))
        && place_value(place)
        && argument(&words[..i]) == task
}

fn statements(text: &str) -> impl Iterator<Item = (&str, Vec<FtsToken>)> + '_ {
    text.split_inclusive(['.', '!', ';', '?', '？', '\n'])
        .filter(|s| assertion(s))
        .map(|s| (s, fts::unicode61(s)))
        .filter(|(_, ts)| {
            !ts.iter()
                .any(|t| matches!(t.text.as_str(), "or" | "but" | "whether" | "possibly" | "probably"))
        })
}

impl Question {
    pub(super) fn parse(text: &str, forms: &[String]) -> Option<Self> {
        let tokens = fts::unicode61(text);
        let [who, aux, tail @ ..] = &tokens[..] else { return None };
        if !matches!(who.text.as_str(), "who" | "whom") || !matches!(aux.text.as_str(), "does" | "did") {
            return None;
        }
        let subjects: Vec<_> = forms.iter().map(|f| fts::unicode61(f)).collect();
        let (verb, complement) = tail.get(name_len(tail, &subjects)?..)?.split_first()?;
        let argument = match complement {
            [object @ .., to] if to.text == "to" && !object.is_empty() => Argument::Recipient(argument(object)),
            [to, task @ ..] if to.text == "to" && task.len() >= 2 => Argument::Task(argument(task)),
            _ => return None,
        };
        Some(Self {
            subjects,
            action: action(&verb.text),
            argument,
        })
    }

    pub(super) fn binds(&self, text: &str, bridge: &[String]) -> bool {
        let bridge: Vec<_> = bridge.iter().map(|f| fts::unicode61(f)).collect();
        statements(text).any(|(_, tokens)| self.active(&tokens, &bridge) || self.passive(&tokens, &bridge))
    }

    fn active(&self, tokens: &[FtsToken], bridge: &[Vec<FtsToken>]) -> bool {
        let Some(len) = name_len(tokens, &self.subjects) else {
            return false;
        };
        let Some((verb, tail)) = tokens[len..].split_first() else {
            return false;
        };
        if self.action != action(&verb.text) {
            return false;
        }
        match &self.argument {
            Argument::Recipient(object) => {
                let indirect = name_len(tail, bridge).is_some_and(|len| argument(&tail[len..]) == *object);
                indirect
                    || tail.iter().rposition(|t| t.text == "to").is_some_and(|to| {
                        name_len(&tail[to + 1..], bridge) == Some(tail.len() - to - 1) && argument(&tail[..to]) == *object
                    })
            }
            Argument::Task(task) => name_len(tail, bridge)
                .is_some_and(|len| tail.get(len).is_some_and(|t| t.text == "to") && task_matches(task, &tail[len + 1..])),
        }
    }

    fn passive(&self, tokens: &[FtsToken], bridge: &[Vec<FtsToken>]) -> bool {
        let Some(copula) = tokens.iter().position(|t| matches!(t.text.as_str(), "is" | "are" | "was" | "were")) else {
            return false;
        };
        let (subject, rest) = tokens.split_at(copula);
        let [_, verb, link, tail @ ..] = rest else { return false };
        if self.action != action(&verb.text) {
            return false;
        }
        match &self.argument {
            Argument::Recipient(object) => {
                if link.text != "to" || argument(subject) != *object {
                    return false;
                }
                let Some(len) = name_len(tail, bridge) else { return false };
                let [by, sender @ ..] = &tail[len..] else { return false };
                by.text == "by" && name_len(sender, &self.subjects) == Some(sender.len())
            }
            Argument::Task(task) => {
                if link.text != "by" || name_len(subject, bridge) != Some(subject.len()) {
                    return false;
                }
                let Some(len) = name_len(tail, &self.subjects) else { return false };
                tail.get(len).is_some_and(|t| t.text == "to") && task_matches(task, &tail[len + 1..])
            }
        }
    }

    // A concrete placement request requires the bridge in the actor slot
    // and the requested object immediately before its stated location.
    pub(super) fn placement(&self, question: &str, text: &str, forms: &[String]) -> Option<bool> {
        let q = fts::unicode61(question);
        let [where_, aux, rest @ ..] = &q[..] else { return None };
        if where_.text != "where" || !matches!(aux.text.as_str(), "do" | "does" | "did") {
            return None;
        }
        let names: Vec<_> = forms.iter().map(|f| fts::unicode61(f)).collect();
        let person = match rest {
            [t, ..] if matches!(t.text.as_str(), "he" | "she" | "they") => 1,
            [that, noun, ..] if matches!(that.text.as_str(), "that" | "this") && noun.text == "person" => 2,
            _ => name_len(rest, &names)?,
        };
        let (verb, words) = rest.get(person..)?.split_first()?;
        if !matches!(verb.text.as_str(), "keep" | "store" | "leave" | "put" | "place" | "stash") {
            return None;
        }
        let requested = argument(words);
        let object = match (&self.argument, requested.as_slice()) {
            (Argument::Recipient(object), [w]) if matches!(w.as_str(), "it" | "them") => object,
            _ => &requested,
        };
        if object.is_empty() || object.iter().any(|w| matches!(w.as_str(), "it" | "them")) {
            return Some(false);
        }
        Some(statements(text).any(|(sentence, tokens)| {
            let Some(len) = name_len(&tokens, &names) else { return false };
            let Some((predicate, tail)) = tokens[len..].split_first() else {
                return false;
            };
            let storage_verb = |w: &str| matches!(action(w).as_str(), "keep" | "store" | "leav" | "put" | "place" | "stash");
            if action(&predicate.text) != action(&verb.text) && !(storage_verb(&predicate.text) && storage_verb(&verb.text)) {
                return false;
            }
            let Some(i) = tail
                .iter()
                .position(|t| place_marker(&t.text) && !matches!(t.text.as_str(), "by" | "from"))
            else {
                return false;
            };
            let value = &tail[i + 1..];
            let named_place = value.first().is_some_and(|t| {
                matches!(t.text.as_str(), "a" | "an" | "the" | "home" | "work" | "school")
                    || sentence[t.start..t.end].starts_with(char::is_uppercase)
            });
            argument(&tail[..i]) == *object && named_place && place_value(value)
        }))
    }
}
