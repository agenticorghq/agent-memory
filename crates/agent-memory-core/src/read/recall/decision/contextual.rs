//! Context retrieval is reserved for explicit requests for discussion or new advice.
//! A match locates a prior passage. The caller qualifies it as context on delivery.

use super::{fts, passage_window, Kind, MemRid, Memory};
use crate::model::feedback::STOP;
use crate::read::recall::pack::GIST_MAX;
use std::collections::HashSet;

const QUERY_BYTES: usize = 384;
const QUERY_TOKENS: usize = 48;

struct Topic {
    terms: HashSet<String>,
    goal: Option<Vec<String>>,
}

pub(super) fn select(query: &str, rows: &[&Memory]) -> Option<Vec<(MemRid, String)>> {
    let anchors = anchors(query)?;
    let mut selected = Vec::new();
    if anchors.terms.len() < 2 {
        return Some(selected);
    }
    for row in rows.iter().take(24) {
        if row.is_rule() || row.triple.is_some() || row.kind() == Kind::Preference {
            continue;
        }
        if let Some(quote) = quotation(&row.text, &anchors) {
            if selected.iter().all(|(id, text)| *id != row.rid && text != quote) {
                selected.push((row.rid, quote.to_owned()));
            }
            if selected.len() == 3 {
                break;
            }
        }
    }
    Some(selected)
}

fn anchors(query: &str) -> Option<Topic> {
    if query.len() > QUERY_BYTES {
        return None;
    }
    let body = query.trim().trim_end_matches(['?', '？', '!', '！', '.', '。']).trim_end();
    if body.contains([':', '：']) {
        return None;
    }
    let mut words = fts::unicode61(body);
    if words.len() > QUERY_TOKENS {
        return None;
    }
    let body = if words.last().is_some_and(|last| last.text == "please") {
        let last = words.pop().unwrap();
        body[..last.start].trim_end().trim_end_matches(',')
    } else {
        body
    };

    let tokens: Vec<_> = words.iter().map(|t| t.text.as_str()).collect();
    let mut breaks = body.char_indices().filter(|&(i, c)| boundary(body, i, c));
    let first_break = breaks.next();
    let topic = if let Some((i, '.' | '。')) = first_break {
        if breaks.next().is_some() || body.contains(',') {
            return None;
        }
        let frame = words.partition_point(|token| token.end <= i);
        let (setup, request) = tokens.split_at(frame);
        // Only a standalone advice request can inherit the topic of a
        // first-person description of a problem or goal.
        if !matches!(
            advice(opening(request))?,
            [] | ["for", "me" | "us" | "this" | "that"]
                | ["about" | "on" | "with", "this" | "that"]
                | ["about" | "on", "how", "to", "get", "started"]
                | ["ways", "to", "get", "started"]
        ) {
            return None;
        }
        problem(setup)?
    } else if first_break.is_some() {
        return None;
    } else if let Some((front, rest)) = body.split_once(',') {
        // Consume only a conventional reference to earlier discussion.
        let frame = words.partition_point(|token| token.end <= front.len());
        if rest.contains(',')
            || !matches!(
                &tokens[..frame],
                [
                    "based",
                    "on",
                    "our",
                    "earlier" | "prior" | "previous" | "past",
                    "discussion" | "conversation" | "chat"
                ] | ["based", "on", "what", "we", "discussed"]
                    | ["based", "on", "what", "we", "talked", "about"]
            )
        {
            return None;
        }
        request(&tokens[frame..])?
    } else {
        request(&tokens)?
    };
    if unsupported(topic) {
        return None;
    }
    let actionable = first_break.is_some()
        && match topic {
            ["to", action, ..] => topical(action),
            [action, ..] => action.ends_with("ing") && topical(action),
            _ => false,
        };
    let terms: Vec<_> = topic.iter().filter(|w| topical(w)).map(|w| fts::stem(w)).collect();
    Some(Topic {
        terms: terms.iter().cloned().collect(),
        goal: actionable.then_some(terms),
    })
}

fn unsupported(topic: &[&str]) -> bool {
    topic.iter().any(|word| {
        blocked(word)
            || matches!(
                *word,
                "who"
                    | "what"
                    | "which"
                    | "where"
                    | "when"
                    | "how"
                    | "whose"
                    | "why"
                    | "whom"
                    | "confirm"
                    | "verify"
                    | "prove"
                    | "remember"
                    | "recall"
                    | "retrieve"
                    | "determine"
                    | "happened"
                    | "occurred"
                    | "said"
                    | "decided"
                    | "did"
                    | "does"
                    | "was"
                    | "were"
                    | "is"
                    | "are"
                    | "has"
                    | "had"
                    | "prefer"
                    | "prefers"
                    | "preferred"
                    | "favorite"
                    | "favourite"
                    | "usually"
                    | "normally"
            )
    }) || topic
        .windows(2)
        .any(|p| matches!(p[0], "and" | "also" | "then") && matches!(p[1], "tell" | "show" | "give" | "list" | "report" | "need"))
}

fn opening<'a>(words: &'a [&'a str]) -> &'a [&'a str] {
    let words = words.strip_prefix(&["please"]).unwrap_or(words);
    let words = match words {
        ["can" | "could" | "would" | "will", "you", rest @ ..] => rest,
        _ => words,
    };
    words.strip_prefix(&["please"]).unwrap_or(words)
}

fn request<'a>(words: &'a [&'a str]) -> Option<&'a [&'a str]> {
    let words = opening(words);
    discussion(words).or_else(|| advice(words))
}

fn problem<'a>(words: &'a [&'a str]) -> Option<&'a [&'a str]> {
    let words = words.strip_prefix(&["i"])?;
    let topic = match words {
        ["am" | "m", rest @ ..] | ["have" | "ve", "been", rest @ ..] => match rest {
            ["struggling" | "trying" | "working" | "wanting" | "meaning" | "hoping", topic @ ..]
            | ["thinking", "about" | "of", topic @ ..]
            | ["considering", topic @ ..]
            | ["having", "trouble", "with", topic @ ..]
            | ["looking", "for", "ideas" | "ways" | "advice" | "help", topic @ ..] => topic,
            _ => return None,
        },
        ["struggle", "with", topic @ ..]
        | ["have", "a", "problem", "with", topic @ ..]
        | ["have", "trouble", "with", topic @ ..]
        | ["need", "help", "with", topic @ ..] => topic,
        ["want" | "hope" | "need", "to", ..] => &words[1..],
        ["would" | "d", "like", "to", ..] => &words[2..],
        ["have" | "ve", "thought", "about" | "of", topic @ ..] => topic,
        _ => return None,
    };
    Some(goal_topic(topic))
}

fn goal_topic<'a>(topic: &'a [&'a str]) -> &'a [&'a str] {
    let topic = match topic {
        ["with" | "on" | "for", rest @ ..] => rest,
        _ => topic,
    };
    match topic {
        ["to", "find" | "get", "help" | "advice", "with" | "on", rest @ ..]
        | ["find" | "get" | "finding" | "getting", "help" | "advice", "with" | "on", rest @ ..] => rest,
        ["trying" | "ways" | "how", "to", ..] => &topic[1..],
        ["to", "find", "ways", "to", ..] => &topic[3..],
        ["to", "get", "better", "at", rest @ ..] | ["get" | "getting", "better", "at", rest @ ..] => rest,
        _ => topic,
    }
}

fn prior_goal(words: &[&str], topic: &Topic) -> bool {
    let Some(required) = &topic.goal else {
        return false;
    };
    let goal = match words {
        ["how", "can" | "could" | "should", "i", rest @ ..]
        | ["what", "can" | "should", "i", "do", "to", rest @ ..]
        | ["can" | "could", "you", "help", "me", rest @ ..] => rest,
        _ => return false,
    };
    let goal = goal_topic(goal);
    let goal = goal.strip_prefix(&["to"]).unwrap_or(goal);
    if unsupported(goal) {
        return false;
    }
    // Keep the action and direct target together before another action.
    let mut terms = goal
        .iter()
        .take_while(|word| !matches!(**word, "and" | "or" | "then"))
        .filter(|word| topical(word))
        .map(|word| fts::stem(word));
    topic.terms.len() >= 2 && required.iter().all(|word| terms.next().as_ref() == Some(word))
}

fn discussion<'a>(words: &'a [&'a str]) -> Option<&'a [&'a str]> {
    let words = match words {
        ["find" | "show" | "recap" | "summarize" | "review", rest @ ..] => rest,
        ["remind", "me", rest @ ..] | ["pull", "up", rest @ ..] | ["take", "me", "back", "to", rest @ ..] => rest,
        ["give", "me", "a" | "the", "recap" | "summary", "of", rest @ ..] => rest,
        ["what", "did" | "have", "we", rest @ ..] => match rest {
            ["discuss" | "discussed" | "talk" | "talked", "about" | "on" | "regarding", topic @ ..] => return Some(topic),
            _ => return None,
        },
        _ => return None,
    };
    let words = words.strip_prefix(&["me"]).unwrap_or(words);
    let words = match words {
        ["of" | "about", rest @ ..] => rest,
        _ => words,
    };
    match words {
        ["what", "we", "discussed" | "talked", "about" | "on" | "regarding", topic @ ..] => Some(topic),
        ["our", "discussion" | "conversation" | "chat", "about" | "of" | "on" | "regarding", topic @ ..]
        | ["our" | "the", "earlier" | "previous" | "prior" | "past", "discussion" | "conversation" | "chat" | "discussions" | "conversations" | "chats" | "messages", "about" | "of" | "on" | "regarding", topic @ ..] => {
            Some(topic)
        }
        _ => None,
    }
}

fn advice<'a>(words: &'a [&'a str]) -> Option<&'a [&'a str]> {
    let topic = match words {
        ["recommend" | "suggest", topic @ ..]
        | ["what", "would" | "could" | "can" | "do", "you", "recommend" | "suggest", topic @ ..]
        | ["what", "advice", "do", "you", "have", topic @ ..]
        | ["advise", "me" | "us", topic @ ..]
        | ["help", "me" | "us", "brainstorm", topic @ ..]
        | ["what", "should", "i" | "we", "do" | "try" | "consider", topic @ ..] => topic,
        ["what", "are", "some" | "your", rest @ ..]
        | ["do", "you", "have", rest @ ..]
        | ["give" | "offer" | "share", "me" | "us", rest @ ..] => advice_noun(rest)?,
        ["offer" | "share", rest @ ..] => advice_noun(rest)?,
        ["any", ..] => advice_noun(words)?,
        _ => return None,
    };
    // A possessive at the head of the requested object often identifies a
    // known item or personal record. Advice about a topic can still refer
    // to the caller's possessions further into the request.
    (!matches!(topic.first(), Some(&("my" | "our" | "your" | "his" | "her" | "their")))).then_some(topic)
}

fn advice_noun<'a>(words: &'a [&'a str]) -> Option<&'a [&'a str]> {
    let words = match words {
        ["any" | "some" | "a", rest @ ..] => rest,
        _ => words,
    };
    match words {
        ["advice" | "recommendation" | "recommendations" | "suggestion" | "suggestions" | "ideas" | "tips", topic @ ..] => Some(topic),
        _ => None,
    }
}

fn topical(word: &str) -> bool {
    word.len() > 2
        && word.chars().any(char::is_alphabetic)
        && !STOP.contains(&word)
        && !matches!(
            word,
            "please"
                | "thanks"
                | "something"
                | "anything"
                | "good"
                | "great"
                | "related"
                | "regarding"
                | "concerning"
                | "suggestion"
                | "suggestions"
                | "recommendation"
                | "recommendations"
                | "tip"
                | "tips"
                | "ideas"
                | "idea"
                | "advice"
                | "way"
                | "ways"
                | "recommend"
                | "suggest"
        )
}

fn blocked(word: &str) -> bool {
    matches!(
        word,
        "no" | "not"
            | "never"
            | "neither"
            | "nor"
            | "cannot"
            | "without"
            | "t"
            | "if"
            | "unless"
            | "whether"
            | "hypothetical"
            | "hypothetically"
            | "assuming"
            | "suppose"
            | "dispute"
            | "disputed"
            | "conflicting"
            | "contradictory"
            | "allegedly"
            | "false"
    )
}

fn boundary(text: &str, i: usize, c: char) -> bool {
    match c {
        '.' => {
            text[i + 1..]
                .chars()
                .next()
                .is_none_or(|next| next.is_whitespace() || matches!(next, '"' | '”' | ')' | ']'))
                && !text[..i].ends_with('.')
        }
        '!' | '?' | ';' | '\n' | '\r' | '。' | '！' | '？' | '；' => true,
        _ => false,
    }
}

fn quotation<'a>(text: &'a str, anchors: &Topic) -> Option<&'a str> {
    let window = passage_window(text);
    let end = window.len();
    let mut start = 0;
    window
        .char_indices()
        .filter(|&(i, c)| boundary(text, i, c))
        .map(|(i, c)| (i + c.len_utf8(), Some(c)))
        .chain((end == text.len()).then_some((end, None)))
        .find_map(|(end, mark)| {
            let passage = text[start..end].trim();
            start = end;
            (passage.len() <= GIST_MAX
                && !passage.contains(['…', '\u{fffd}'])
                && !passage.contains("...")
                && relevant(passage, anchors, matches!(mark, Some('?' | '？'))))
            .then_some(passage)
        })
}

fn relevant(passage: &str, anchors: &Topic, question: bool) -> bool {
    let words = fts::unicode61(passage);
    if words.iter().any(|word| {
        blocked(&word.text)
            || matches!(
                word.text.as_str(),
                "will" | "would" | "may" | "might" | "plan" | "plans" | "planned" | "planning" | "intend" | "intended" | "intends"
            )
    }) || words.windows(2).any(|p| p[0].text == "going" && p[1].text == "to")
    {
        return false;
    }
    let openings = [
        "who", "what", "where", "why", "when", "how", "which", "did", "do", "does", "is", "are", "can", "could", "should",
    ];
    if question || words.first().is_some_and(|word| openings.contains(&word.text.as_str())) {
        let tokens: Vec<_> = words.iter().map(|word| word.text.as_str()).collect();
        return !passage.contains([',', ':', '：'])
            && !tokens.iter().any(|word| matches!(*word, "but" | "while" | "whereas" | "however"))
            && prior_goal(&tokens, anchors);
    }
    // An anchor in a separate clause does not complete the first topic.
    words
        .split(|word| matches!(word.text.as_str(), "but" | "while" | "whereas" | "however"))
        .any(|clause| {
            let terms: HashSet<_> = clause
                .iter()
                .filter(|word| topical(&word.text))
                .map(|word| fts::stem(&word.text))
                .collect();
            anchors.terms.is_subset(&terms) && terms.len() > anchors.terms.len()
        })
}

#[cfg(test)]
mod tests;
