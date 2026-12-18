//! Context is part of the claim. A default with an exception says nothing
//! about the value *inside* the exception. Keep the whole assertion visible,
//! including its temporal language. Do not write a second inferred belief.

use super::{fts, terms, Decision, HashSet, Kind, Memory};
use crate::read::recall::pack::GIST_MAX;

mod follow_up;
pub(super) use follow_up::select as follow_up;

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
    owners: Vec<Vec<String>>,
    topic: Option<HashSet<String>>,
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

fn pref_expr(tokens: &[fts::FtsToken]) -> Option<usize> {
    if let Some(i) = tokens.iter().position(|t| pref(&t.text)) {
        return Some(i);
    }
    if let Some(i) = tokens.windows(2).position(|w| {
        (w[0].text == "would" && w[1].text == "rather") || (matches!(w[0].text.as_str(), "asks" | "ask" | "asked") && w[1].text == "for")
    }) {
        return Some(i);
    }
    tokens.iter().position(|t| {
        matches!(
            t.text.as_str(),
            "likes" | "like" | "wants" | "want" | "insists" | "favors" | "favours"
        ) || super::lexicon::semantic::is_preference_verb(&t.text)
    })
}

// A task asking how to apply someone's preferences calls for the
// relevant preference records. It does not assert a new preference.
pub(super) fn application(query: &str) -> bool {
    let words = fts::unicode61(query);
    words.iter().any(|w| matches!(w.text.as_str(), "should" | "could" | "would"))
        && words.iter().any(|w| matches!(w.text.as_str(), "preference" | "preferences"))
        && !words.iter().any(|w| {
            matches!(
                w.text.as_str(),
                "my" | "unless" | "except" | "if" | "never" | "not" | "prefer" | "preferred" | "prefers"
            )
        })
}

// Lexical stop-word removal discards "not". Check polarity before
// stemming a condition so that its opposite cannot satisfy it.
fn inverted(word: &str) -> bool {
    matches!(word, "not" | "never" | "without" | "t" | "unless" | "except")
}

// In a question about manner the named topic can be embedded inside
// a longer description of the desired action. Preserve the modifiers
// of that noun phrase and stop before its relative clause.
fn topic_of(query: &str, names: &[String]) -> Option<HashSet<String>> {
    let tokens = fts::unicode61(query);
    if tokens.first()?.text != "how" {
        return None;
    }
    let i = tokens.iter().position(|t| pref(&t.text))?;
    let (_, after) = tokens.split_at(i + 1);
    let i = after
        .iter()
        .position(|t| matches!(t.text.as_str(), "of" | "for" | "about" | "regarding"))?;
    let after = &after[i + 1..];
    let start = after.first()?.start;
    let end = after
        .iter()
        .skip(1)
        .find(|t| matches!(t.text.as_str(), "who" | "which" | "that") || t.text.ends_with("ing"))
        .map_or(query.len(), |t| t.start);
    let topic = anchors(&query[start..end], names);
    (!topic.is_empty()).then_some(topic)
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
                "before" => {
                    // "before flattening" / "before loading" is a workflow step inside a current
                    // preference, not a historical timeframe ("before my surgery").
                    if query[token.end..]
                        .split_whitespace()
                        .next()
                        .is_some_and(|next| next.trim_end_matches(|c: char| !c.is_alphabetic()).ends_with("ing"))
                    {
                        continue;
                    }
                    Frame::Before
                }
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
            owners: names
                .iter()
                .map(|name| fts::unicode61(name).into_iter().map(|t| t.text).collect())
                .collect(),
            topic: (frame == Frame::Default && !personal && !names.is_empty())
                .then(|| topic_of(query, names))
                .flatten(),
        })
    }

    fn accepts(&self, text: &str) -> bool {
        if self.inverted_condition || text.len() > GIST_MAX || text.contains(['?', '？']) {
            return false;
        }
        let tokens = fts::unicode61(text);
        let has = |words: &[&str]| tokens.iter().any(|t| words.contains(&t.text.as_str()));
        let Some(index) = pref_expr(&tokens) else {
            return false;
        };
        if !self.personal && !self.owners.is_empty() {
            let prefix: Vec<_> = tokens[..index].iter().map(|t| &t.text).collect();
            let end = prefix
                .iter()
                .rposition(|w| {
                    !matches!(
                        w.as_str(),
                        "s" | "usually" | "now" | "currently" | "previously" | "still" | "used" | "to"
                    )
                })
                .map_or(0, |i| i + 1);
            if !self
                .owners
                .iter()
                .any(|name| !name.is_empty() && end >= name.len() && prefix[end - name.len()..end].iter().copied().eq(name))
            {
                return false;
            }
        }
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
        let cond_covered = condition.is_some_and(|token| {
            let cond = main[token.end..].split([',', '.', ';']).next().unwrap_or_default();
            let cterms = terms(cond);
            !cterms.is_empty() && cterms.is_subset(&self.focus) && !fts::unicode61(cond).iter().any(|t| inverted(&t.text))
        });
        if self.frame == Frame::Condition {
            // Positive conditional evidence must name the condition. A
            // mention only after "unless" cannot fill that role.
            let Some(token) = condition else { return false };
            let condition = main[token.end..].split([',', '.', ';']).next().unwrap_or_default();
            let cond_terms = terms(condition);
            let cond_raw: Vec<String> = fts::unicode61(condition).into_iter().map(|t| t.text).collect();
            let cond_ok = self.context.is_subset(&cond_terms)
                || (!self.personal
                    && !self.context.is_empty()
                    && self.context.iter().all(|c| {
                        cond_terms.contains(c)
                            || matches!(c.as_str(), "volunt" | "member" | "person" | "someon")
                            || cond_raw.iter().any(|w| {
                                (w.len() >= 4 && c.len() >= 4 && (w.starts_with(c.as_str()) || c.starts_with(w.as_str())))
                                    || (w.len() >= 3 && c.len() >= 3 && super::lexicon::semantic::related(c, w))
                            })
                    }));
            if !cond_ok || fts::unicode61(condition).iter().any(|t| inverted(&t.text)) {
                return false;
            }
        } else if condition.is_some() && !cond_covered {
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
        let Some(predicate) = words.iter().position(|t| {
            pref(&t.text)
                || matches!(
                    t.text.as_str(),
                    "switched" | "changed" | "rather" | "likes" | "like" | "wants" | "want" | "asks" | "ask" | "asked"
                )
        }) else {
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
        let single_sentence = !part.trim_end().trim_end_matches(['.', '!']).contains(['.', ';', '!']);
        let part_terms = terms(part);
        let part_raw: Vec<String> = fts::unicode61(part).into_iter().map(|t| t.text).collect();
        let focus_ok = self.focus.is_subset(&part_terms)
            || (!self.personal
                && single_sentence
                && !self.focus.is_empty()
                && self.focus.iter().all(|f| {
                    part_terms.contains(f)
                        || matches!(
                            f.as_str(),
                            "wai" | "notifi" | "tool" | "drink" | "channel" | "medium" | "method" | "format" | "need" | "want"
                        )
                        || part_raw.iter().any(|w| {
                            w.len() >= 3
                                && f.len() >= 3
                                && (w.starts_with(f.as_str()) || f.starts_with(w.as_str()) || super::lexicon::semantic::related(f, w))
                        })
                }));
        let would_rather = words.windows(2).any(|w| w[0].text == "would" && w[1].text == "rather");
        !words
            .iter()
            .any(|t| inverted(&t.text) || matches!(t.text.as_str(), "maybe" | "might" | "could") || (!would_rather && t.text == "would"))
            && (focus_ok
                || self.topic.as_ref().is_some_and(|topic| {
                    !former
                        && !part.trim_end().trim_end_matches(['.', '!']).contains(['.', ';', '!'])
                        && topic.is_subset(&terms(&part[words[predicate].end..]))
                }))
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
    fn applying_a_preference_is_a_typed_retrieval_intent() {
        assert!(application("Which invitation should I send to respect Jo's preferences?"));
        assert!(!application("What would Jo prefer for the invitation?"));
        assert!(!application("What should my preference be when travelling?"));
    }

    #[test]
    fn manner_question_needs_the_requested_topic_and_experiencer() {
        let names = ["Rae Lin".to_string()];
        let request = Request::parse("How does Rae Lin prefer to be notified about missing parcels?", &names).unwrap();
        assert!(request.accepts("Rae Lin prefers email for missing parcels."));
        assert!(!request.accepts("Rae Lin prefers email for incoming parcels."));
        assert!(!request.accepts("Pat prefers email for missing parcels on behalf of Rae Lin."));
        assert!(!request.accepts("Rae Lin prefers email. Pat prefers calls about missing parcels."));
    }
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
