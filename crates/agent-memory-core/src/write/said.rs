//! Where a text says again what was deleted, word for word or in other words.
//!
//! `forget --purge` deletes a memory, but the conversation that it came from is still stored: Recall quotes it and
//! background learning reads it. So the sentences that say the same are taken out of it (`forget_said`). A sentence
//! says the same when it holds the words of the memory in a row, or when the models say so ([`same_odds`]). Without models
//! the same words in another order don't count: "Ben reports to Ana" is another fact than "Ana reports to Ben".

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use crate::engine::Engine;
use crate::pipeline::listen::{parts, MAX_SENTENCE_CHARS};
use crate::ports::{EmbedError, Embedder, Purpose, Relation, Verifier, VerifierScores};
use crate::text::fts::{unicode61, FtsToken};

use super::speaker::{differ, Speaker};

/// What stands where a sentence was taken out. It has no word in it, so nothing is learned from it.
pub(crate) const GAP: &str = "[…]";
/// Fewer words than this in a row may be anything ("Yes, please."), so they only count as a whole sentence, and only
/// where the deleted memory came from.
pub(super) const FEW_WORDS: usize = 3;
/// Two sentences whose vectors are less alike are not read by the verifier. No sentence of the labelled ones that says
/// the same is below it.
const ALIKE: f32 = 0.82;
/// Of the deleted sentences, how many the verifier compares with one of a text, the most alike first.
const NEAREST: usize = 3;
/// From these log odds on two sentences say the same.
pub(crate) const SAME: f32 = 0.0;
/// From these on it is certain enough to act where nobody is told, or where more goes than the sentence.
pub(crate) const SURE: f32 = 2.0;
/// The most for two sentences that give another value for the same thing. It is not enough to take one out.
const OTHER_VALUE: f32 = -1.0;
/// From these on what is not taken out is named, for somebody to look at. On the labelled sentences these are nearly all that
/// say the same, and two others for each delete.
const CLOSE: f32 = -5.0;
/// The most deleted sentences that are looked for in other words, and beyond the conversations they came from.
pub(super) const MOST: usize = 256;
/// Sentences read by a model at once.
const BATCH: usize = 16;

/// How much the models may read for one call. What is left over is compared by its words in a row only.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    pub sentences: usize,
    pub until: Instant,
}

/// A text to search.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Passage<'a> {
    pub text: &'a str,
    /// The conversation or memory that it is part of.
    pub talk: usize,
    /// A deleted memory came from it, so it is read first.
    pub cited: bool,
    /// The person who said it, if known.
    pub by: Option<&'a Speaker>,
}

/// A place that says what was deleted.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Hit {
    pub part: Range<usize>,
    /// The log odds, infinite for the same words.
    pub odds: f32,
    /// It says what only means something after another sentence of the deleted memory ("She starts in May.").
    pub leans: bool,
}

impl Hit {
    pub fn word_for_word(&self) -> bool {
        self.odds == f32::INFINITY
    }
}

/// The places in each passage, those that only come close, and how many sentences no model read although one might have found
/// more. `theirs`: the sentences in which another person says it, which is a fact of its own.
#[derive(Debug, Default)]
pub(crate) struct Found {
    pub hits: Vec<Vec<Hit>>,
    pub theirs: Vec<Vec<Range<usize>>>,
    pub close: Vec<Vec<Hit>>,
    pub unread: usize,
}

#[derive(Debug, Clone)]
struct Statement {
    text: String,
    words: Vec<String>,
    /// Every time it was a later sentence of its memory.
    leans: bool,
    /// The person whose words the memory holds, if known.
    by: Option<Speaker>,
}

/// The sentences of deleted memories.
#[derive(Debug, Default)]
pub(crate) struct Statements {
    all: Vec<Statement>,
    /// By their first word.
    starts: HashMap<String, Vec<usize>>,
    vectors: OnceLock<Vec<Vec<f32>>>,
}

/// A sentence of a passage that does not hold a statement word for word.
struct Sentence<'a> {
    passage: usize,
    part: Range<usize>,
    text: &'a str,
    words: HashSet<String>,
    cited: bool,
    by: Option<&'a Speaker>,
}

/// What [`Statements::word_for_word`] finds: places, the sentences without one, and those in which another person says it.
type Split<'a> = (Vec<Hit>, Vec<Sentence<'a>>, Vec<Range<usize>>);

impl Sentence<'_> {
    /// The most words of one statement that are in here too, as a share of them.
    fn shares(&self, statements: &[Statement]) -> f32 {
        let share = |x: &Statement| x.words.iter().filter(|w| self.words.contains(*w)).count() as f32 / x.words.len() as f32;
        statements.iter().map(share).fold(0.0, f32::max)
    }
}

/// The models that tell whether other words say the same.
#[derive(Clone, Copy)]
pub(crate) struct Models<'a> {
    embedder: &'a dyn Embedder,
    verifier: &'a dyn Verifier,
}

impl Models<'_> {
    pub fn of(engine: &Engine) -> Option<Models<'_>> {
        let (embedder, verifier) = (engine.embedder.as_deref()?, engine.verifier.as_deref()?);
        verifier.ready().then_some(Models { embedder, verifier })
    }
}

/// The words of a text, for comparing.
pub(super) fn words(text: &str) -> Vec<String> {
    unicode61(text).into_iter().map(|t| t.text).collect()
}

impl Statements {
    /// Of these memories, each with its detail in further lines.
    pub fn of(texts: impl IntoIterator<Item = impl AsRef<str>>) -> Statements {
        Self::said_by(texts.into_iter().map(|text| (text, None)))
    }

    /// The same with the person who said each, if known.
    pub fn said_by(texts: impl IntoIterator<Item = (impl AsRef<str>, Option<Speaker>)>) -> Statements {
        let mut out = Statements::default();
        let mut seen: HashMap<(Vec<String>, Option<Speaker>), usize> = HashMap::new();
        for (text, by) in texts {
            let text = text.as_ref();
            for (i, part) in parts(text).into_iter().enumerate() {
                let words = words(&text[part.clone()]);
                let leans = i > 0;
                let key = (words, by.clone());
                if let Some(at) = seen.get(&key) {
                    out.all[*at].leans &= leans;
                } else if let Some(first) = key.0.first() {
                    out.starts.entry(first.clone()).or_default().push(out.all.len());
                    out.all.push(Statement {
                        text: text[part].to_string(),
                        words: key.0.clone(),
                        leans,
                        by: by.clone(),
                    });
                    seen.insert(key, out.all.len() - 1);
                }
            }
        }
        out
    }

    /// All of these as one, with the vectors that are known.
    pub(super) fn join(some: &[Arc<Statements>]) -> Statements {
        let mut out = Statements::default();
        out.all.extend(some.iter().flat_map(|s| s.first()).cloned());
        out.all.extend(some.iter().flat_map(|s| &s.all[s.first().len()..]).cloned());
        for (i, s) in out.all.iter().enumerate() {
            out.starts.entry(s.words[0].clone()).or_default().push(i);
        }
        let vectors: Option<Vec<_>> = some.iter().map(|s| s.vectors.get().cloned()).collect();
        if let Some(vectors) = vectors {
            let _ = out.vectors.set(vectors.concat());
        }
        out
    }

    /// Whether one of them has just these words.
    pub(super) fn has(&self, words: &[String]) -> bool {
        let starting = words.first().and_then(|w| self.starts.get(w));
        starting.into_iter().flatten().any(|i| self.all[*i].words == words)
    }

    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    /// Whether it is known of one of them who said it.
    pub fn spoken(&self) -> bool {
        self.all.iter().any(|s| s.by.is_some())
    }

    /// Whether all of them are the words of other people.
    pub fn of_others(&self, by: &Speaker) -> bool {
        self.all.iter().all(|s| differ(s.by.as_ref(), Some(by)))
    }

    /// Those that are looked for in other words too.
    fn first(&self) -> &[Statement] {
        &self.all[..self.all.len().min(MOST)]
    }

    pub fn texts(&self) -> impl Iterator<Item = &str> {
        self.first().iter().map(|s| s.text.as_str())
    }

    /// The statements that begin with this word.
    fn starting(&self, word: Option<&FtsToken>) -> impl Iterator<Item = &Statement> {
        let found = word.and_then(|w| self.starts.get(&w.text));
        found.into_iter().flatten().map(|i| &self.all[*i])
    }

    /// The places in a text of another conversation, said by `by`, that have the words of a statement in a row.
    pub fn same_words(&self, text: &str, by: Option<&Speaker>) -> Vec<Hit> {
        let p = Passage {
            text,
            talk: 0,
            cited: false,
            by,
        };
        let mut hits = self.word_for_word(0, &p).0;
        if hits.iter().all(|h| h.leans) {
            hits.clear();
        }
        hits
    }

    /// The sentences of the passages that say what one of these says.
    pub fn find(&self, models: Option<Models>, passages: &[Passage], limits: Limits) -> Found {
        let mut found = Found::default();
        let mut open: Vec<(f32, Sentence)> = vec![];
        for (passage, p) in passages.iter().enumerate() {
            let (gone, rest, theirs) = self.word_for_word(passage, p);
            found.hits.push(gone);
            found.theirs.push(theirs);
            if Instant::now() >= limits.until {
                found.unread += rest.len();
                continue;
            }
            open.extend(rest.into_iter().map(|s| (s.shares(self.first()), s)));
        }
        found.close = vec![vec![]; passages.len()];
        // Those most likely to be hit come first: from where the memory was learned, then by shared words. Longer ones are
        // pasted text, which the models don't read.
        open.retain(|(shared, s)| s.cited || *shared > 0.0);
        let (mut open, long): (Vec<_>, Vec<_>) = open.into_iter().partition(|x| x.1.text.chars().count() <= MAX_SENTENCE_CHARS);
        open.sort_by(|a, b| b.1.cited.cmp(&a.1.cited).then(b.0.total_cmp(&a.0)));
        let mut read = 0;
        if let Some(models) = models {
            for batch in open[..open.len().min(limits.sentences)].chunks(BATCH) {
                let Ok(Some(odds)) = self.in_other_words(models, batch, limits.until) else {
                    break;
                };
                for ((_, s), [alone, leaning, theirs]) in batch.iter().zip(odds) {
                    let leans = alone < SAME;
                    let odds = if leans { alone.max(leaning) } else { alone };
                    let part = s.part.clone();
                    if odds >= SAME {
                        found.hits[s.passage].push(Hit { part, odds, leans });
                        continue;
                    }
                    if odds >= CLOSE {
                        let part = part.clone();
                        found.close[s.passage].push(Hit { part, odds, leans });
                    }
                    if theirs >= SAME {
                        found.theirs[s.passage].push(part);
                    }
                }
                read += batch.len();
            }
        }
        for (shared, s) in &open[read..] {
            if *shared == 1.0 {
                let part = s.part.clone();
                found.close[s.passage].push(Hit {
                    part,
                    odds: CLOSE,
                    leans: false,
                });
            }
        }
        let half = |x: &&(f32, Sentence)| x.1.cited || x.0 >= 0.5;
        found.unread += open.len() - read + long.iter().filter(half).count() + self.all.len() - self.first().len();

        // "She starts in May." is about somebody else in another conversation.
        let known: HashSet<usize> = (passages.iter().zip(&found.hits))
            .filter(|(p, hits)| p.cited || hits.iter().any(|h| !h.leans))
            .map(|(p, _)| p.talk)
            .collect();
        for ((p, hits), close) in passages.iter().zip(&mut found.hits).zip(&mut found.close) {
            if !known.contains(&p.talk) {
                close.append(hits);
            }
        }
        found
    }

    /// Every place that has the words of a statement in a row. One that is all of a sentence takes its punctuation along.
    fn word_for_word<'a>(&self, passage: usize, p: &Passage<'a>) -> Split<'a> {
        let tokens = unicode61(p.text);
        // By token whether it is part of a statement, and of one that does not lean on another.
        let (mut held, mut alone) = (vec![false; tokens.len()], vec![false; tokens.len()]);
        let mut others = held.clone();
        for at in 0..tokens.len() {
            for s in self.starting(tokens.get(at)).filter(|s| s.words.len() >= FEW_WORDS) {
                let end = at + s.words.len();
                if end <= tokens.len() && tokens[at..end].iter().map(|t| &t.text).eq(&s.words) {
                    if differ(s.by.as_ref(), p.by) {
                        // What leans on another sentence can be about anybody.
                        others[at..end].iter_mut().for_each(|o| *o |= !s.leans || p.cited);
                        continue;
                    }
                    held[at..end].fill(true);
                    if !s.leans {
                        alone[at..end].fill(true);
                    }
                }
            }
        }
        let (mut gone, mut rest, mut theirs) = (vec![], vec![], vec![]);
        for part in parts(p.text) {
            let from = tokens.partition_point(|t| t.start < part.start);
            let to = tokens.partition_point(|t| t.start < part.end);
            let (words, held) = (&tokens[from..to], &held[from..to]);
            let hit = |part, leans| Hit {
                part,
                odds: f32::INFINITY,
                leans,
            };
            let whole = |s: &Statement| !differ(s.by.as_ref(), p.by) && words.iter().map(|t| &t.text).eq(&s.words);
            if !held.is_empty() && held.iter().all(|h| *h) || p.cited && self.starting(words.first()).any(whole) {
                gone.push(hit(part, !alone[from..to].contains(&true)));
            } else if held.contains(&true) {
                // Each run of held words is one place.
                let mut at = from;
                for run in held.chunk_by(|a, b| a == b) {
                    let end = at + run.len();
                    if run[0] {
                        gone.push(hit(tokens[at].start..tokens[end - 1].end, !alone[at..end].contains(&true)));
                    }
                    at = end;
                }
            } else if others[from..to].contains(&true) {
                theirs.push(part);
            } else {
                rest.push(Sentence {
                    passage,
                    text: &p.text[part.clone()],
                    part,
                    words: words.iter().map(|t| t.text.clone()).collect(),
                    cited: p.cited,
                    by: p.by,
                });
            }
        }
        (gone, rest, theirs)
    }

    /// For each sentence the log odds that it says the same as one of the statements: of those that stand alone, of those that
    /// lean on another, and of those that are another person's words. What names that person ("Marta prefers tea") is about
    /// them, whoever says it. `None`: the time is over, or this verifier cannot compare.
    fn in_other_words(&self, models: Models, said: &[(f32, Sentence)], until: Instant) -> Result<Option<Vec<[f32; 3]>>, EmbedError> {
        let over = || Instant::now() >= until;
        let embed = |texts: &[&str]| -> Result<Option<Vec<Vec<f32>>>, EmbedError> {
            let mut out = vec![];
            for some in texts.chunks(models.embedder.max_batch().clamp(1, BATCH)) {
                if over() {
                    return Ok(None);
                }
                out.extend(models.embedder.embed(Purpose::Document, some)?);
            }
            Ok(Some(out))
        };
        if self.vectors.get().is_none() {
            let Some(vectors) = embed(&self.texts().collect::<Vec<_>>())? else {
                return Ok(None);
            };
            let _ = self.vectors.set(vectors);
        }
        let Some(vectors) = embed(&said.iter().map(|s| s.1.text).collect::<Vec<_>>())? else {
            return Ok(None);
        };
        let theirs = |i: usize, s: &Statement| {
            let named = |by: &Speaker| by.is_named(said[i].1.text);
            differ(s.by.as_ref(), said[i].1.by) && !s.by.as_ref().is_some_and(named)
        };
        let mut near: Vec<(usize, &Statement, f32)> = vec![];
        for (i, v) in vectors.iter().enumerate() {
            let alike = |w: &Vec<f32>| v.iter().zip(w).map(|(a, b)| a * b).sum::<f32>();
            let all = self.first().iter().zip(self.vectors.get().into_iter().flatten());
            let mut all: Vec<_> = all.map(|(s, w)| (i, s, alike(w))).filter(|x| x.2 >= ALIKE).collect();
            all.sort_by(|a, b| b.2.total_cmp(&a.2));
            let (theirs, own): (Vec<_>, Vec<_>) = all.into_iter().partition(|x| theirs(i, x.1));
            near.extend(own.into_iter().take(NEAREST));
            near.extend(theirs.into_iter().filter(|x| !x.1.leans || said[i].1.cited).take(NEAREST));
        }
        let mut odds = vec![[f32::NEG_INFINITY; 3]; said.len()];
        for near in near.chunks(BATCH) {
            if over() {
                return Ok(None);
            }
            let mut pairs: Vec<(&str, &str)> = vec![];
            for (i, statement, _) in near {
                pairs.push((said[*i].1.text, &statement.text));
                pairs.push((&statement.text, said[*i].1.text));
            }
            let Some(relations) = models.verifier.relate(&pairs)? else {
                return Ok(None);
            };
            let scores = models.verifier.verify(&pairs)?;
            for (((i, statement, alike), r), s) in near.iter().zip(relations.chunks(2)).zip(scores.chunks(2)) {
                let best = &mut odds[*i][if theirs(*i, statement) { 2 } else { usize::from(statement.leans) }];
                *best = best.max(same_odds(*alike, r, s));
            }
        }
        Ok(Some(odds))
    }
}

/// The log odds that two sentences say the same, from how alike their vectors are and what the verifier says about them in both
/// orders. A logistic fit on labelled sentences for the Granite embedder and the `verifier-v5` models
/// (`tools/train-said`). Fit it again for another model.
fn same_odds(alike: f32, relations: &[Relation], scores: &[VerifierScores]) -> f32 {
    let odds = |p: f32| ((p.min(1.0) + 1e-3) / (1.0 - p.min(1.0) + 1e-3)).ln();
    let most = |of: fn(&Relation) -> f32| relations.iter().map(of).fold(0.0, f32::max);
    let same = most(|r| r.same);
    let differ = relations.iter().map(|r| r.replaces + r.conflicts).fold(1.0, f32::min);
    let support = scores.iter().map(|s| s.support).fold(0.0, f32::max);
    let all =
        14.103 * alike + 0.596 * odds(most(Relation::related)) + 0.514 * odds(same) - 0.522 * odds(differ) + 0.602 * odds(support) - 10.733;
    // "The meeting is on Mondays" is as alike to "… on Thursdays" as two sentences get.
    if differ >= 0.4 && same < 0.05 {
        all.min(OTHER_VALUE)
    } else {
        all
    }
}

/// The text without these parts, each run of them replaced by `mark`.
pub(crate) fn cut(text: &str, gone: &[Range<usize>], mark: &str) -> String {
    let mut gone = gone.to_vec();
    gone.sort_by_key(|r| (r.start, r.end));
    let mut runs: Vec<Range<usize>> = vec![];
    for r in gone {
        match runs.last_mut() {
            Some(last) if r.start <= last.end || !text[last.end..r.start].contains(char::is_alphanumeric) => last.end = last.end.max(r.end),
            _ => runs.push(r),
        }
    }
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for r in runs {
        out.push_str(&text[at..r.start]);
        out.push_str(mark);
        at = r.end;
    }
    out.push_str(&text[at..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::{EmbedderState, EmbeddingSpaceSpec};
    use crate::storage::NodeRid;

    fn word_for_word(deleted: &[&str], text: &str, cited: bool) -> String {
        let p = Passage {
            text,
            talk: 0,
            cited,
            by: None,
        };
        let (hits, ..) = Statements::of(deleted).word_for_word(0, &p);
        cut(text, &hits.into_iter().map(|h| h.part).collect::<Vec<_>>(), GAP)
    }

    #[test]
    fn the_words_in_a_row_are_taken_out() {
        let one = |text| word_for_word(&["Livia goes to Hill School."], text, false);
        assert_eq!(one("Hi! Livia goes to HILL school. Buy milk."), "Hi! […] Buy milk.");
        assert_eq!(one("Livia goes to\nHill School."), "[…]");
        assert_eq!(
            one(r#"{"text":"Livia goes to \"Hill School\"","n":3}"#),
            r#"{"text":"[…]\"","n":3}"#
        );
        assert_eq!(one("Livia goes to Hill Schools."), "Livia goes to Hill Schools.");
        assert_eq!(one("Livia goes to school on a hill."), "Livia goes to school on a hill.");
    }

    #[test]
    fn a_few_words_only_count_where_the_memory_came_from() {
        let one = |text, cited| word_for_word(&["I'd rather not say. It's pink."], text, cited);
        assert_eq!(one("It's pink! And the lamp? It's pink too.", true), "[…] And the lamp? […] too.");
        assert_eq!(word_for_word(&["Very pink."], "Very pink! So it is.", true), "[…] So it is.");
        assert_eq!(
            word_for_word(&["Very pink."], "Very pink! So it is.", false),
            "Very pink! So it is."
        );
    }

    #[test]
    fn gaps_next_to_each_other_are_one() {
        assert_eq!(
            word_for_word(&["It rains a lot. We stay at home."], "It rains a lot. We stay at home. Ok.", false),
            "[…] Ok."
        );
    }

    /// Everything is alike, and the same unless both have a day and not the same one.
    struct Fake(EmbeddingSpaceSpec);

    impl Embedder for Fake {
        fn space(&self) -> &EmbeddingSpaceSpec {
            &self.0
        }
        fn max_batch(&self) -> usize {
            4
        }
        fn state(&self) -> EmbedderState {
            EmbedderState::Ready
        }
        fn embed(&self, _: Purpose, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
            Ok(vec![vec![1.0]; texts.len()])
        }
    }

    impl Verifier for Fake {
        fn ready(&self) -> bool {
            true
        }
        fn verify(&self, pairs: &[(&str, &str)]) -> Result<Vec<VerifierScores>, EmbedError> {
            let support = 0.9;
            let one = VerifierScores {
                support,
                ..Default::default()
            };
            Ok(vec![one; pairs.len()])
        }
        fn relate(&self, pairs: &[(&str, &str)]) -> Result<Option<Vec<Relation>>, EmbedError> {
            let day = |t: &str| t.split(' ').find(|w| w.contains("day")).map(str::to_string);
            let one = |(a, b): &(&str, &str)| match (day(a), day(b)) {
                (Some(a), Some(b)) if a != b => Relation {
                    conflicts: 0.98,
                    same: 0.01,
                    ..Default::default()
                },
                _ => Relation {
                    same: 0.9,
                    ..Default::default()
                },
            };
            Ok(Some(pairs.iter().map(one).collect()))
        }
    }

    fn fake() -> Fake {
        Fake(EmbeddingSpaceSpec {
            model: "fake".into(),
            weights_hash: "0".repeat(64),
            dims: 1,
            pooling: "cls".into(),
            query_prefix: String::new(),
            doc_prefix: String::new(),
            max_tokens: 512,
            code_center: vec![0.0],
        })
    }

    /// What is taken out of these passages (with their talk), which come close, and how many are unread.
    fn find(deleted: &str, said: &[(usize, &str)], models: bool, seconds: u64) -> (Vec<bool>, Vec<bool>, usize) {
        let fake = fake();
        let models = models.then_some(Models {
            embedder: &fake,
            verifier: &fake,
        });
        let passage = |&(talk, text)| Passage {
            text,
            talk,
            cited: false,
            by: None,
        };
        let passages: Vec<Passage> = said.iter().map(passage).collect();
        let limits = Limits {
            sentences: 9,
            until: Instant::now() + std::time::Duration::from_secs(seconds),
        };
        let found = Statements::of([deleted]).find(models, &passages, limits);
        let any = |hits: &[Vec<Hit>]| hits.iter().map(|h| !h.is_empty()).collect();
        (any(&found.hits), any(&found.close), found.unread)
    }

    #[test]
    fn the_same_words_in_another_order_are_another_fact() {
        let said = [(0, "Ben reports to Ana."), (0, "Ana reports to Ben!"), (0, "Milk is out.")];
        let found = find("Ana reports to Ben.", &said, false, 9);
        assert_eq!(found, (vec![false, true, false], vec![true, false, false], 1));
    }

    #[test]
    fn another_value_only_comes_close() {
        let said = [(0, "The meeting is on Mondays."), (0, "Thursdays, as usual.")];
        let found = find("The meeting is on Thursdays.", &said[..1], true, 9);
        assert_eq!(found, (vec![false], vec![true], 0));
        let found = find("The meeting is at two.", &said, true, 9);
        assert_eq!(found.0, [true, false], "without a word in common it isn't read");
    }

    #[test]
    fn what_another_person_says_is_their_own_fact() {
        let (marta, henrik) = (Speaker::new(Some(NodeRid(1)), "Marta"), Speaker::new(None, "Henrik"));
        let (told, namesake) = (Speaker::new(None, "marta"), Speaker::new(Some(NodeRid(2)), "Marta"));
        let deleted = Statements::said_by([("I prefer tea.", Some(marta.clone()))]);
        let find = |text, by, models: bool| {
            let fake = fake();
            let models = models.then_some(Models {
                embedder: &fake,
                verifier: &fake,
            });
            let (talk, cited) = (0, true);
            let limits = Limits {
                sentences: 9,
                until: Instant::now() + std::time::Duration::from_secs(9),
            };
            let found = deleted.find(models, &[Passage { text, talk, cited, by }], limits);
            (found.hits[0].len(), found.theirs[0].len())
        };
        for models in [false, true] {
            for (by, expected) in [
                (Some(&marta), (1, 0)),
                (Some(&told), (1, 0)),
                (None, (1, 0)),
                (Some(&henrik), (0, 1)),
                (Some(&namesake), (0, 1)),
            ] {
                assert_eq!(find("Hm. I prefer tea!", by, false), expected, "{by:?}");
                let other_words = find("Tea is what I like.", by, models);
                assert_eq!(other_words, if models { expected } else { (0, 0) }, "{by:?}");
            }
        }
    }

    #[test]
    fn a_sentence_that_leans_on_another_only_counts_next_to_it() {
        let deleted = "Livia goes to Hill School. She starts in May.";
        let said = [
            (0, "Nora got the job."),
            (0, "She starts in May."),
            (1, "Livia goes to Hill School."),
            (1, "She starts in May."),
        ];
        let found = find(deleted, &said, false, 9);
        assert_eq!(found.0, [false, false, true, true]);
        assert!(found.1[1]);
    }

    #[test]
    fn when_the_time_is_over_the_rest_is_counted() {
        let said = [(0, "Livia is at the Hill School."), (0, "Livia goes to Hill School.")];
        assert_eq!(find("Livia goes to Hill School.", &said, true, 9).2, 0);
        let found = find("Livia goes to Hill School.", &said, true, 0);
        assert_eq!((found.0, found.2), (vec![false, true], 1), "the same words are still found");
        let long = format!("Livia, Hill, School, goes to: {}", "x ".repeat(300));
        assert_eq!(find("Livia goes to Hill School.", &[(0, &long)], true, 9).2, 1, "pasted text");
    }

    #[test]
    fn other_scripts_and_signs() {
        assert_eq!(
            word_for_word(&["Лена живёт в Омске."], "Да, Лена живёт в Омске! 🅱️ Ок.", false),
            "Да, […]! 🅱️ Ок."
        );
        assert_eq!(word_for_word(&["Livia goes to Hill School."], "🅱️\n²", true), "🅱️\n²");
    }
}
