//! Stored messages that only ask. When a question comes again, the message that asked it before is the closest text there
//! is, and the verifier takes it for the answer. What can answer is the assistant's reply to it.

use std::collections::HashSet;
use std::time::Duration;

use super::{ask, Snippet};
use crate::ports::{QueryIntent, Verifier, VerifierScores};
use crate::read::{lexical::query_terms, missing};
use crate::text::fts;

/// The most new words of a question that asks for the same ("Can you *look up* the opening hours for me?").
const NEW_WORDS: usize = 2;

/// Grammar words that still tell something ("Ana is not vegetarian, is she?").
const NOT: &[&str] = &["not", "no", "nao", "sin", "sem"];

const MARKS: [char; 4] = ['?', '¿', '？', '؟'];

/// Asked about a reply, to tell "On Friday" from "I couldn't find that". The verifier reads it in any of its languages.
const NOT_KNOWN: &str = "What does the assistant not know?";

/// A reply that answers the query at least this much of what it answers [`NOT_KNOWN`] counts. Short ones say little without the
/// question ("At six").
const ENOUGH: f32 = 0.5;

/// What of a stored message can answer the query.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Reads<'a> {
    /// Its own words.
    Message,
    /// It asks what the query asks, and this was the reply.
    Reply(&'a str),
    /// It asks what the query asks, and nobody replied.
    Nothing,
}

impl<'a> Reads<'a> {
    /// What to put to the verifier besides the message, to tell whether the reply says something.
    pub(super) fn doubts(self, query: &'a str) -> Vec<(&'a str, &'a str)> {
        match self {
            Self::Reply(reply) => vec![(query, reply), (NOT_KNOWN, reply)],
            Self::Message | Self::Nothing => vec![],
        }
    }
}

/// Whether a reply says nothing, by the scores of its [`doubts`](Reads::doubts).
pub(super) fn not_known(doubts: &[VerifierScores]) -> bool {
    matches!(doubts, [answers, not_known] if answers.support < ENOUGH * not_known.support)
}

/// Whether a message asks what the query asks, as far as the words tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asks {
    No,
    /// It has a word or two that the query doesn't have, and those may be the answer ("The gym opens at seven", "The meeting is
    /// on Wednesday, right?"), or it has no question mark.
    Maybe,
    Yes,
}

fn asks(query: &str, text: &str) -> Asks {
    let (asked, said) = (fts::unicode61(query), fts::unicode61(text));
    let known: HashSet<String> = asked.iter().map(|t| fts::stem(&t.text)).collect();
    let terms = query_terms(text);
    let new = missing::words(text, terms.iter().filter(|t| !known.contains(&t.stem))).len();
    let negated = |text: &str, words: &[fts::FtsToken]| {
        words.iter().any(|t| NOT.contains(&t.text.as_str())) || text.contains("n't") || text.contains("n’t")
    };
    match new + usize::from(negated(text, &said) && !negated(query, &asked)) {
        0 if text.contains(MARKS) => Asks::Yes,
        0..=NEW_WORDS => Asks::Maybe,
        _ => Asks::No,
    }
}

/// What to read of each message. The verifier knows a question and search words from a statement, also without a mark. Without
/// one, or when it has no time, a message that may tell something is read as it is.
pub(super) fn reads<'a>(query: &str, messages: &'a [Snippet], verifier: Option<&dyn Verifier>, max_wait: Duration) -> Vec<Reads<'a>> {
    let mut asks: Vec<Asks> = messages.iter().map(|m| asks(query, &m.hit.text)).collect();
    let unsure: Vec<usize> = (0..asks.len()).filter(|&i| asks[i] == Asks::Maybe).collect();
    if let Some(verifier) = verifier.filter(|v| v.reads_intent() && !unsure.is_empty()) {
        // The mark would make a question of "The meeting is on Wednesday, right?".
        let texts: Vec<String> = unsure.iter().map(|&i| messages[i].hit.text.replace(MARKS, " ")).collect();
        let pairs: Vec<(&str, &str)> = texts.iter().map(|text| (text.trim(), QueryIntent::PAIR)).collect();
        for (i, score) in unsure.into_iter().zip(ask(verifier, &pairs, max_wait).unwrap_or_default()) {
            if QueryIntent::from_scores(&score, false) != QueryIntent::Browse {
                asks[i] = Asks::Yes;
            }
        }
    }
    let read = |(m, asks): (&'a Snippet, Asks)| match (asks, &m.reply) {
        (Asks::Yes, Some(reply)) => Reads::Reply(reply),
        (Asks::Yes, None) => Reads::Nothing,
        _ => Reads::Message,
    };
    messages.iter().zip(asks).map(read).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::episode::EpisodeHit;

    fn message(text: &str, reply: Option<&str>) -> Snippet {
        Snippet {
            hit: EpisodeHit {
                episode: Default::default(),
                episode_ref: "e-1".into(),
                seq: 0,
                author: None,
                score: 1.0,
                at: 0,
                text: text.into(),
            },
            author_ref: None,
            author_name: None,
            text: text.into(),
            framing: vec![],
            reply: reply.map(Into::into),
        }
    }

    #[test]
    fn the_same_question_asks_for_the_same() {
        let query = "When does the office in Porto close?";
        for text in [query, "The Porto office closes when?", "¿Porto office close?"] {
            assert_eq!(asks(query, text), Asks::Yes, "{text}");
        }
        for (query, text) in [
            ("¿A qué hora abre la ferretería?", "¿Sabes a qué hora abre la ferretería?"),
            ("Quando a Dalva volta das férias?", "Quando a Dalva volta de férias?"),
        ] {
            assert_eq!(asks(query, text), Asks::Yes, "{text}");
        }
    }

    #[test]
    fn a_new_word_or_two_may_be_the_answer() {
        for (query, text) in [
            ("When does the office in Porto close?", "when does the Porto office close"),
            ("porto office hours", "Porto office hours"),
            ("porto office parking", "Can you look up Porto office parking for me?"),
            ("When does the gym open?", "The gym opens at seven."),
            ("Is the gate locked?", "The gate is locked."),
            ("When is the meeting?", "The meeting is on Wednesday, right?"),
            ("Is Ana vegetarian?", "Ana is not vegetarian, is she?"),
            ("Is Ana vegetarian?", "Isn't Ana vegetarian?"),
            ("¿Cuándo es la reunión?", "La reunión es el miércoles, ¿no?"),
            ("鍵はどこ？", "鍵は箱の中ですか？"),
        ] {
            assert_eq!(asks(query, text), Asks::Maybe, "{text}");
        }
    }

    #[test]
    fn a_message_with_more_to_say_is_read_as_it_is() {
        for (query, text) in [
            (
                "Where was I on holiday?",
                "I'm just back from Hawaii, can you recommend a photo book?",
            ),
            (
                "When does the office in Porto close?",
                "Can you tell the office in Porto that the plumber comes at six?",
            ),
        ] {
            assert_eq!(asks(query, text), Asks::No, "{text}");
            assert_eq!(
                reads(query, &[message(text, Some("Sure."))], None, Duration::ZERO),
                [Reads::Message]
            );
        }
    }

    #[test]
    fn what_can_answer_a_question_is_its_reply() {
        let query = "When does the office in Porto close?";
        let messages = [
            message(query, Some("At six.")),
            message(query, None),
            message("The office in Porto closes at six.", None),
        ];
        assert_eq!(
            reads(query, &messages, None, Duration::ZERO),
            [Reads::Reply("At six."), Reads::Nothing, Reads::Message]
        );
    }
}
