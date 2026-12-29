//! What was deleted for good within the last hour. Only in memory: nothing of it is written down.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::pipeline::listen::parts;
use crate::storage::{AgentId, Millis};

use super::said::{words, Statements};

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
    /// The words of the sentences saved on purpose since.
    saved: Until<Vec<String>>,
    /// The answers to deletions, by the key of the call.
    answers: Until<(String, Answer)>,
}

/// What a deletion told: the text and the warnings.
pub(super) type Answer = (String, Vec<String>);

/// By agent.
#[derive(Default)]
pub(crate) struct Recent(Mutex<HashMap<AgentId, Mine>>);

fn keep<T>(all: &mut Until<T>, now: Millis, one: T) {
    all.push((now + RECENT_MS, one));
    let too_many = all.len().saturating_sub(MAX_RECENT);
    all.drain(..too_many);
}

impl Recent {
    /// These were deleted. That they were saved before counts no more.
    pub fn add(&self, agent: &AgentId, now: Millis, statements: &Arc<Statements>) {
        if let Ok(mut all) = self.0.lock() {
            let mine = all.entry(agent.clone()).or_default();
            mine.saved.retain(|s| !statements.has(&s.1));
            keep(&mut mine.deleted, now, statements.clone());
        }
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
        for part in parts(text) {
            let words = words(&text[part]);
            if !words.is_empty() {
                keep(&mut mine.saved, now, words);
            }
        }
    }

    pub fn answered(&self, agent: &AgentId, now: Millis, key: String, answer: Answer) {
        if let Ok(mut all) = self.0.lock() {
            keep(&mut all.entry(agent.clone()).or_default().answers, now, (key, answer));
        }
    }

    pub fn answer(&self, agent: &AgentId, now: Millis, key: &str) -> Option<Answer> {
        let all = self.0.lock().ok()?;
        let mut answers = all.get(agent)?.answers.iter().rev();
        answers.find(|a| a.0 > now && a.1 .0 == key).map(|a| a.1 .1.clone())
    }

    /// What the agent deleted, as one, and the sentences saved since. Forgets what is over for everybody.
    pub fn of(&self, agent: &AgentId, now: Millis) -> (Statements, Vec<Vec<String>>) {
        let (deleted, saved) = self.kept(agent, now);
        (Statements::join(&deleted), saved)
    }

    fn kept(&self, agent: &AgentId, now: Millis) -> (Vec<Arc<Statements>>, Vec<Vec<String>>) {
        let Ok(mut all) = self.0.lock() else {
            return Default::default();
        };
        all.retain(|_, mine| {
            mine.deleted.retain(|x| x.0 > now);
            mine.saved.retain(|x| x.0 > now);
            mine.answers.retain(|x| x.0 > now);
            !mine.deleted.is_empty() || !mine.answers.is_empty()
        });
        let Some(mine) = all.get(agent) else {
            return Default::default();
        };
        let deleted = mine.deleted.iter().map(|x| x.1.clone()).collect();
        (deleted, mine.saved.iter().map(|x| x.1.clone()).collect())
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
        recent.answered(&a, 0, "k".into(), ("ok".into(), vec![]));
        assert_eq!((count(&a, RECENT_MS - 1), count(&b, 0)), (1, 0));
        assert_eq!(recent.answer(&a, 1, "k").unwrap().0, "ok");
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
        recent.add(&a, 2, &deleted);
        assert_eq!(recent.kept(&a, 3).1, [["the", "gate", "is", "blue"]]);
    }
}
