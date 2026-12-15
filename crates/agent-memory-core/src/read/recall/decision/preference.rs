//! Context is part of the claim. A default with an exception says nothing
//! about the value *inside* the exception. Keep the whole assertion visible,
//! including its temporal language. Do not write a second inferred belief.

use super::{fts, terms, Decision, HashSet, Kind, Memory};
use crate::read::recall::pack::GIST_MAX;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Frame {
    Default,
    Previous,
    Before,
    After,
    Condition,
}

struct Request {
    frame: Frame,
    context: HashSet<String>,
    focus: HashSet<String>,
    personal: bool,
    inverted_condition: bool,
}

fn anchors(text: &str, names: &[String]) -> HashSet<String> {
    let mut keys = terms(text);
    for name in names {
        for word in fts::terms(name) {
            keys.remove(&word);
        }
    }
    for word in [
        "prefer",
        "preference",
        "preferred",
        "use",
        "used",
        "usually",
        "normally",
        "default",
        "now",
        "currently",
        "current",
        "previously",
        "before",
        "after",
        "since",
        "formerly",
        "previous",
        "still",
        "while",
        "when",
    ] {
        keys.remove(&fts::stem(word));
    }
    keys
}

fn pref(word: &str) -> bool {
    matches!(word, "prefer" | "prefers" | "preferred" | "preference" | "preferences")
}

// Lexical stop-word removal discards "not". Check polarity before
// stemming a condition so that its opposite cannot satisfy it.
fn inverted(word: &str) -> bool {
    matches!(word, "not" | "never" | "without" | "t" | "unless" | "except")
}

impl Request {
    fn parse(query: &str, names: &[String]) -> Option<Self> {
        let tokens = fts::unicode61(query);
        let predicate = tokens.iter().position(|t| pref(&t.text))?;
        let personal = tokens[..predicate].iter().any(|t| matches!(t.text.as_str(), "i" | "my"));
        let mut frame = Frame::Default;
        let mut focus = query;
        let mut context = "";
        for token in &tokens {
            let modifier = match token.text.as_str() {
                "before" => Frame::Before,
                "after" | "since" => Frame::After,
                "while" | "when" | "if" | "during" => Frame::Condition,
                "formerly" | "previously" | "previous" | "used" => {
                    frame = Frame::Previous;
                    continue;
                }
                "use" if query[token.end..].trim_start().starts_with("to ") => {
                    frame = Frame::Previous;
                    continue;
                }
                _ => continue,
            };
            frame = modifier;
            if token.start == 0 {
                if let Some((first, rest)) = query[token.end..].split_once(',') {
                    context = first;
                    focus = rest;
                }
            } else {
                focus = &query[..token.start];
                context = &query[token.end..];
            }
            break;
        }
        Some(Self {
            frame,
            context: anchors(context, names),
            focus: anchors(focus, names),
            personal,
            inverted_condition: fts::unicode61(context).iter().any(|t| inverted(&t.text))
                || tokens.iter().any(|t| matches!(t.text.as_str(), "unless" | "except")),
        })
    }

    fn accepts(&self, text: &str) -> bool {
        if self.inverted_condition || text.len() > GIST_MAX || text.contains(['?', '？']) {
            return false;
        }
        let tokens = fts::unicode61(text);
        let has = |words: &[&str]| tokens.iter().any(|t| words.contains(&t.text.as_str()));
        let Some(index) = tokens.iter().position(|t| pref(&t.text)) else {
            return false;
        };
        // A first-person possessive in a condition or another person's
        // description does not identify the speaker as the experiencer.
        if self.personal
            && !tokens[..index]
                .iter()
                .rev()
                .skip_while(|t| {
                    matches!(
                        t.text.as_str(),
                        "used" | "to" | "usually" | "now" | "formerly" | "currently" | "previously" | "still"
                    )
                })
                .next()
                .is_some_and(|t| matches!(t.text.as_str(), "i" | "my"))
        {
            return false;
        }
        let exception = tokens.iter().find(|t| matches!(t.text.as_str(), "except" | "unless"));
        let main = &text[..exception.map_or(text.len(), |t| t.start)];
        let boundary = tokens
            .iter()
            .find(|t| t.start < main.len() && matches!(t.text.as_str(), "after" | "since"));
        let condition = tokens
            .iter()
            .find(|t| t.start < main.len() && matches!(t.text.as_str(), "when" | "while" | "if" | "during"));
        let former = tokens.windows(2).any(|p| p[0].text == "used" && p[1].text == "to") || has(&["formerly", "previously"]);
        let previous = matches!(self.frame, Frame::Previous | Frame::Before);
        if previous && !former || matches!(self.frame, Frame::Before | Frame::After | Frame::Condition) && self.context.is_empty() {
            return false;
        }
        if self.frame == Frame::Condition {
            // Positive conditional evidence must name the condition. A
            // mention only after "unless" cannot fill that role.
            let Some(token) = condition else { return false };
            let condition = main[token.end..].split([',', '.', ';']).next().unwrap_or_default();
            if !self.context.is_subset(&terms(condition)) || fts::unicode61(condition).iter().any(|t| inverted(&t.text)) {
                return false;
            }
        } else if condition.is_some() {
            return false;
        }
        if matches!(self.frame, Frame::Before | Frame::After) {
            let Some(token) = boundary else { return false };
            let event = main[token.end..].split([',', '.', ';']).next().unwrap_or_default();
            if !self.context.is_subset(&terms(event)) {
                return false;
            }
        }
        let part = if former {
            let pivot = tokens
                .iter()
                .find(|t| t.start < main.len() && matches!(t.text.as_str(), "but" | "now" | "since" | "after"));
            match (pivot, previous) {
                (Some(t), true) => &main[..t.start],
                (Some(t), false) => &main[t.start..],
                (None, true) => main,
                (None, false) => return false,
            }
        } else {
            main
        };
        let words = fts::unicode61(part);
        let Some(predicate) = words
            .iter()
            .position(|t| pref(&t.text) || matches!(t.text.as_str(), "switched" | "changed"))
        else {
            return false;
        };
        // A speaker's old preference is no proof of whose choice comes
        // after the transition. Bind the new assertion independently.
        if former && !previous && self.personal {
            let subject = words[..predicate]
                .iter()
                .rev()
                .find(|t| !matches!(t.text.as_str(), "now" | "have" | "ve" | "currently"));
            if !subject.is_some_and(|t| matches!(t.text.as_str(), "i" | "my")) {
                return false;
            }
        }
        !words
            .iter()
            .any(|t| inverted(&t.text) || matches!(t.text.as_str(), "maybe" | "might" | "would" | "could"))
            && self.focus.is_subset(&terms(part))
    }
}

pub(super) fn select(query: &str, names: &[String], rows: &[&Memory]) -> Option<Decision> {
    let candidate = |m: &Memory| matches!(m.kind(), Kind::Preference | Kind::Fact);
    if !rows.iter().any(|m| candidate(m)) {
        return None;
    }
    let request = Request::parse(query, names)?;
    // A personal question cannot be resolved from another person's preference.
    if names.is_empty() && !request.personal {
        return Some(Decision::Abstain);
    }
    let selected = rows
        .iter()
        .filter(|m| candidate(m) && request.accepts(&m.text))
        .map(|m| m.rid)
        .collect();
    Some(Decision::selected(selected, vec![]))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exception_and_transition_do_not_supply_unstated_values() {
        let source = "I used to prefer coffee, but since my surgery, I've switched to tea unless I'm travelling.";
        for question in [
            "What do I prefer now?",
            "What did I prefer before my surgery?",
            "What do I prefer after surgery?",
            "Did I use to prefer coffee?",
        ] {
            assert!(Request::parse(question, &[]).unwrap().accepts(source), "{question}");
        }
        for question in [
            "What do I prefer when travelling?",
            "What did I prefer before graduation?",
            "Do I prefer coffee now?",
            "What do I prefer during meetings?",
            "Before surgery, did I prefer tea?",
            "What is my preferred airline?",
        ] {
            assert!(!Request::parse(question, &[]).unwrap().accepts(source), "{question}");
        }
        let explicit = "I prefer water when travelling.";
        for q in ["What do I prefer when not travelling?", "What do I prefer unless travelling?"] {
            assert!(!Request::parse(q, &[]).unwrap().accepts(explicit));
        }
        let current = Request::parse("What do I prefer now?", &[]).unwrap();
        assert!(!current.accepts("I used to prefer rice, but Mia now prefers pasta."));
        assert!(!current.accepts("I used to prefer rice, but I have not switched to pasta."));
        assert!(current.accepts("I used to prefer rice, but I now prefer pasta."));
        let trip = Request::parse("What do I prefer when travelling?", &[]).unwrap();
        assert!(!trip.accepts("I prefer tea when not travelling."));
        assert!(!trip.accepts("My partner prefers tea when travelling."));
        assert!(Request::parse("What do I prefer when travelling?", &[]).unwrap().accepts(explicit));
        assert!(!Request::parse("What do I prefer now?", &[]).unwrap().accepts(explicit));
    }
}
