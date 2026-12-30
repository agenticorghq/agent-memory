//! What a list says without the items that the news names.
//!
//! `The tour goes through Ghent, Bruges and Antwerp`, and `We took Bruges out of the tour`: the rest is `The tour goes through
//! Ghent and Antwerp`. Only words go, none is made up. Nothing here knows whether the news takes something away: `It only goes
//! through Bruges now` names the same item. That is for a model to say, which is shown the rest.
//!
//! An item is what stands between two separators (commas, semicolons, "and"). It can have any length, and commas and "and"s of
//! its own if the news has the words on both sides of them. Only the first item has to be told from the words before the list:
//! there it counts which words the news has in the same order.
//!
//! A wrong rest would be a memory that nobody told, so there is one only where the words show a list: it ends with "and" and the
//! last item, stands behind words of its own, and all its items are of one kind. Of 403,000 pairs of memories from long talks
//! that leaves 500. All others are left as they are, for the news to go before them.

use std::ops::Range;

use super::split::{leans_back, mask, statements, states_something, FILLER, NON_STANDALONE_OPENERS, RELATIONAL_LEADERS};
use crate::model::feedback::STOP;

/// A memory without what the news names.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::pipeline) struct Rest {
    pub text: String,
    /// The other half: nothing but what the news names. Where the first item stays, the words before the list are a guess.
    pub named: String,
}

/// The words for "and" that join the last item of a list, in the languages the models were tried with.
const JOINING: &[&str] = &["and", "y", "e", "und", "et"];
/// Words that belong to the item behind them and say nothing.
#[rustfmt::skip]
const ARTICLES: &[&str] = &[
    "a", "an", "the", "our", "my", "your", "their", "his", "her", "un", "una", "unos", "unas", "el", "la", "los", "las", "um", "uma", "o",
    "os", "as", "der", "die", "das", "den", "dem", "ein", "eine", "einen", "einem", "einer", "le", "les", "une", "des",
];
/// Words that an item can't be taken from alone: "a jar of onions", "Maria da Silva", "such as onions".
const OPEN: &[&str] = &["of", "de", "del", "da", "do", "dos", "du", "di", "von", "van", "such"];
/// With these a statement begins, and no item: "I've sold the boat".
#[rustfmt::skip]
const SUBJECTS: &[&str] = &[
    "i", "we", "he", "she", "they", "yo", "nosotros", "eu", "nós", "ich", "wir", "je", "j", "nous",
];
const QUOTES: &[char] = &['"', '“', '«', '\'', '‘', '„'];
/// How much of an item the news must have to name it.
const NAMED: f32 = 0.6;

impl Rest {
    /// Whether `left`, what other news has left of the list since, says nothing but what is named. `None` if it doesn't say
    /// what is named at all.
    pub fn is_all_of(&self, left: &str) -> Option<bool> {
        let keys = |text: &str| -> Vec<String> { words(text).into_iter().filter(|w| !w.small).map(|w| w.key).collect() };
        let (stays, named, left) = (keys(&self.text), keys(&self.named), keys(left));
        let still = named.iter().any(|w| !stays.contains(w) && left.contains(w));
        still.then(|| left.iter().all(|w| named.contains(w)))
    }
}

#[derive(Debug)]
struct Word {
    at: Range<usize>,
    key: String,
    article: bool,
    /// Says nothing alone: "of", "were".
    small: bool,
    /// The news has it, next to the same words.
    named: bool,
}

fn is_article(word: &str) -> bool {
    ARTICLES.contains(&word.to_lowercase().as_str())
}

/// The words of `text`: letters and digits, and what stands between two of them without a space ("v2.1", "R&D", "40,000").
fn words(text: &str) -> Vec<Word> {
    let mut ranges = Vec::new();
    let mut start = None;
    for (i, c) in text.char_indices() {
        let next = text[i + c.len_utf8()..].chars().next();
        let inside = c.is_alphanumeric() || (start.is_some() && "-.,'’&/".contains(c) && next.is_some_and(char::is_alphanumeric));
        if !inside {
            ranges.extend(start.take().map(|from| from..i));
        } else if start.is_none() {
            start = Some(i);
        }
    }
    ranges.extend(start.map(|from| from..text.len()));

    let mut after_number = false;
    let mut out = Vec::with_capacity(ranges.len());
    for (i, at) in ranges.iter().enumerate() {
        let word = &text[at.clone()];
        let key = word.to_lowercase();
        let article = is_article(word);
        // Most languages have their prepositions among the shortest words. The last word of an item is none.
        let goes_on = ranges.get(i + 1).is_some_and(|next| text[at.end..next.start].trim().is_empty());
        let short = goes_on && key.chars().count() <= 3 && !word.contains(|c: char| c.is_uppercase() || c.is_ascii_digit());
        // What a number counts says as little as the number itself: "40,000 euros".
        let number = !word.contains(char::is_alphabetic);
        let counted = std::mem::replace(&mut after_number, number);
        // "I've" is "I", and "that's" is "that".
        let stem = key.split(['\'', '’']).next().unwrap_or(&key);
        // The "IT" of a team is none of them.
        let letters = word.len() > 1 && word.chars().all(char::is_uppercase);
        let filler = !letters && [&key, stem].iter().any(|w| STOP.contains(w) || FILLER.contains(w));
        let small = article || short || counted || filler;
        out.push(Word {
            at: at.clone(),
            key,
            article,
            small,
            named: false,
        });
    }
    out
}

/// Whether two words are forms of the same one: "address" and "addressing", "handle" and "handles". "web-1" is no form of "web-2".
fn alike(a: &str, b: &str) -> bool {
    if [a, b].iter().any(|w| w.contains(|c: char| c.is_ascii_digit())) {
        return a == b;
    }
    let shared = a.chars().zip(b.chars()).take_while(|(a, b)| a == b).count();
    a == b || (shared >= 4 && shared * 10 >= a.chars().count().max(b.chars().count()) * 6)
}

/// Marks the words of `older` that `news` has too, in the longest runs that both have: after "Chief Operating Officer" the
/// "Chief Financial Officer" is not half named. A small word counts only within a run.
fn mark(older: &mut [Word], news: &[Word]) {
    let news: Vec<&Word> = news.iter().filter(|w| !w.article).collect();
    let own: Vec<usize> = (0..older.len()).filter(|&i| !older[i].article).collect();
    let mut runs = Vec::new();
    let mut longest = vec![0; news.len()];
    for i in 0..own.len() {
        for j in 0..news.len() {
            let mut run = own[i..]
                .iter()
                .zip(&news[j..])
                .take_while(|(&o, n)| alike(&older[o].key, &n.key))
                .count();
            while run > 0 && older[own[i + run - 1]].small {
                run -= 1;
            }
            if run == 0 || older[own[i]].small {
                continue;
            }
            runs.push((i, j, run));
            for best in &mut longest[j..j + run] {
                *best = run.max(*best);
            }
        }
    }
    for (i, j, run) in runs {
        if longest[j..j + run].contains(&run) {
            for word in &mut older[own[i]..=own[i + run - 1]] {
                word.named = true;
            }
        }
    }
}

/// How much of `words` the news has, going by those that say something.
fn share(words: &[Word]) -> f32 {
    let telling: Vec<&Word> = words.iter().filter(|w| !w.small).collect();
    telling.iter().filter(|w| w.named).count() as f32 / telling.len().max(1) as f32
}

/// What stands between two separators, and the one behind it.
struct Piece {
    text: Range<usize>,
    then: Range<usize>,
    /// Whether that is an "and".
    joined: bool,
}

/// `sentence` between its commas, semicolons and "and"s. What stands in brackets or quotes stays whole.
fn pieces(sentence: &str) -> Vec<Piece> {
    let masked = mask(sentence);
    // Spanish "y" is a word of another kind in French: "il y a", "on y vend".
    let words: Vec<String> = masked.split_whitespace().map(str::to_lowercase).collect();
    let il = |w: &String| w.rsplit(['\'', '’']).next() == Some("il");
    let french = words.iter().any(|w| w == "et") || words.windows(2).any(|w| w[1] == "y" && il(&w[0]));
    let mut separators: Vec<(Range<usize>, bool)> = Vec::new();
    let mut at = 0;
    for token in masked.split_inclusive(char::is_whitespace) {
        let word = token.trim_end();
        if at > 0 && JOINING.contains(&word) && !(word == "y" && french) {
            match separators.last_mut().filter(|(sep, _)| sep.end == at) {
                Some((sep, joined)) => (sep.end, *joined) = (at + token.len(), true),
                None => separators.push((masked[..at].trim_end().len()..at + token.len(), true)),
            }
        } else if word.ends_with([',', ';']) && word.len() < token.len() {
            separators.push((at + word.len() - 1..at + token.len(), false));
        }
        at += token.len();
    }
    // In "milk, salt and pepper, and rice" the last item has a comma of its own, so any other "and" is within one.
    let bare = |sep: &Range<usize>| !masked[sep.clone()].starts_with([',', ';']);
    if separators.iter().rfind(|(sep, _)| !bare(sep)).is_some_and(|(_, joined)| *joined) {
        separators.retain(|(sep, _)| !bare(sep));
    }
    let mut out = Vec::new();
    let mut start = 0;
    for (then, joined) in separators {
        out.push(Piece {
            text: start..then.start,
            then: then.clone(),
            joined,
        });
        start = then.end;
    }
    out.push(Piece {
        text: start..sentence.len(),
        then: sentence.len()..sentence.len(),
        joined: false,
    });
    out
}

/// Where the first item begins, if the news names it: at the named words that end the piece.
fn first_item(words: &[Word]) -> Option<usize> {
    let telling = words.iter().rposition(|w| !w.small).filter(|&i| words[i].named)?;
    Some(words[..telling].iter().rposition(|w| !w.named && !w.article).map_or(0, |i| i + 1))
}

/// Where the word at `at` begins with the quote before it.
fn with_quote(text: &str, at: usize) -> usize {
    text[..at]
        .chars()
        .next_back()
        .filter(|c| QUOTES.contains(c))
        .map_or(at, |c| at - c.len_utf8())
}

/// Whether `item` is a name, with or without an article, or something in quotes. "Head of Sales" is none: it may say who the name
/// before it is.
fn is_name(item: &str) -> bool {
    let words = item.split(|c: char| c.is_whitespace() || "()-/".contains(c));
    let mut telling = words.filter(|w| w.contains(char::is_alphanumeric) && !is_article(w) && !JOINING.contains(w));
    item.starts_with(QUOTES) || telling.all(|w| !w.starts_with(char::is_lowercase))
}

fn has_article(item: &str) -> bool {
    item.split_whitespace().next().is_some_and(is_article)
}

fn is_one_word(item: &str) -> bool {
    item.split_whitespace().filter(|w| !is_article(w)).count() == 1
}

/// Whether two items can stand in one list: both are names, or neither is, or both have an article.
fn of_a_kind(a: &str, b: &str) -> bool {
    is_name(a) == is_name(b) || (has_article(a) && has_article(b))
}

/// Whether two items that can stand in one list are built in the same way, too: they begin with an article, the same word or the same
/// form of a word ("presenting", "highlighting"), or have their small words at the same places. Names and single words need not.
fn built_alike(a: &str, b: &str) -> bool {
    let bare = |text: &'_ str| -> Vec<String> { text.split_whitespace().filter(|w| !is_article(w)).map(String::from).collect() };
    let (words, others) = (bare(a), bare(b));
    let (Some(first), Some(other)) = (words.first(), others.first()) else {
        return false;
    };
    let ending = |w: &str| w.chars().rev().take(3).collect::<String>();
    let form = first.chars().count() > 5 && ending(first) == ending(other);
    // "trout with almonds", "tart with lemon"
    let small = |text: &str| -> Vec<bool> { self::words(text).iter().map(|w| w.small).collect() };
    let built = small(a) == small(b) && small(a).contains(&true);
    built || is_name(a) || (is_one_word(a) && is_one_word(b)) || first == other || form || (has_article(a) && has_article(b))
}

/// `sentence` without the items that `news` names. `None` if it is no list, if all of it or nothing is named, and where the words
/// don't tell for sure where the items begin and end. All items have to be of one kind for that, and the list has to stand behind
/// words of its own ("The tour goes through").
fn without_items(sentence: &str, news: &[Word]) -> Option<Rest> {
    let pieces = pieces(sentence);
    let last = pieces.len() - 1;
    // The "and" stands before the last item. In "Ana Ruiz, Head of Sales, and Ben Ito, Gate 4" the last piece is no item.
    if last == 0 || !pieces[last - 1].joined {
        return None;
    }
    let mut all = words(sentence);
    mark(&mut all, news);
    let words: Vec<&[Word]> = pieces
        .iter()
        .map(|p| {
            let index = |at: usize| all.partition_point(|w| w.at.start < at);
            &all[index(p.text.start)..index(p.text.end)]
        })
        .collect();
    if words.iter().any(|w| w.is_empty()) {
        return None;
    }
    // The words before the list end where the first item begins. The last one goes on to the end of the sentence.
    let mut items: Vec<Range<usize>> = pieces.iter().map(|p| p.text.clone()).collect();
    let end = sentence.trim_end_matches(['.', '!']).len();
    items[last].end = end;
    let mut named: Vec<bool> = words.iter().map(|w| share(w) >= NAMED).collect();
    let first = first_item(words[0]);
    named[0] = first.is_some();
    let head = &words[0][..first.unwrap_or(words[0].len())];
    if let Some(at) = first {
        items[0].start = with_quote(sentence, words[0][at].at.start);
    }
    // "Ruiz cancelled" doesn't name all of "Ana Ruiz".
    let capital = |w: &Word| sentence[w.at.clone()].starts_with(char::is_uppercase);
    if named[0] && head.len() > 1 && capital(&head[head.len() - 1]) && capital(&words[0][head.len()]) {
        return None;
    }
    let (gone, kept): (Vec<usize>, Vec<usize>) = (0..=last).partition(|&i| named[i]);
    if gone.is_empty() || kept.is_empty() {
        return None;
    }

    // The list has words of its own before it: a noun or a verb, and without the first item another word than that. They count
    // nothing ("3 dogs: Rex, Fido and Bo") and bind no two items ("between Ghent and Antwerp").
    let telling = head.iter().filter(|w| !w.small).count();
    let binds = |w: &Word| RELATIONAL_LEADERS.contains(&w.key.as_str()) || w.key.starts_with(|c: char| c.is_ascii_digit());
    let ends_open = head.last().is_some_and(|w| OPEN.contains(&w.key.as_str()));
    if telling < 2 - usize::from(named[0]) || head.iter().take_while(|w| !w.named || named[0]).any(binds) || named[0] && ends_open {
        return None;
    }
    // All items are of one kind. (What goes together may be one item with an "and" in it.) Of the first one only the end is known:
    // it begins at the first word that fits. If it goes, the news alone says where, so the next one has to be built like it.
    let item = |i: usize| &sentence[items[i].clone()];
    let first_kept = kept[0];
    // Unless a colon shows it: "Left to do: call Mia".
    let shown = sentence[..items[0].start].trim_end().ends_with(':');
    let mut begins = guess_head(words[0]);
    for &i in gone.iter().filter(|&&i| i == 0 || !named[i - 1]) {
        for &k in &kept {
            // "to plant trees and to mend the fence"
            let repeats = without_repeat(&sentence[..items[0].start], item(k)) != item(k);
            let sure = |kept: &str| i > 0 || k != first_kept || shown || repeats || built_alike(item(0), kept);
            let fits = |kept: &&str| of_a_kind(item(i), kept) && sure(kept);
            let like = match k {
                0 => words[0][1..]
                    .iter()
                    .map(|w| &sentence[with_quote(sentence, w.at.start)..items[0].end])
                    .find(fits)?,
                _ => Some(item(k)).filter(fits)?,
            };
            if k == 0 && is_name(like) {
                begins = items[0].end - like.len();
            }
        }
    }
    // "while" and "but" begin no item, but "to" may where the first item has it too. "When" and "on" begin no list.
    let key_in = |w: &Word, list: &[&str]| list.contains(&w.key.split(['\'', '’']).next().unwrap_or(&w.key));
    let opens = |w: &Word| key_in(w, NON_STANDALONE_OPENERS) || key_in(w, SUBJECTS);
    let repeated = |w: &Word| words[0].iter().any(|other| other.key == w.key);
    if key_in(&words[0][0], NON_STANDALONE_OPENERS) || words[1..].iter().any(|item| opens(&item[0]) && !repeated(&item[0])) {
        return None;
    }
    // In "A, B and C" the first may be no item ("In my free time, I play guitar and piano"), or the second may go on after the "and"
    // ("We grow herbs, sharing them with friends and neighbors"). So the second has to be built like the last, or be short and
    // built like the first.
    let bare = |i: usize| sentence[pieces[i].then.clone()].starts_with(' ');
    let like_first = |i: usize| {
        let mut ends = words[0].iter().map(|w| &sentence[with_quote(sentence, w.at.start)..items[0].end]);
        item(i).split_whitespace().count() <= 3 && ends.any(|end| built_alike(item(i), end))
    };
    let strange = |i: usize| !bare(i - 1) && !built_alike(item(i), item(last)) && !like_first(i);
    if bare(last - 1) && (1..last).any(strange) {
        return None;
    }

    // The "and" goes before what is the last item now.
    let list = |head: &str, items: &[usize]| {
        let mut text = head.to_string();
        for (n, &i) in items.iter().enumerate() {
            text.push_str(if n == 0 { without_repeat(head, item(i)) } else { item(i) });
            let and = &sentence[pieces[last - 1].then.clone()];
            text.push_str(match items.len() - n - 1 {
                0 => &sentence[end..],
                1 if items.len() == 2 => and.trim_start_matches(','),
                1 => and,
                _ => ", ",
            });
        }
        text
    };
    let whole = &sentence[..items[0].start];
    let text = list(if named[0] { whole } else { "" }, &kept);
    let only = list(if named[0] { whole } else { &sentence[..begins] }, &gone);
    Some(Rest { text, named: only })
}

/// Where the words before the list probably end: behind the last small word, or before the last one.
fn guess_head(words: &[Word]) -> usize {
    let last = words.len() - 1;
    let small = words[..last].iter().rposition(|w| w.small && !w.article);
    words[small.map_or(last, |i| i + 1)].at.start
}

/// `item` without the word that `before` ends with already: "to Ghent, to Bruges".
fn without_repeat<'a>(before: &str, item: &'a str) -> &'a str {
    let word = item.split_whitespace().next().unwrap_or("");
    match before.split_whitespace().last() {
        Some(last) if last == word => item[word.len()..].trim_start(),
        _ => item,
    }
}

/// `older` without what `news` names in its sentence or clause `part`; `others` says whether it has more of them. `None` if
/// nothing or everything is named, or if the rest would go on to say what is named.
pub(super) fn rest(news: &str, older: &str, part: &str, others: bool) -> Option<Rest> {
    let news = words(news);
    let at = older.find(part)?;
    let (before, after) = (&older[..at], &older[at + part.len()..]);
    let mut rest = match without_items(part, &news) {
        Some(rest) => Rest {
            text: format!("{before}{}{after}", rest.text),
            ..rest
        },
        None if others && !statements(older).iter().all(|other| stands_apart(part, other)) => return None,
        None if others => without_part(part, before, after, &news)?,
        None => return None,
    };
    // The news may not have a name that is still said: "Ben sweeps the hall and Ben waters the ferns".
    let telling = |text: &str| -> Vec<Word> {
        let mut words = words(text);
        mark(&mut words, &news);
        words.retain(|w| w.named && !w.small);
        words
    };
    let stays = telling(&rest.text);
    let said_again = telling(&rest.named).iter().all(|w| stays.iter().any(|k| k.key == w.key));
    // "The panel is Ana and Ben. He brings the projector."
    if said_again || leans_back(after) || !states_something(&rest.text) {
        return None;
    }
    if older.starts_with(char::is_uppercase) {
        let mut chars = rest.text.chars();
        rest.text = chars.next()?.to_uppercase().chain(chars).collect();
    }
    Some(rest)
}

/// Whether one of two statements can go without the other, since both are built alike: "I water the ferns. I feed the orchid." After
/// "I love opera; the costumes are a delight" nobody knows what the second is about without the first.
fn stands_apart(part: &str, other: &str) -> bool {
    let label = |text: &str| text.contains(": ");
    let bare = |text: &str| -> Vec<Word> { words(without_label(text)).into_iter().filter(|w| !w.article).collect() };
    let (a, b) = (bare(part), bare(other));
    let same_first = a.first().zip(b.first()).is_some_and(|(a, b)| a.key == b.key);
    !states_something(without_label(other))
        || (label(part) && label(other))
        || same_first
        || a.iter().map(|w| w.small).eq(b.iter().map(|w| w.small))
}

fn without_label(text: &str) -> &str {
    text.split_once(": ").map_or(text, |(_, said)| said)
}

/// Takes a whole sentence or clause away.
fn without_part(part: &str, before: &str, after: &str, news: &[Word]) -> Option<Rest> {
    let mut gone = words(part);
    mark(&mut gone, news);
    // Clauses lean on each other in the middle, too: "I like Porto; I could spend a year in it".
    let next = after.strip_prefix(';').and_then(|after| after.split(['.', ';', '!']).next());
    let leaning = next.is_some_and(|clause| clause.split_whitespace().any(leans_back));
    let after = after.trim_start_matches([';', ' ', '\n']);
    // A sentence that leans on this one would speak of something else, and a name that is still said stands there for the old
    // value, too.
    let kept = words(&format!("{before} {after}"));
    let names = |w: &&Word| w.named && part[w.at.clone()].contains(|c: char| c.is_uppercase() || c.is_ascii_digit());
    let leans = leaning || leans_back(after) || (after.is_empty() && leans_back(before));
    if leans || gone.iter().filter(names).any(|w| kept.iter().any(|k| k.key == w.key)) {
        return None;
    }
    let between = if before.ends_with('\n') { "\n" } else { " " };
    let before = before.trim_end();
    let text = match after {
        "" => before.trim_end_matches(';').to_string(),
        _ if before.is_empty() => after.to_string(),
        _ => format!("{before}{between}{after}"),
    };
    Some(Rest {
        text,
        named: part.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::super::rest;

    fn left(news: &str, older: &str) -> Option<String> {
        rest(news, older).map(|rest| rest.text)
    }

    #[test]
    fn the_named_item_goes_wherever_it_stands() {
        let shelf = "The top shelf holds Dune, Emma, and Middlemarch.";
        for (news, text) in [
            ("I lent Dune to a friend.", "The top shelf holds Emma and Middlemarch."),
            ("I lent Emma to a friend.", "The top shelf holds Dune and Middlemarch."),
            ("I lent Middlemarch to a friend.", "The top shelf holds Dune and Emma."),
            ("I lent Dune and Emma to a friend.", "The top shelf holds Middlemarch."),
        ] {
            assert_eq!(left(news, shelf), Some(text.into()), "{news}");
        }
    }

    #[test]
    fn an_item_can_be_long_and_have_separators_in_it() {
        for (older, news, text) in [
            (
                "The leaflet explains how to bleed a radiator without soaking the carpet, how to read the gas and water meters, and how to \
                 call a plumber at night.",
                "How to read the gas and water meters was cut from the leaflet.",
                "The leaflet explains how to bleed a radiator without soaking the carpet and how to call a plumber at night.",
            ),
            (
                "Left to do in the hut: Mia to order new slats for both bunk beds, sweeping the chimney, and a second key for the neighbor.",
                "Cross out \"Mia to order new slats for both bunk beds\", it's done.",
                "Left to do in the hut: sweeping the chimney and a second key for the neighbor.",
            ),
            (
                "The menu is soup of the day, trout with almonds and tart with lemon.",
                "No trout with almonds, please.",
                "The menu is soup of the day and tart with lemon.",
            ),
            (
                "Bring Nils Aune (Sales, North) and Ada Berg (Stores).",
                "Nils Aune (Sales, North) can't come.",
                "Bring Ada Berg (Stores).",
            ),
        ] {
            assert_eq!(left(news, older), Some(text.into()), "{news}");
        }
    }

    #[test]
    fn other_languages() {
        for (older, news, text) in [
            (
                "En la caja hay clavos, tornillos y una lima.",
                "Tiré la lima de la caja.",
                "En la caja hay clavos y tornillos.",
            ),
            (
                "A loja abre à segunda, à quarta e à sexta.",
                "A loja já não abre à quarta.",
                "A loja abre à segunda e à sexta.",
            ),
            (
                "Im Korb liegen Birnen, Quitten und Trauben.",
                "Die Quitten sind aufgegessen.",
                "Im Korb liegen Birnen und Trauben.",
            ),
            (
                "Le car passe par Nantes, Rezé et Clisson.",
                "Le car ne passe plus par Clisson.",
                "Le car passe par Nantes et Rezé.",
            ),
            (
                "Dans le garage il y a un vélo, des skis et une vieille luge.",
                "J'ai donné la vieille luge du garage.",
                "Dans le garage il y a un vélo et des skis.",
            ),
            (
                "Au marché on y vend du miel, des pommes et des œufs.",
                "Les œufs, c'est fini au marché.",
                "Au marché on y vend du miel et des pommes.",
            ),
            (
                "En la maceta grande crecen menta, romero, perejil y tomillo.",
                "El romero de la maceta grande se secó.",
                "En la maceta grande crecen menta, perejil y tomillo.",
            ),
        ] {
            assert_eq!(left(news, older), Some(text.into()), "{news}");
        }
    }

    #[test]
    fn a_sentence_of_several_goes_whole() {
        let duties = "I run the Tuesday standup. I own the release notes.";
        let text = "I own the release notes.";
        assert_eq!(left("Jonas runs the Tuesday standup now.", duties), Some(text.into()));
        // "It" would be another one without the first sentence.
        assert_eq!(
            left("Sold the kayak.", "The kayak is in the shed. The tent is in the loft. It leaks."),
            Some("The tent is in the loft. It leaks.".into())
        );
        assert_eq!(
            left("The tent is sold.", "The kayak is in the shed. The tent is in the loft. It leaks."),
            None
        );
    }

    #[test]
    fn where_the_list_begins_must_be_certain() {
        assert_eq!(left("She left Acme.", "She works at Acme and lives in a houseboat."), None);
        assert_eq!(
            left("Ana Ruiz left.", "The keys are with Ana Ruiz, head of sales, and Ben Ito."),
            None
        );
    }

    #[test]
    fn numbered_names_are_different() {
        let older = "The load balancer serves web-1, web-2 and cache.";
        let text = "The load balancer serves web-1 and cache.";
        assert_eq!(left("web-2 was decommissioned.", older), Some(text.into()));
    }

    #[test]
    fn what_may_say_something_else_is_no_memory() {
        for (older, news) in [
            // What stands before the first comma is no item.
            ("On Friday, Ana and Ben fly to Rome.", "Ben can't come."),
            ("The ferry runs between Ghent and Antwerp.", "Antwerp has closed its port."),
            ("We have 3 dogs: Rex, Fido and Bo.", "Fido died."),
            ("The panel is Ana and Ben. He brings the projector.", "Ben has left the panel."),
            ("After lunch, Marta calls Ana and Ben.", "Ben can't talk today."),
            ("After lunch, call Ana and Ben Ito.", "Ben Ito can't talk today."),
            ("In June, the tour visits Ghent and Antwerp.", "The tour no longer visits Ghent."),
            ("On Fridays, Marta visits Ana and Ben.", "Marta doesn't visit Ana any more."),
            ("After lunch, Marta calls Ana, Ben and Cleo.", "Marta won't call Ana."),
            ("I'm meeting Ana, Ben and Cleo tomorrow.", "No Cleo tomorrow, sorry."),
            // The list ends somewhere before the end of the sentence.
            (
                "Ask Priya, Tom and Lena to the summer party.",
                "Lena can't come to the summer party.",
            ),
            ("We keep milk, eggs and butter in the cellar.", "The butter is gone."),
            ("In my free time, I play guitar and piano.", "I sold my piano."),
            ("When I travel for work, my mother takes the dog and the cat.", "The cat died."),
            // The news has half of a name.
            ("The panel is Ana Ruiz and Ben Ito.", "Ruiz has cancelled."),
            ("A equipa é a Maria da Silva e o João Costa.", "A Silva saiu da equipa."),
            // Is the item "tea", "green tea" or "likes tea"?
            ("She likes tea, coffee and juice.", "She doesn't like tea any more."),
            ("She likes green tea, coffee and juice.", "She doesn't like green tea any more."),
            ("Milk, eggs and butter are in the cellar.", "The butter is gone."),
            ("Ich nehme Anna, Ben und Cleo mit.", "Cleo kommt nicht mit."),
        ] {
            assert_eq!(left(news, older), None, "{older}");
        }
    }

    #[test]
    fn a_name_in_front_of_what_is_said_moves_no_sentence() {
        let older = "Marta Falk: Thanks! I run the standup. I own the release notes.";
        let text = "Marta Falk: Thanks! I run the standup.";
        assert_eq!(left("Marta Falk: I handed the release notes to Ben.", older), Some(text.into()));
    }

    #[test]
    fn what_is_built_alike_goes_one_by_one() {
        let doors = "Yard: open; Gate: shut; Shed: locked";
        assert_eq!(left("The gate is gone.", doors), Some("Yard: open; Shed: locked".into()));
        let days = "Ana covers Mondays. Ben covers Fridays.";
        assert_eq!(left("Ben left the shop.", days), Some("Ana covers Mondays.".into()));
    }

    #[test]
    fn a_clause_is_no_last_item() {
        let desks = "Desks give you room, but a lap tray is lighter and cheaper for trips.";
        assert_eq!(left("Nothing is cheaper any more.", desks), None);
        let goals = "The goals are to plant ten trees, to mend the fence, and to paint the shed.";
        let text = "The goals are to plant ten trees and to mend the fence.";
        assert_eq!(left("We painted the shed.", goals), Some(text.into()));
    }

    #[test]
    fn nothing_to_cut() {
        for (older, news) in [
            ("The tour goes through Ghent and Antwerp.", "The tour now goes through Liège."),
            ("The tour goes through Ghent and Antwerp.", "Ghent and Antwerp are both off."),
            ("The tour goes through Ghent.", "Ghent is off."),
            (
                "Yes, please cross out 'Sweep the yard' and 'Feed the hens' for me.",
                "I crossed out 'Sweep the yard' and 'Feed the hens' for you.",
            ),
            // Told again, not changed.
            ("The team is Ana, Ben and Cleo.", "The team is Ana and Ben."),
            // The same name stands in what would stay.
            ("Ben sweeps the hall and Ben waters the ferns.", "Ben moved away."),
            // What is left would speak of something that nobody knows.
            (
                "I adore the opera house; the balconies are always such a sight.",
                "I can't stand the opera house any more.",
            ),
            (
                "Talking of trips, I've thought about trains, and I've decided to skip Norway.",
                "I decided to see Norway after all, and thought about trains.",
            ),
            (
                "The opera house is my favourite; the balconies are such a sight.",
                "I can't stand the opera house any more.",
            ),
            (
                "The staging server is in Oslo. The database runs on port 5440.",
                "We shut down the staging server.",
            ),
            (
                "Talking of trips, we looked at trains, and we decided to skip Norway.",
                "We decided to see Norway after all.",
            ),
            // Statements of their own are no items.
            (
                "I like the new office, and it reminds me that I have to order a desk soon.",
                "I ordered the desk.",
            ),
            (
                "I'd like to see Iceland one day; everybody speaks so well of it.",
                "I don't want to see Iceland any more.",
            ),
            (
                "In fact I used to swim, but I've really come to enjoy long bike rides and quiet evenings so much more.",
                "I've had enough of bike rides lately.",
            ),
            ("That's a fair point; I should really book the dentist.", "The dentist is booked."),
            (
                "The budget is 40,000 euros, covering travel, printing and rent.",
                "The budget is now 45,000 euros.",
            ),
        ] {
            assert_eq!(left(news, older), None, "{news}");
        }
    }
}
