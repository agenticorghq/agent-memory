//! Where a text says again what was deleted, word for word or in other words.
//!
//! `forget --purge` deletes a memory, but the conversation that it came from is still stored: Recall quotes it and
//! background learning reads it. So the sentences that say the same are taken out of it (`forget_said`). A sentence
//! says the same when it holds the words of the memory in a row, or when the models say so ([`same_odds`]).

use std::borrow::Borrow;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::engine::Engine;
use crate::pipeline::listen::{parts, MAX_SENTENCE_CHARS};
use crate::ports::{EmbedError, Embedder, Purpose, Relation, Verifier, VerifierScores};
use crate::storage::{AgentId, Millis};
use crate::text::fts::{unicode61, FtsToken};

/// What stands where a sentence was taken out. It has no word in it, so nothing is learned from it.
pub(crate) const GAP: &str = "[…]";
/// Fewer words than this in a row may be anything ("Yes, please."), so they only count as a whole sentence, and only
/// where the deleted memory came from.
const FEW_WORDS: usize = 3;
/// Two sentences whose vectors are less alike are not read by the verifier. No sentence of the labelled ones that says
/// the same is below it.
const ALIKE: f32 = 0.82;
/// From these log odds on two sentences say the same. From the lower ones on they do when the first also says the same
/// as another sentence that was found.
const SAME: f32 = 0.0;
const UNSURE: f32 = -1.0;
/// From these on a memory that is not taken out is named, for somebody to look at.
const CLOSE: f32 = -5.0;
/// The most deleted sentences that are looked for in other words, and beyond the conversations they came from.
pub(super) const MOST: usize = 256;
/// Sentences read by a model at once.
const BATCH: usize = 16;

/// How much the models may read for one call. What is left over is compared by its words only.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    pub sentences: usize,
    pub time: Duration,
}

/// A text to search. `cited`: a deleted memory came from it, so it is read first.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Passage<'a> {
    pub text: &'a str,
    pub cited: bool,
}

/// What to take out of each passage, which others have a sentence that comes close, and how many sentences no model read although one might have found more.
#[derive(Debug, Default)]
pub(crate) struct Found {
    pub parts: Vec<Vec<Range<usize>>>,
    pub close: Vec<bool>,
    pub unread: usize,
}

#[derive(Debug)]
struct Statement {
    text: String,
    words: Vec<String>,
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
}

#[derive(Clone, Copy)]
struct Models<'a> {
    embedder: &'a dyn Embedder,
    verifier: &'a dyn Verifier,
}

impl Statements {
    pub fn of<'a>(texts: impl Iterator<Item = &'a str>) -> Statements {
        let (mut all, mut seen) = (vec![], HashSet::new());
        let mut starts: HashMap<String, Vec<usize>> = HashMap::new();
        for text in texts {
            for part in parts(text) {
                let words: Vec<String> = unicode61(&text[part.clone()]).into_iter().map(|t| t.text).collect();
                if !words.is_empty() && seen.insert(words.clone()) {
                    let text = text[part].to_string();
                    starts.entry(words[0].clone()).or_default().push(all.len());
                    all.push(Statement { text, words });
                }
            }
        }
        Statements {
            all,
            starts,
            vectors: OnceLock::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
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

    /// The sentences of the passages that say what one of these says.
    pub fn find(&self, engine: &Engine, passages: &[Passage], limits: Limits) -> Found {
        let started = Instant::now();
        let mut found = Found::default();
        let mut open: Vec<Sentence> = vec![];
        for (passage, p) in passages.iter().enumerate() {
            let (gone, rest) = self.word_for_word(passage, p);
            found.parts.push(gone);
            open.extend(rest);
        }
        found.close = vec![false; passages.len()];
        // Those most likely to be hit come first: from where the memory was learned, then by shared words.
        let shared = |s: &Sentence| {
            let share = |x: &Statement| x.words.iter().filter(|w| s.words.contains(*w)).count() as f32 / x.words.len() as f32;
            self.first().iter().map(share).fold(0.0, f32::max)
        };
        let mut open: Vec<(f32, Sentence)> = open.into_iter().map(|s| (shared(&s), s)).collect();
        open.retain(|(shared, s)| s.cited || *shared > 0.0);
        open.sort_by(|a, b| b.1.cited.cmp(&a.1.cited).then(b.0.total_cmp(&a.0)));
        let open: Vec<Sentence> = open.into_iter().map(|x| x.1).collect();

        let mut read = 0;
        if let (Some(embedder), Some(verifier)) = (engine.embedder.as_deref(), engine.verifier.as_deref().filter(|v| v.ready())) {
            let models = Models { embedder, verifier };
            // Sentences that say the same, and those that may.
            let (mut same, mut unsure) = (vec![], vec![]);
            for batch in open[..open.len().min(limits.sentences)].chunks(BATCH) {
                if started.elapsed() > limits.time {
                    break;
                }
                let Ok(Some(odds)) = self.in_other_words(models, batch) else {
                    break;
                };
                for (s, odds) in batch.iter().zip(odds) {
                    found.close[s.passage] |= odds >= CLOSE;
                    if odds >= SAME {
                        same.push(s);
                    } else if odds >= UNSURE {
                        unsure.push(s);
                    }
                }
                read += batch.len();
            }
            // A fact is told in many ways, and one of them can be closer to another than to the memory.
            let said = Statements::of(same.iter().map(|s| s.text));
            if !said.is_empty() {
                for batch in unsure.chunks(BATCH) {
                    let Ok(Some(odds)) = said.in_other_words(models, batch) else {
                        break;
                    };
                    same.extend(batch.iter().zip(odds).filter(|x| x.1 >= SAME).map(|x| *x.0));
                }
            }
            for s in same {
                found.parts[s.passage].push(s.part.clone());
            }
        }
        found.unread = open.len() - read + self.all.len() - self.first().len();
        for s in &open[read..] {
            let holds = |x: &Statement| x.words.len() >= FEW_WORDS && x.words.iter().all(|w| s.words.contains(w));
            if self.first().iter().any(holds) {
                found.parts[s.passage].push(s.part.clone());
            }
        }
        found
    }

    /// Every place that has the words of a statement in a row, and the sentences without one. A place that is all of a
    /// sentence takes its punctuation along.
    fn word_for_word<'a>(&self, passage: usize, p: &Passage<'a>) -> (Vec<Range<usize>>, Vec<Sentence<'a>>) {
        let tokens = unicode61(p.text);
        let mut held = vec![false; tokens.len()];
        for at in 0..tokens.len() {
            for s in self.starting(tokens.get(at)).filter(|s| s.words.len() >= FEW_WORDS) {
                let end = at + s.words.len();
                if end <= tokens.len() && tokens[at..end].iter().map(|t| &t.text).eq(&s.words) {
                    held[at..end].fill(true);
                }
            }
        }
        let (mut gone, mut rest) = (vec![], vec![]);
        for part in parts(p.text) {
            let from = tokens.partition_point(|t| t.start < part.start);
            let to = tokens.partition_point(|t| t.start < part.end);
            let (words, held): (&[FtsToken], &[bool]) = (&tokens[from..to], &held[from..to]);
            let whole = |s: &Statement| words.iter().map(|t| &t.text).eq(&s.words);
            if held.iter().all(|h| *h) || p.cited && self.starting(words.first()).any(whole) {
                gone.push(part);
            } else if held.contains(&true) {
                let hits = words.iter().zip(held).filter(|x| *x.1);
                gone.extend(hits.map(|(t, _)| t.start..t.end));
            } else if p.text[part.clone()].chars().count() <= MAX_SENTENCE_CHARS {
                rest.push(Sentence {
                    passage,
                    text: &p.text[part.clone()],
                    part,
                    words: words.iter().map(|t| t.text.clone()).collect(),
                    cited: p.cited,
                });
            }
        }
        (gone, rest)
    }

    /// For each sentence the log odds that it says the same as one of the statements. `None`: this verifier cannot compare.
    fn in_other_words<'a>(&self, models: Models, said: &[impl Borrow<Sentence<'a>>]) -> Result<Option<Vec<f32>>, EmbedError> {
        let Models { embedder, verifier } = models;
        let said: Vec<&str> = said.iter().map(|s| s.borrow().text).collect();
        let embed = |texts: &[&str]| -> Result<Vec<Vec<f32>>, EmbedError> {
            let size = embedder.max_batch().clamp(1, BATCH);
            let vectors: Result<Vec<_>, _> = texts.chunks(size).map(|c| embedder.embed(Purpose::Document, c)).collect();
            Ok(vectors?.concat())
        };
        if self.vectors.get().is_none() {
            let _ = self.vectors.set(embed(&self.texts().collect::<Vec<_>>())?);
        }
        let vectors = embed(&said)?;
        let mut near: Vec<(usize, &Statement, f32)> = vec![];
        for (i, v) in vectors.iter().enumerate() {
            for (statement, w) in self.first().iter().zip(self.vectors.get().into_iter().flatten()) {
                let alike: f32 = v.iter().zip(w).map(|(a, b)| a * b).sum();
                if alike >= ALIKE {
                    near.push((i, statement, alike));
                }
            }
        }
        let mut odds = vec![f32::NEG_INFINITY; said.len()];
        for near in near.chunks(BATCH) {
            let mut pairs: Vec<(&str, &str)> = vec![];
            for (i, statement, _) in near {
                pairs.push((said[*i], &statement.text));
                pairs.push((&statement.text, said[*i]));
            }
            let Some(relations) = verifier.relate(&pairs)? else {
                return Ok(None);
            };
            let scores = verifier.verify(&pairs)?;
            for (((i, _, alike), r), s) in near.iter().zip(relations.chunks(2)).zip(scores.chunks(2)) {
                odds[*i] = odds[*i].max(same_odds(*alike, r, s));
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
    let differ = relations.iter().map(|r| r.replaces + r.conflicts).fold(1.0, f32::min);
    let support = scores.iter().map(|s| s.support).fold(0.0, f32::max);
    12.325 * alike + 0.597 * odds(most(Relation::related)) + 0.496 * odds(most(|r| r.same)) - 0.534 * odds(differ) + 0.611 * odds(support)
        - 9.081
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

/// How long a deleted fact is still taken out of what is captured. The turn in which somebody asks to forget it, and
/// often says it once more, is captured only after the memory is gone.
const RECENT_MS: i64 = 3_600_000;
/// The most deletions kept in mind for one agent.
const MAX_RECENT: usize = 64;

/// What was deleted, and until when it is kept in mind.
type Deleted = (Millis, Arc<Statements>);

/// What was deleted within the last hour, by agent. Only in memory: nothing of it is written down.
#[derive(Default)]
pub(crate) struct Recent(Mutex<HashMap<AgentId, Vec<Deleted>>>);

impl Recent {
    pub fn add(&self, agent: &AgentId, now: Millis, statements: &Arc<Statements>) {
        if let Ok(mut all) = self.0.lock() {
            let mine = all.entry(agent.clone()).or_default();
            mine.push((now + RECENT_MS, statements.clone()));
            let too_many = mine.len().saturating_sub(MAX_RECENT);
            mine.drain(..too_many);
        }
    }

    pub fn remove(&self, agent: &AgentId, statements: &Arc<Statements>) {
        if let Ok(mut all) = self.0.lock() {
            if let Some(mine) = all.get_mut(agent) {
                mine.retain(|x| !Arc::ptr_eq(&x.1, statements));
            }
        }
    }

    /// Those of the agent. Forgets what is over for everybody.
    pub fn of(&self, agent: &AgentId, now: Millis) -> Vec<Arc<Statements>> {
        let Ok(mut all) = self.0.lock() else { return vec![] };
        all.retain(|_, mine| {
            mine.retain(|x| x.0 > now);
            !mine.is_empty()
        });
        all.get(agent).into_iter().flatten().map(|x| x.1.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word_for_word(deleted: &[&str], text: &str, cited: bool) -> String {
        let (gone, _) = Statements::of(deleted.iter().copied()).word_for_word(0, &Passage { text, cited });
        cut(text, &gone, GAP)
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

    #[test]
    fn what_was_deleted_is_kept_in_mind_for_an_hour() {
        let (recent, a, b) = (Recent::default(), "agt_a".to_string(), "agt_b".to_string());
        let deleted = Arc::new(Statements::of(["Livia goes to Hill School."].into_iter()));
        recent.add(&a, 0, &deleted);
        assert_eq!((recent.of(&a, RECENT_MS - 1).len(), recent.of(&b, 0).len()), (1, 0));
        assert!(recent.of(&a, RECENT_MS).is_empty() && recent.0.lock().unwrap().is_empty());
        (0..100).for_each(|at| recent.add(&a, at, &deleted));
        assert_eq!(recent.of(&a, 100).len(), MAX_RECENT);
        recent.remove(&a, &deleted);
        assert!(recent.of(&a, 100).is_empty());
    }
}
