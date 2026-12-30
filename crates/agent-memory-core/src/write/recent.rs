//! What was deleted for good within the last hour. Only in memory: nothing of it is written down.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use crate::pipeline::listen::parts;
use crate::storage::{AgentId, Millis};

use super::forget_said::Plan;
use super::said::{words, Statements, FEW_WORDS};

/// How long a deleted fact is still taken out of what is captured. The turn in which somebody asks to forget it, and
/// often says it once more, is captured only after the memory is gone.
const RECENT_MS: i64 = 3_600_000;
/// The most deletions, and the most of everything else, kept in mind for one agent.
const MAX_RECENT: usize = 64;

/// Something, and until when it is kept in mind.
type Until<T> = Vec<(Millis, T)>;

#[derive(Default)]
struct Mine {
    deleted: Until<Arc<Statements>>,
    /// The words of each sentence that an answer to a deletion quoted, or a dry run before it.
    quoted: Until<Vec<Vec<String>>>,
    /// The words of each sentence in what was saved on purpose since.
    saved: Until<Vec<Vec<String>>>,
    /// The answers to deletions, by the key of the call.
    answers: Until<(String, Arc<Plan>)>,
}

/// By agent.
#[derive(Default)]
pub(crate) struct Recent(Mutex<HashMap<AgentId, Mine>>);

fn keep<T>(all: &mut Until<T>, now: Millis, one: T) {
    all.push((now + RECENT_MS, one));
    let too_many = all.len().saturating_sub(MAX_RECENT);
    all.drain(..too_many);
}

/// The words of sentences that were saved on purpose.
pub(super) struct Saved(Vec<Vec<String>>);

impl Saved {
    /// Whether one of them is this place, holds it or is held by it. A few words ("Livia.") only count as all of it.
    pub fn has(&self, said: &str) -> bool {
        let said = words(said);
        let holds = |long: &[String], short: &[String]| short.len() >= FEW_WORDS && long.windows(short.len()).any(|w| w == short);
        self.0.iter().any(|s| *s == said || holds(s, &said) || holds(&said, s))
    }
}

impl Recent {
    /// These were deleted. That they were saved before counts no more.
    pub fn add(&self, agent: &AgentId, now: Millis, statements: &Arc<Statements>) {
        if let Ok(mut all) = self.0.lock() {
            let mine = all.entry(agent.clone()).or_default();
            mine.saved.iter_mut().for_each(|s| s.1.retain(|words| !statements.has(words)));
            keep(&mut mine.deleted, now, statements.clone());
        }
    }

    /// These sentences were quoted in answers. There they are not to be stored again.
    pub fn quoted(&self, agent: &AgentId, now: Millis, sentences: Vec<Vec<String>>) {
        if let Some(mut all) = self.0.lock().ok().filter(|_| !sentences.is_empty()) {
            keep(&mut all.entry(agent.clone()).or_default().quoted, now, sentences);
        }
    }

    /// What was quoted within the last hour.
    pub(super) fn quotes(&self, agent: &AgentId, now: Millis) -> HashSet<Vec<String>> {
        let all = self.0.lock().ok();
        let quoted = all.as_ref().and_then(|all| all.get(agent)).map(|mine| &mine.quoted);
        quoted
            .into_iter()
            .flatten()
            .filter(|x| x.0 > now)
            .flat_map(|x| x.1.clone())
            .collect()
    }

    pub fn remove(&self, agent: &AgentId, statements: &[Arc<Statements>]) {
        if let Some(mine) = self.0.lock().ok().as_mut().and_then(|all| all.get_mut(agent)) {
            mine.deleted.retain(|x| !statements.iter().any(|s| Arc::ptr_eq(&x.1, s)));
        }
    }

    /// Somebody saved this text, so a conversation may say it again: a deletion took it along by mistake, or it is true again.
    pub fn saved(&self, agent: &AgentId, now: Millis, text: &str) {
        let mut all = self.0.lock().ok();
        let Some(mine) = all.as_mut().and_then(|all| all.get_mut(agent)).filter(|m| !m.deleted.is_empty()) else {
            return;
        };
        let sentences = parts(text).into_iter().map(|part| words(&text[part]));
        keep(&mut mine.saved, now, sentences.filter(|w| !w.is_empty()).collect());
    }

    pub(super) fn answered(&self, agent: &AgentId, now: Millis, key: String, answer: Arc<Plan>) {
        if let Ok(mut all) = self.0.lock() {
            keep(&mut all.entry(agent.clone()).or_default().answers, now, (key, answer));
        }
    }

    pub(super) fn answer(&self, agent: &AgentId, now: Millis, key: &str) -> Option<Arc<Plan>> {
        let all = self.0.lock().ok()?;
        let mut answers = all.get(agent)?.answers.iter().rev();
        answers.find(|a| a.0 > now && a.1 .0 == key).map(|a| a.1 .1.clone())
    }

    /// What the agent deleted, as one, and the sentences saved since. Forgets what is over for everybody.
    pub(super) fn of(&self, agent: &AgentId, now: Millis) -> (Statements, Saved) {
        let (deleted, saved) = self.kept(agent, now);
        (Statements::join(&deleted), Saved(saved))
    }

    fn kept(&self, agent: &AgentId, now: Millis) -> (Vec<Arc<Statements>>, Vec<Vec<String>>) {
        let Ok(mut all) = self.0.lock() else {
            return Default::default();
        };
        all.retain(|_, mine| {
            mine.deleted.retain(|x| x.0 > now);
            mine.quoted.retain(|x| x.0 > now);
            mine.saved.retain(|x| x.0 > now);
            mine.answers.retain(|x| x.0 > now);
            !mine.deleted.is_empty() || !mine.quoted.is_empty() || !mine.answers.is_empty()
        });
        let Some(mine) = all.get(agent) else {
            return Default::default();
        };
        let deleted = mine.deleted.iter().map(|x| x.1.clone()).collect();
        (deleted, mine.saved.iter().flat_map(|x| x.1.clone()).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_deleted_is_kept_in_mind_for_an_hour() {
        let (recent, a, b) = (Recent::default(), "agt_a".to_string(), "agt_b".to_string());
        let deleted = Arc::new(Statements::of(["Livia goes to Hill School."]));
        let count = |agent, now| recent.kept(agent, now).0.len();
        recent.add(&a, 0, &deleted);
        recent.answered(&a, 0, "k".into(), Arc::default());
        assert_eq!((count(&a, RECENT_MS - 1), count(&b, 0)), (1, 0));
        assert!(recent.answer(&a, 1, "k").is_some());
        assert!(recent.answer(&a, 1, "other").is_none() && recent.answer(&a, RECENT_MS, "k").is_none());
        assert_eq!(count(&a, RECENT_MS), 0);
        assert!(recent.0.lock().unwrap().is_empty());
        (0..100).for_each(|at| recent.add(&a, at, &deleted));
        assert_eq!(count(&a, 100), MAX_RECENT);
        recent.remove(&a, &[deleted]);
        assert_eq!(count(&a, 100), 0);
    }

    #[test]
    fn what_is_saved_again_may_be_said() {
        let (recent, a) = (Recent::default(), "agt_a".to_string());
        let deleted = Arc::new(Statements::of(["Livia goes to Hill School."]));
        recent.saved(&a, 0, "Livia goes to Hill School.");
        assert!(recent.kept(&a, 0).1.is_empty(), "nothing was deleted");
        recent.add(&a, 0, &deleted);
        recent.saved(&a, 0, "Livia goes to Hill School. The gate is blue.");
        assert_eq!(recent.kept(&a, 1).1.len(), 2);
        let saved = Saved(recent.kept(&a, 1).1);
        assert!(saved.has("livia goes to hill school") && saved.has("Livia goes to Hill School now") && saved.has("gate is blue"));
        assert!(!saved.has("The gate") && !Saved(vec![words("Livia.")]).has("Livia goes to Hill School."));
        recent.add(&a, 2, &deleted);
        assert_eq!(recent.kept(&a, 3).1, [["the", "gate", "is", "blue"]]);
    }
}
