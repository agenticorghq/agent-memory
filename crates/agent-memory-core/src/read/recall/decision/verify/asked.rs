//! Stored messages that only ask. When a question comes again, the message that asked it before is the closest text there
//! is, and the verifier takes it for the answer. What can answer is the assistant's reply to it.

use std::collections::HashSet;
use std::time::Duration;

use super::wording::{format_exchange, format_snippet};
use super::{ask, Snippet};
use crate::ports::{QueryIntent, Verifier};
use crate::read::recall::episodes::{may_repeat, Speakers};
use crate::read::{lexical::collect_terms, missing};
use crate::text::fts;

/// The most new words of a question that asks for the same ("Can you *look up* the opening hours for me?").
const NEW_WORDS: usize = 2;

/// Grammar words that still tell something ("Ana is not vegetarian, is she?").
const NOT: &[&str] = &["not", "no", "nao", "sin", "sem"];

const MARKS: [char; 4] = ['?', '¿', '？', '؟'];

/// Asked about a reply, to tell "On Friday" from "I couldn't find that". The verifier reads it in any of its languages.
const NOT_KNOWN: &str = "What does the assistant not know?";

/// A reply says nothing if its `support` for the query is below this many times the root of its `support` for [`NOT_KNOWN`]. The
/// root, because "At six, but I don't know the platform" fits that well, too, and only a reply that hardly answers may go. Of 101
/// replies with an answer, 64 of them with some doubt or a "no", it takes 2 for nothing.
const NOTHING_SAID: f32 = 0.022;

/// The question alone gets much `support`, and what the user wrote next tells nothing if both together get this much less. "It's
/// 14B, I found the letter" adds to it, and "What's on my calendar tomorrow?" takes away.
const SAID_NEXT: f32 = 0.05;

/// What of a stored message can answer the query.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Reads<'a> {
    /// Its own words.
    Message,
    /// It asks what the query asks, and this is what was said then: the reply, or if that says nothing, what the user wrote next.
    With(&'a str),
    /// It asks what the query asks, and nobody said anything then, or only that they don't know.
    Nothing,
}

/// The words that a message has and the query doesn't, without grammar words. They may be the answer.
fn new_words(query: &str, text: &str) -> usize {
    let (asked, said) = (fts::unicode61(query), fts::unicode61(text));
    let known: HashSet<String> = asked.iter().map(|t| fts::stem(&t.text)).collect();
    let terms = collect_terms(text, usize::MAX);
    let new = missing::words(text, terms.iter().filter(|t| !known.contains(&t.stem))).len();
    let negated = |text: &str, words: &[fts::FtsToken]| {
        words.iter().any(|t| NOT.contains(&t.text.as_str())) || text.contains("n't") || text.contains("n’t")
    };
    new + usize::from(negated(text, &said) && !negated(query, &asked))
}

/// The text as the verifier tells best whether it asks. A mark would make a question of "The meeting is on Wednesday, right?", so
/// it goes. Without one a period helps: "My name is Bob" looks like search words, and "when does the gym open." still asks.
fn unmarked(text: &str) -> String {
    match text.contains(MARKS) {
        true => text.replace(MARKS, " ").trim().into(),
        false => format!("{}.", text.trim_end_matches(|c: char| c.is_whitespace() || c == '.')),
    }
}

/// What to read of each message. The verifier knows a question from a statement, also without its mark, and a reply that says
/// something. Without a verifier, a message that may tell something is read as it is. An error when it had no time.
pub(super) fn reads<'a>(
    query: &str,
    messages: &'a [Snippet],
    speakers: &Speakers,
    verifier: Option<&dyn Verifier>,
    max_wait: Duration,
) -> Result<Vec<Reads<'a>>, &'static str> {
    let judge = |pairs: &[(&str, &str)]| match verifier {
        Some(verifier) if !pairs.is_empty() => ask(verifier, pairs, max_wait),
        _ => Ok(vec![]),
    };
    let mut asks = vec![false; messages.len()];
    let mut unsure: Vec<(usize, usize, String)> = Vec::new();
    for (i, m) in messages.iter().enumerate() {
        let text = &m.hit.text;
        // What the assistant asked is never read as an answer, but keywords find it, and with it what the user said next.
        if !speakers.reviewable.get(i).copied().unwrap_or(true) || !may_repeat(query, text) {
            continue;
        }
        match new_words(query, text) {
            0 if text.contains(MARKS) => asks[i] = true,
            new @ 0..=NEW_WORDS => unsure.push((i, new, unmarked(text))),
            _ => {}
        }
    }
    if verifier.is_some_and(|v| v.reads_intent()) {
        let pairs: Vec<(&str, &str)> = unsure.iter().map(|(_, _, text)| (text.as_str(), QueryIntent::PAIR)).collect();
        for ((i, new, _), score) in unsure.iter().zip(judge(&pairs)?) {
            asks[*i] = match QueryIntent::from_scores(&score, false) {
                QueryIntent::Browse => false,
                // Only the same search words. "locker number 218" is a note, and "final Sunday" tells whether it is on Saturday.
                QueryIntent::Label => *new == 0 && new_words(&messages[*i].hit.text, query) == 0,
                QueryIntent::Question | QueryIntent::Comparison => true,
            };
        }
    }
    let mut reads: Vec<Reads> = messages
        .iter()
        .zip(asks)
        .map(|(m, asks)| match &m.reply {
            _ if !asks => Reads::Message,
            Some(reply) => Reads::With(reply),
            None => Reads::Nothing,
        })
        .collect();
    let mut replies: Vec<(&mut Reads, &str)> = Vec::new();
    for reads in &mut reads {
        if let Reads::With(reply) = *reads {
            replies.push((reads, reply));
        }
    }
    let pairs: Vec<(&str, &str)> = replies
        .iter()
        .flat_map(|(_, reply)| [(query, *reply), (NOT_KNOWN, *reply)])
        .collect();
    let scores = judge(&pairs)?;
    for ((reads, _), [answers, not_known]) in replies.into_iter().zip(scores.as_chunks::<2>().0) {
        if answers.support < NOTHING_SAID * not_known.support.sqrt() {
            *reads = Reads::Nothing;
        }
    }
    // The user may have told the answer then. Recall returns the same start of it with the message.
    let mut later: Vec<(&mut Reads, [String; 2])> = Vec::new();
    for (reads, m) in reads.iter_mut().zip(messages) {
        if let (Reads::Nothing, Some(next)) = (*reads, m.framing.iter().find(|f| f.label == "next")) {
            *reads = Reads::With(&next.text);
            later.push((reads, [format_snippet(m), format_exchange(m, &next.text)]));
        }
    }
    let pairs: Vec<(&str, &str)> = later
        .iter()
        .flat_map(|(_, texts)| texts.iter().map(|t| (query, t.as_str())))
        .collect();
    let scores = judge(&pairs)?;
    for ((reads, _), [alone, with_next]) in later.into_iter().zip(scores.as_chunks::<2>().0) {
        if with_next.support < alone.support - SAID_NEXT {
            *reads = Reads::Nothing;
        }
    }
    Ok(reads)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_question_has_no_new_words() {
        let query = "When does the office in Porto close?";
        for text in [query, "The Porto office closes when?", "when does the Porto office close"] {
            assert_eq!(new_words(query, text), 0, "{text}");
        }
        for (query, text) in [
            ("¿A qué hora abre la ferretería?", "¿Sabes a qué hora abre la ferretería?"),
            ("Quando a Dalva volta das férias?", "Quando a Dalva volta de férias?"),
        ] {
            assert_eq!(new_words(query, text), 0, "{text}");
        }
    }

    #[test]
    fn what_may_be_the_answer_is_new() {
        for (query, text, new) in [
            ("When does the gym open?", "The gym opens at seven.", 1),
            ("Is Ana vegetarian?", "Ana is not vegetarian, is she?", 1),
            ("Is Ana vegetarian?", "Isn't Ana vegetarian?", 1),
            ("¿Cuándo es la reunión?", "La reunión es el miércoles, ¿no?", 2),
            ("鍵はどこ？", "鍵は箱の中ですか？", 1),
            ("porto office parking", "Can you look up Porto office parking for me?", 2),
            (
                "Where was I on holiday?",
                "I'm just back from Hawaii, can you recommend a photo book?",
                5,
            ),
        ] {
            assert_eq!(new_words(query, text), new, "{text}");
        }
        // Also after the 24 words that a search takes.
        let query = "What do I have to do when the heating in the old workshop fails late at night and nobody from the \
                     maintenance company answers the phone before the next morning?";
        assert_eq!(new_words(query, &format!("{query} Turn the red valve and then call Wenzel.")), 5);
    }

    #[test]
    fn a_mark_goes_and_a_statement_gets_its_period() {
        assert_eq!(
            unmarked("The meeting is on Wednesday, right?"),
            "The meeting is on Wednesday, right"
        );
        assert_eq!(unmarked("¿Dónde está la llave?"), "Dónde está la llave");
        assert_eq!(unmarked("My name is Bob"), "My name is Bob.");
        assert_eq!(unmarked("My name is Bob. "), "My name is Bob.");
    }
}
