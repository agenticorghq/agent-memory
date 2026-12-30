//! From what was said to what is remembered, in the speaker's own words.
//!
//! A small model chooses well and writes badly: asked to write down the facts of a conversation it
//! drops most, blurs some and invents a few. So it is only asked, sentence by sentence, whether the
//! sentence is worth keeping and whether it leans on what was said before ("she starts on Monday").
//! What is kept is quoted. A leaning sentence is quoted together with the ones it leans on.
//!
//! Somebody else's text that a speaker passes on (a forwarded mail, a pasted notice) is not something
//! the speaker stated, so it makes no memory. It stays in the episode it came in.

use std::collections::BTreeSet;
use std::ops::Range;

use crate::ports::{Reading, Said};

/// How many sentences back, by the same speaker, a quote may reach for what it leans on.
const REACH: usize = 3;
/// Longer than this is pasted text, not a sentence somebody said.
pub(crate) const MAX_SENTENCE_CHARS: usize = 400;
/// Titles of more than two letters.
const TITLES: [&str; 6] = ["Mrs", "Prof", "Sra", "Srta", "Dra", "Eng"];
/// A quote stops growing here.
pub(super) const MAX_QUOTE_CHARS: usize = 600;

const OPENING_QUOTES: [char; 5] = ['"', '“', '«', '„', '\''];

/// Something a speaker said, and the turn they said it in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sentence {
    pub turn: u32,
    /// `user` or `assistant`: what the curator is told about who speaks. It learned to read with these.
    pub role: String,
    /// Tells the speakers apart, for nobody to read.
    pub speaker: String,
    pub text: String,
}

/// A memory in the making: one speaker's words, and the turns they come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quote {
    pub speaker: String,
    pub text: String,
    pub turns: Vec<u32>,
    /// A user says in it how the agent should work from now on.
    pub wish: bool,
    /// The last sentence in it.
    last: usize,
}

/// Splits a text after `.`, `!`, `?` or `…` and a space, and at line ends. A full stop does not split
/// after an initial, a title (`Dr.`, `Mrs.`) or the number of a list item. A colon splits before a quote:
/// from there on somebody else may be speaking. Every part has a word in it.
pub(crate) fn parts(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let mut start = 0;
        let mut add = |start: usize, end: usize| {
            let part = &line[start..end];
            let from = at + start + part.len() - part.trim_start().len();
            if part.chars().any(char::is_alphanumeric) {
                out.push(from..from + part.trim().len());
            }
        };
        for (i, space) in line.match_indices(char::is_whitespace) {
            let before = line[..i].trim_end_matches(['"', '\'', ')', ']', '”', '’', '»']);
            let ends = match before.chars().next_back() {
                Some('!' | '?' | '…' | '。' | '！' | '？') => true,
                Some('.') => {
                    let word = before
                        .trim_end_matches('.')
                        .rsplit(|c: char| !c.is_alphanumeric())
                        .next()
                        .unwrap_or("");
                    let short = match word.chars().count() {
                        1 => word.chars().all(char::is_alphabetic),
                        2 => word.starts_with(char::is_uppercase),
                        _ => TITLES.contains(&word),
                    };
                    !short && line[start..i].contains(char::is_alphabetic)
                }
                Some(':') => line[i + space.len()..].starts_with(OPENING_QUOTES),
                _ => false,
            };
            if ends {
                add(start, i);
                start = i + space.len();
            }
        }
        add(start, line.len());
        at += line.len();
    }
    out
}

/// The sentences of a turn ([`parts`]), without pasted text.
pub fn sentences(turn: u32, role: &str, speaker: &str, text: &str) -> Vec<Sentence> {
    let said = parts(text).into_iter().map(|part| &text[part]);
    said.filter(|part| part.chars().count() <= MAX_SENTENCE_CHARS)
        .map(|part| Sentence {
            turn,
            role: role.into(),
            speaker: speaker.into(),
            text: part.into(),
        })
        .collect()
}

/// The sentences as the curator reads them.
pub fn said(sentences: &[Sentence]) -> Vec<Said<'_>> {
    sentences
        .iter()
        .map(|s| Said {
            speaker: &s.role,
            text: &s.text,
        })
        .collect()
}

/// Quotes what is worth keeping of the speakers' own words. A kept sentence that leans on one already
/// quoted joins that quote; one that leans on something not kept brings it along.
pub fn quotes(sentences: &[Sentence], readings: &[Reading]) -> Vec<Quote> {
    let mut out: Vec<Quote> = Vec::new();
    let own = |i: &usize| !readings[*i].quoted;
    // Orders in a pasted text would hold in every later conversation, and seldom is all of it recognized. So a turn with
    // some of it tells no wish at all.
    let quoting: BTreeSet<u32> = sentences
        .iter()
        .zip(readings)
        .filter(|(_, r)| r.quoted)
        .map(|(s, _)| s.turn)
        .collect();
    for (i, (s, r)) in sentences.iter().zip(readings).enumerate().filter(|(i, (_, r))| r.keep && own(i)) {
        let mut parts = vec![i];
        let mut joined = None;
        if r.leans {
            let earlier: Vec<usize> = (0..i)
                .rev()
                .filter(|&j| sentences[j].speaker == s.speaker && own(&j))
                .take(REACH)
                .collect();
            joined = earlier.iter().find_map(|&j| out.iter().position(|q| q.last == j));
            if joined.is_none() {
                let anchor = earlier.iter().position(|&j| !readings[j].leans).map_or(earlier.len(), |n| n + 1);
                parts.extend(&earlier[..anchor]);
                parts.reverse();
            }
        }
        let room = |q: &usize| out[*q].text.chars().count() + s.text.chars().count() < MAX_QUOTE_CHARS;
        let mut quote = match joined.filter(room) {
            Some(q) => out.remove(q),
            None => Quote {
                speaker: s.speaker.clone(),
                text: String::new(),
                turns: vec![],
                wish: false,
                last: i,
            },
        };
        parts.iter().for_each(|&j| quote.add(&sentences[j]));
        quote.wish |= r.wish && !quoting.contains(&s.turn);
        quote.last = i;
        out.push(quote);
    }
    out
}

impl Quote {
    fn add(&mut self, s: &Sentence) {
        if self.text.ends_with(char::is_alphanumeric) {
            self.text.push('.');
        }
        if !self.text.is_empty() {
            self.text.push(' ');
        }
        self.text.push_str(&s.text);
        if self.turns.last() != Some(&s.turn) {
            self.turns.push(s.turn);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(text: &str) -> Vec<String> {
        sentences(1, "user", "user", text).into_iter().map(|s| s.text).collect()
    }

    /// Turns of one speaker, each sentence with its marks: `+` keep, `<` leans, `"` quoted, `!` wish.
    fn quoted(turns: &[&[(&str, &str)]]) -> Vec<(String, Vec<u32>)> {
        let (mut said, mut readings) = (vec![], vec![]);
        for (turn, parts) in turns.iter().enumerate() {
            for (marks, text) in *parts {
                said.extend(sentences(turn as u32, "user", "user", text));
                readings.push(Reading {
                    keep: marks.contains('+'),
                    leans: marks.contains('<'),
                    quoted: marks.contains('"'),
                    wish: marks.contains('!'),
                });
            }
        }
        assert_eq!(said.len(), readings.len());
        quotes(&said, &readings).into_iter().map(|q| (q.text, q.turns)).collect()
    }

    #[test]
    fn a_turn_splits_into_sentences() {
        assert_eq!(
            split("It works! Ship it to staging. (Not today.) ok?"),
            ["It works!", "Ship it to staging.", "(Not today.)", "ok?"]
        );
        assert_eq!(split("one line\n\n- a second one"), ["one line", "- a second one"]);
        assert_eq!(
            split("We meet Dr. Osei at 7.30. ¿Vienes? Sí."),
            ["We meet Dr. Osei at 7.30.", "¿Vienes?", "Sí."]
        );
        assert_eq!(
            split("1. Stop it.\n2. Start it at 9. Then wait for us. Ok"),
            ["1. Stop it.", "2. Start it at 9.", "Then wait for us.", "Ok"]
        );
        assert_eq!(
            split("Ivo wrote: \"I moved it. Don't tell Tilda.\" The file is called \"Plan B\". Mira: “no”"),
            [
                "Ivo wrote:",
                "\"I moved it.",
                "Don't tell Tilda.\"",
                "The file is called \"Plan B\".",
                "Mira:",
                "“no”"
            ],
            "somebody else begins to speak"
        );
        // A deleted sentence is no part of the next one.
        assert_eq!(split("[…] She turns 30. […] ok"), ["She turns 30.", "ok"]);
        assert!(split(" ... \n!! ").is_empty());
        assert!(split(&"x".repeat(500)).is_empty(), "pasted text");
    }

    #[test]
    fn a_leaning_sentence_is_quoted_with_what_it_leans_on() {
        let got = quoted(&[
            &[("", "Help me with a present for my aunt Olga")],
            &[("<", "She is hard to please."), ("+<", "She collects stamps.")],
        ]);
        let want = "Help me with a present for my aunt Olga. She is hard to please. She collects stamps.";
        assert_eq!(got, [(want.to_string(), vec![0, 1])]);
    }

    #[test]
    fn a_sentence_that_leans_on_a_quote_joins_it() {
        let got = quoted(&[
            &[("+", "We hired Bao."), ("+", "Rent is due on the 3rd."), ("", "Nice!")],
            &[("+<", "It went up.")],
        ]);
        let texts: Vec<&str> = got.iter().map(|q| q.0.as_str()).collect();
        assert_eq!(
            texts,
            ["We hired Bao.", "Rent is due on the 3rd. It went up."],
            "the last thing worth keeping"
        );
        let got = quoted(&[
            &[("+", "We hired Bao.")],
            &[("+<", "He starts in May.")],
            &[("+<", "He is a welder.")],
        ]);
        assert_eq!(
            got,
            [("We hired Bao. He starts in May. He is a welder.".to_string(), vec![0, 1, 2])]
        );
    }

    #[test]
    fn somebody_elses_text_makes_no_quote_and_is_not_leaned_on() {
        let got = quoted(&[&[
            ("", "The landlord wrote:"),
            ("+\"", "The lift is out of order."),
            ("+<", "I'll take the stairs."),
        ]]);
        assert_eq!(got, [("The landlord wrote: I'll take the stairs.".to_string(), vec![0])]);
    }

    #[test]
    fn nothing_worth_keeping_gives_no_quotes() {
        assert!(quoted(&[&[("", "Hello!"), ("<", "How is she?")]]).is_empty());
    }
}
