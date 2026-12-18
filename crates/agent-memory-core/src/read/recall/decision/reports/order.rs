//! Compare explicitly reported operation order without using observation dates.

use super::{assertion, clauses, fts, leading_scope, normalized, predicate_stem, starts_with_name, Decision, FtsToken, Kind, Memory};
use crate::read::recall::pack::GIST_MAX;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Phase {
    Start,
    End,
}

#[derive(PartialEq, Eq)]
struct Operation {
    actor: Vec<String>,
    words: Vec<String>,
    possessive: bool,
}

struct Endpoint {
    operation: Operation,
    phase: Option<Phase>,
}

struct Order {
    first: Endpoint,
    second: Endpoint,
    frame: Vec<String>,
    strict: bool,
}

impl Order {
    fn answers(&self, question: &Self, names: &[Vec<String>]) -> bool {
        let matches = |a: &Operation, b: &Operation| {
            a == b
                || b.actor.is_empty()
                    && (a.words == b.words && names.contains(&a.actor) || !a.possessive && a.actor.iter().chain(&a.words).eq(&b.words))
        };
        let imply = |first: &Endpoint, second: &Endpoint| {
            matches(&self.first.operation, &first.operation)
                && matches(&self.second.operation, &second.operation)
                && self.first.phase.unwrap_or(Phase::End) >= first.phase.unwrap_or(Phase::Start)
                && self.second.phase.unwrap_or(Phase::Start) <= second.phase.unwrap_or(Phase::End)
        };
        (question.frame.is_empty() || question.frame == self.frame)
            && (imply(&question.first, &question.second) || imply(&question.second, &question.first))
    }

    fn opposes(&self, other: &Self) -> bool {
        // A start precedes its completion. Opposite written directions are
        // incompatible only when their endpoints would form a time cycle.
        (self.strict || other.strict)
            && self.frame == other.frame
            && self.first.operation == other.second.operation
            && self.second.operation == other.first.operation
            && self.first.phase.unwrap_or(Phase::End) >= other.second.phase.unwrap_or(Phase::Start)
            && other.first.phase.unwrap_or(Phase::End) >= self.second.phase.unwrap_or(Phase::Start)
    }
}

pub(super) fn select(query: &str, names: &[String], rows: &[&Memory]) -> Option<Decision> {
    if rows.len() < 2 || query.len() > 384 {
        return None;
    }
    let names: Vec<_> = names
        .iter()
        .map(|name| fts::unicode61(name).into_iter().map(|t| t.text).collect::<Vec<_>>())
        .filter(|name| !name.is_empty())
        .collect();
    let query_tokens = fts::unicode61(query);
    let query_revisions: Vec<&str> = query_tokens
        .iter()
        .filter(|t| matches!(t.text.as_str(), "revised" | "updated" | "corrected"))
        .map(|t| t.text.as_str())
        .collect();
    let request = question(query, &names)?;
    let mut witnesses = Vec::new();
    for &m in rows.iter().take(24) {
        if m.text.len() > GIST_MAX || !matches!(m.kind(), Kind::Fact | Kind::Event | Kind::Observation) || m.triple.is_some() {
            continue;
        }
        if let Some((claim, reporter)) = report(&m.text, &names, &query_revisions) {
            if claim.answers(&request, &names) {
                witnesses.push((m, claim, reporter));
            }
        }
    }
    for (i, (a, claim, reporter)) in witnesses.iter().enumerate() {
        for (b, other, other_reporter) in &witnesses[i + 1..] {
            if !super::independent(a, b) || !reporter.is_empty() && reporter == other_reporter || !claim.opposes(other) {
                continue;
            }
            // An unqualified request cannot select a disputed instance by rank.
            if witnesses.iter().any(|(_, candidate, _)| candidate.frame != claim.frame) {
                return None;
            }
            return Some(Decision::Supported {
                memories: vec![a.rid, b.rid],
                snippets: vec![],
                conflict: true,
            });
        }
    }
    None
}

fn correction(word: &str) -> bool {
    matches!(
        word,
        "correction" | "corrected" | "revised" | "revision" | "updated" | "retracted" | "mistaken" | "misreported" | "erratum"
    )
}

fn qualified(tokens: &[FtsToken], query_revisions: &[&str]) -> bool {
    super::super::attribute::is_prospective_or_denied(tokens)
        || tokens.iter().any(|t| {
            (correction(&t.text) && !query_revisions.contains(&t.text.as_str()))
                || matches!(
                    t.text.as_str(),
                    "possibly"
                        | "probably"
                        | "allegedly"
                        | "supposedly"
                        | "whether"
                        | "asked"
                        | "wondered"
                        | "suggested"
                        | "forecast"
                        | "hypothetical"
                        | "example"
                        | "instructions"
                        | "instead"
                        | "initially"
                        | "originally"
                )
        })
}

fn report(text: &str, names: &[Vec<String>], query_revisions: &[&str]) -> Option<(Order, Vec<String>)> {
    let all = fts::unicode61(text);
    if qualified(&all, query_revisions) || all.iter().any(|t| t.text == "or") || text.contains(['?', '？']) {
        return None;
    }
    let mut claims = clauses(text).filter_map(|clause| {
        let tokens = fts::unicode61(clause);
        let (prefix, rest) = frame_prefix(clause, &tokens);
        let (claim, introduction) = assertion(clause, rest, prefix.iter().any(|t| super::document(&t.text)));
        let (frame, statement) = frame_prefix(clause, claim);
        let words = words(statement);
        let (left, right, forward, strict) = direction(clause, statement, &words)?;
        let attributed = claim.len() != rest.len();
        if matches!(
            words.first(),
            Some(&("begin" | "start" | "finish" | "complete" | "perform" | "run" | "repeat"))
        ) || !attributed && !statement.iter().any(|t| past(&t.text))
        {
            return None;
        }
        // Attribution is not part of the stated operation or its owner.
        let source = &rest[..rest.len() - claim.len()];
        let author = source.iter().position(|t| super::attribution(&t.text)).unwrap_or(source.len());
        let report_name = source[..author].strip_suffix(introduction).unwrap_or(&source[..author]);
        let reporter = normalized(clause, report_name);
        if !names.is_empty()
            && ![statement, prefix, introduction, frame].into_iter().any(|part| {
                names
                    .iter()
                    .any(|name| part.windows(name.len()).any(|window| starts_with_name(window, name)))
            })
        {
            return None;
        }
        let mut order = pair(clause, left, right, [prefix, introduction, frame], names)?;
        order.strict = strict;
        if !forward {
            std::mem::swap(&mut order.first, &mut order.second);
        }
        Some((order, reporter))
    });
    let candidate = claims.next()?;
    claims.next().is_none().then_some(candidate)
}

fn frame_prefix<'a>(text: &str, tokens: &'a [FtsToken]) -> (&'a [FtsToken], &'a [FtsToken]) {
    if tokens.first().is_some_and(|t| matches!(t.text.as_str(), "before" | "after")) {
        (&tokens[..0], tokens)
    } else {
        leading_scope(text, tokens)
    }
}

fn words(tokens: &[FtsToken]) -> Vec<&str> {
    tokens.iter().map(|t| t.text.as_str()).collect()
}

type Parts<'a> = (&'a [FtsToken], &'a [FtsToken], bool, bool);

fn direction<'a>(text: &str, tokens: &'a [FtsToken], words: &[&str]) -> Option<Parts<'a>> {
    let split = |i, n, forward, strict| Some((&tokens[..i], &tokens[i + n..], forward, strict));
    if matches!(words.first(), Some(&("before" | "after"))) {
        let i = comma(text, tokens)?;
        return Some((&tokens[1..i], &tokens[i..], words[0] == "after", true));
    }
    for (i, word) in words.iter().enumerate() {
        match *word {
            "before" | "after" => {
                let other = matches!(words.get(i + 1..i + 3), Some(["or", "before" | "after"]));
                return split(i, if other { 3 } else { 1 }, *word == "before", true);
            }
            "preceded" => return split(i, 1, true, true),
            "followed" => {
                let passive = words.get(i + 1) == Some(&"by");
                return split(i, if passive { 2 } else { 1 }, passive, true);
            }
            "earlier" | "later" if words.get(i + 1) == Some(&"than") => return split(i, 2, *word == "earlier", true),
            "by" if words.get(i + 1..i + 3) == Some(&["the", "time"]) => return split(i, 3, true, false),
            "when" if words[..i].iter().any(|w| matches!(*w, "already" | "had")) => return split(i, 1, true, false),
            "then" => {
                let start = usize::from(words.first() == Some(&"first"));
                let end = i - usize::from(i > 0 && words[i - 1] == "and");
                return Some((tokens.get(start..end)?, &tokens[i + 1..], true, true));
            }
            _ => {}
        }
    }
    None
}

fn comma(text: &str, tokens: &[FtsToken]) -> Option<usize> {
    tokens
        .windows(2)
        .position(|p| text[p[0].end..p[1].start].contains(','))
        .map(|i| i + 1)
}

fn question(text: &str, names: &[Vec<String>]) -> Option<Order> {
    let text = text.trim().trim_end_matches(['?', '？', '.', '!']);
    let tokens = fts::unicode61(text);
    if tokens.len() > 48 || text.contains(['?', '？', ';', '!', '\n']) {
        return None;
    }
    let (frame, rest) = frame_prefix(text, &tokens);
    let words = words(rest);
    let words = match words.as_slice() {
        ["please", w @ ..]
        | ["can" | "could" | "would", "you", "tell", "me", w @ ..]
        | ["can" | "could" | "would", "you", "say", w @ ..] => w,
        w => w,
    };
    let rest = &rest[rest.len() - words.len()..];
    let conjoined = |w: &[&str]| w.iter().position(|w| matches!(*w, "and" | "or" | "versus" | "vs"));
    let mut temporal_check = false;
    let mut shared = &rest[..0];
    let (left, right) = match words {
        ["had", tail @ ..] => {
            let i = tail.iter().position(|w| *w == "when").map(|i| i + 1);
            temporal_check = true;
            if let Some(i) = i {
                (&rest[1..i], &rest[i + 1..])
            } else {
                let i = tail.windows(3).position(|w| w == ["by", "the", "time"])? + 1;
                (&rest[1..i], &rest[i + 3..])
            }
        }
        ["did" | "was" | "were", ..] => {
            let (left, right, _, _) = direction(text, &rest[1..], &words[1..])?;
            (left, right)
        }
        ["between", ..] => {
            let end = comma(text, rest)?;
            if !matches!(
                &words[end..],
                [
                    "which" | "what",
                    "occurred" | "came" | "was" | "happened",
                    "first" | "earlier" | "later"
                ]
            ) {
                return None;
            }
            let i = conjoined(&words[1..end])? + 1;
            (&rest[1..i], &rest[i + 1..end])
        }
        ["which" | "what", "occurred" | "came" | "was" | "happened", "first" | "earlier" | "later", tail @ ..] => {
            let start = if matches!(tail.first(), Some(&("for" | "during" | "in" | "on" | "at"))) {
                let cut = comma(text, rest)?;
                shared = &rest[3..cut];
                cut
            } else {
                3
            };
            let start = start + usize::from(words.get(start) == Some(&"between"));
            let i = start + conjoined(&words[start..])?;
            (&rest[start..i], &rest[i + 1..])
        }
        ["what", "was" | "is", "the", "order" | "sequence", "of" | "between", ..]
        | ["in", "what", "order", "were" | "was" | "did", ..]
        | ["show" | "give" | "list", "the", "order" | "sequence", "of", ..] => {
            let start = if words[0] == "what" { 5 } else { 4 };
            let i = start + conjoined(&words[start..])?;
            (&rest[start..i], &rest[i + 1..])
        }
        _ => return None,
    };
    if qualified(left, &["revised", "updated", "corrected"]) || qualified(right, &["revised", "updated", "corrected"]) {
        return None;
    }
    let mut order = pair(text, left, right, [frame, shared, &[]], names)?;
    if temporal_check {
        let second = order.second.phase?;
        order.first.phase = Some(order.first.phase.unwrap_or(Phase::End));
        order.second.phase = Some(second);
    }
    Some(order)
}

fn pair(text: &str, left: &[FtsToken], right: &[FtsToken], frames: [&[FtsToken]; 3], names: &[Vec<String>]) -> Option<Order> {
    // A temporal adjunct can travel with the report or at the end of its
    // assertion. Keep other prepositions on each operation as arguments.
    let cut = right
        .iter()
        .position(|t| t.text == "during")
        .or_else(|| {
            right.iter().enumerate().find_map(|(i, t)| {
                (t.text == "at"
                    && i > 0
                    && right[i + 1..].iter().any(|w| {
                        matches!(
                            w.text.as_str(),
                            "session" | "meeting" | "hearing" | "briefing" | "review" | "clinic" | "trial" | "run" | "event"
                        )
                    }))
                .then_some(i)
            })
        })
        .unwrap_or(right.len());
    let (right, suffix) = right.split_at(cut);
    let (mut first, first_elided) = endpoint(text, left, names)?;
    let (mut second, second_elided) = endpoint(text, right, names)?;
    if first_elided && !second.operation.possessive {
        first.operation.actor.clone_from(&second.operation.actor);
    }
    if second_elided && !first.operation.possessive {
        second.operation.actor.clone_from(&first.operation.actor);
    }
    let frame_noise = |w: &str| {
        matches!(
            w,
            "in" | "at"
                | "on"
                | "dure"
                | "for"
                | "of"
                | "same"
                | "sign"
                | "separ"
                | "independ"
                | "report"
                | "account"
                | "minut"
                | "record"
                | "log"
                | "sheet"
                | "note"
        )
    };
    let frame: Vec<String> = frames
        .into_iter()
        .chain([suffix])
        .flat_map(|part| normalized(text, part))
        .filter(|w| !frame_noise(w))
        .collect();
    (first.operation != second.operation).then_some(Order {
        first,
        second,
        frame,
        strict: false,
    })
}

fn occurrence(word: &str) -> bool {
    matches!(word, "came" | "happened" | "happen" | "occurred" | "occur" | "took" | "take")
}

fn auxiliary(word: &str) -> bool {
    matches!(word, "was" | "were" | "is" | "are" | "had" | "has" | "have" | "did" | "been")
}

fn phase(word: &str) -> Option<Phase> {
    match word {
        "began" | "begin" | "begun" | "starts" | "start" | "started" | "commenced" => Some(Phase::Start),
        "completed" | "complete" | "finished" | "finish" | "ended" | "end" | "closed" | "close" => Some(Phase::End),
        _ => None,
    }
}

fn finite(word: &str) -> bool {
    past(word) || phase(word).is_some() || auxiliary(word)
}

fn past(word: &str) -> bool {
    word.ends_with("ed")
        || matches!(
            word,
            "began" | "begun" | "came" | "took" | "had" | "was" | "were" | "did" | "done" | "ran" | "sent" | "went" | "read"
        )
}

fn endpoint(text: &str, mut tokens: &[FtsToken], names: &[Vec<String>]) -> Option<(Endpoint, bool)> {
    while tokens.first().is_some_and(|t| auxiliary(&t.text)) {
        tokens = &tokens[1..];
    }
    while tokens
        .last()
        .is_some_and(|t| matches!(t.text.as_str(), "first" | "second" | "already" | "yet") || auxiliary(&t.text))
    {
        tokens = &tokens[..tokens.len() - 1];
    }
    if matches!(tokens.last_chunk::<2>(), Some([take, place]) if occurrence(&take.text) && place.text == "place") {
        tokens = &tokens[..tokens.len() - 2];
    } else if tokens
        .last()
        .is_some_and(|t| occurrence(&t.text) && !matches!(t.text.as_str(), "took" | "take"))
    {
        tokens = &tokens[..tokens.len() - 1];
    }
    if tokens.iter().any(|t| {
        matches!(
            t.text.as_str(),
            "and" | "or" | "when" | "before" | "after" | "then" | "which" | "what" | "who" | "where" | "how" | "why" | "than"
        )
    }) || tokens
        .windows(2)
        .any(|p| text[p[0].end..p[1].start].contains([',', ':', ';', '/', '(', ')']))
    {
        return None;
    }
    let possessive = tokens
        .windows(2)
        .position(|p| p[1].text == "s" && matches!(&text[p[0].end..p[1].start], "'" | "’"));
    let proper = tokens
        .iter()
        .take_while(|t| t.text != "the" && t.text != "a" && text[t.start..t.end].starts_with(char::is_uppercase))
        .count();
    let name = names
        .iter()
        .filter(|name| starts_with_name(tokens, name))
        .map(Vec::len)
        .max()
        .unwrap_or(0);
    let actor_end = name.max(proper);
    let (actor, operation) = if let Some(i) = possessive.filter(|i| *i < 4) {
        (&tokens[..i + 1], &tokens[i + 2..])
    } else if actor_end > 0
        && tokens
            .get(actor_end)
            .is_some_and(|t| finite(&t.text) || t.text.ends_with("ing") || name == actor_end)
    {
        tokens.split_at(actor_end)
    } else {
        (&tokens[..0], tokens)
    };
    let actor = actor.iter().map(|t| t.text.clone()).collect::<Vec<_>>();
    let start = operation.iter().take_while(|t| auxiliary(&t.text)).count();
    let operation = &operation[start..];
    let (operation, phase) = if let Some((last, rest)) = operation.split_last().filter(|(_, rest)| !rest.is_empty()) {
        if let Some(phase) = phase(&last.text) {
            (rest, Some(phase))
        } else if let Some(phase) = phase(&operation[0].text) {
            (&operation[1..], Some(phase))
        } else {
            (operation, None)
        }
    } else {
        (operation, None)
    };
    // Strip indefinite subject ("anyone voted on it" -> "vote") and trailing anaphoric "on it".
    let (operation, had_indefinite) = match operation {
        [indef, rest @ ..] if matches!(indef.text.as_str(), "anyone" | "someone" | "everybody" | "everyone") && !rest.is_empty() => {
            (rest, true)
        }
        _ => (operation, false),
    };
    let operation = match operation {
        [rest @ .., on, it] if on.text == "on" && matches!(it.text.as_str(), "it" | "them") && !rest.is_empty() => rest,
        _ => operation,
    };
    let elided = !had_indefinite
        && actor.is_empty()
        && phase.is_none()
        && operation.first().is_some_and(|t| finite(&t.text) || t.text.ends_with("ing"));
    let words = operation
        .iter()
        .filter(|t| !matches!(t.text.as_str(), "the" | "a" | "an" | "already") && !auxiliary(&t.text))
        .map(|t| predicate_stem(&t.text))
        .collect::<Vec<_>>();
    if words.is_empty()
        || operation.iter().all(|t| {
            t.text.as_bytes().iter().all(u8::is_ascii_digit)
                || matches!(
                    t.text.as_str(),
                    "the" | "a" | "an" | "today" | "yesterday" | "tomorrow" | "noon" | "midnight"
                )
                || crate::read::recall::temporal::month_of(&t.text).is_some()
                || crate::read::recall::temporal::weekday_of(&t.text).is_some()
        })
    {
        return None;
    }
    Some((
        Endpoint {
            operation: Operation {
                actor,
                words,
                possessive: possessive.is_some(),
            },
            phase,
        },
        elided,
    ))
}

#[cfg(test)]
mod tests;
