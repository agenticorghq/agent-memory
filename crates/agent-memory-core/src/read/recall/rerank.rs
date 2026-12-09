//! The cross-encoder step (recall §3.7): after fusion, the factors and collapse, the top
//! `recall.rerank_top` candidates are scored jointly with the query by a cross-encoder and
//! reordered by it. Two models may be loaded: the best runs when the call's deadline leaves its
//! budget, else the fast one. The candidates below them keep their order. The scores shown stay the fused
//! scores, handed out again in the new order, so they still fall from first to last.
//!
//! Why this step: RRF keeps ranks but loses margins, and the generators see the query and a memory
//! apart. A cross-encoder reads both together. On LongMemEval-S (round 28) it took turn NDCG@10
//! from 0.736 to 0.824 with the top 20 reordered, on both halves of the fixed split.

use std::time::{Duration, Instant};

use crate::config::RecallConfig;
use crate::ports::Reranker;

/// What the step did, for `meta.degraded` and the trace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Reordered this many candidates with the model at this index of the choices.
    Done { n: usize, model: usize },
    /// Not run: fewer than 2 candidates, an empty query or `rerank_top` 0.
    Skipped,
    /// Not run: no loaded model fits the time left before the deadline (`rerank_late`).
    Late,
    /// No model is loaded, or the chosen one failed (`rerank_unavailable`).
    Unavailable,
}

/// A model recall may use, the time it needs and how many candidates it reorders.
pub struct Choice<'a> {
    pub model: &'a dyn Reranker,
    pub budget: Duration,
    pub top: usize,
}

/// The loaded models in the order recall tries them: the best (`recall.rerank_best_budget_ms`,
/// reordering `best_top`), then the fast one (`recall.rerank_budget_ms`, `fast_top`).
pub fn choices<'a>(
    best: Option<&'a dyn Reranker>,
    fast: Option<&'a dyn Reranker>,
    rc: &RecallConfig,
    best_top: usize,
    fast_top: usize,
) -> Vec<Choice<'a>> {
    [(best, rc.rerank_best_budget_ms, best_top), (fast, rc.rerank_budget_ms, fast_top)]
        .into_iter()
        .filter_map(|(m, ms, top)| {
            m.map(|model| Choice {
                model,
                budget: Duration::from_millis(ms),
                top,
            })
        })
        .collect()
}

/// Reorders the first `top` of `ranked` (the choice's own) with the first of `choices` (best
/// first) that is loaded and whose budget fits in the time left before `deadline`.
pub fn apply<T: Clone>(
    choices: &[Choice<'_>],
    query: &str,
    ranked: &mut [(T, f64)],
    text: impl Fn(&T) -> &str,
    deadline: Option<Instant>,
) -> Outcome {
    if ranked.len() < 2 || query.trim().is_empty() {
        return Outcome::Skipped;
    }
    if choices.is_empty() {
        return Outcome::Unavailable;
    }
    if choices.iter().all(|c| c.top < 2) {
        return Outcome::Skipped;
    }
    let now = Instant::now();
    let ready: Vec<(usize, &Choice<'_>)> = choices.iter().enumerate().filter(|(_, c)| c.model.ready()).collect();
    if ready.is_empty() {
        return Outcome::Unavailable;
    }
    let Some((i, c)) = ready.into_iter().find(|(_, c)| deadline.is_none_or(|d| now + c.budget <= d)) else {
        return Outcome::Late;
    };
    let n = c.top.min(ranked.len());
    if n < 2 {
        return Outcome::Skipped;
    }
    let passages: Vec<&str> = ranked[..n].iter().map(|(m, _)| text(m)).collect();
    match c.model.score(query, &passages) {
        Ok(s) if s.len() == n => {
            reorder(&mut ranked[..n], &s);
            Outcome::Done { n, model: i }
        }
        _ => Outcome::Unavailable,
    }
}

/// Puts `items` in descending `scores` order (ties keep their order) and hands the old scores,
/// highest first, back out in that order.
pub fn reorder<T: Clone>(items: &mut [(T, f64)], scores: &[f32]) {
    let mut fused: Vec<f64> = items.iter().map(|x| x.1).collect();
    fused.sort_by(|a, b| b.total_cmp(a));
    let mut idx: Vec<usize> = (0..items.len()).collect();
    idx.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]).then(a.cmp(&b)));
    let old: Vec<(T, f64)> = items.to_vec();
    for (slot, (&i, s)) in items.iter_mut().zip(idx.iter().zip(fused)) {
        *slot = (old[i].0.clone(), s);
    }
}

/// Scales the scores of the demoted items (feedback, F1) and sorts again, ties keeping their order.
pub fn demote<T>(items: &mut [(T, f64)], factor: impl Fn(&T) -> Option<f64>) {
    let mut any = false;
    for (m, s) in items.iter_mut() {
        if let Some(d) = factor(m) {
            *s *= d;
            any = true;
        }
    }
    if any {
        items.sort_by(|a, b| b.1.total_cmp(&a.1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::EmbedError;

    /// Scores by length (or reversed), loaded or not.
    struct ByLen(bool, bool);
    impl Reranker for ByLen {
        fn ready(&self) -> bool {
            self.0
        }
        fn score(&self, _q: &str, p: &[&str]) -> Result<Vec<f32>, EmbedError> {
            Ok(p.iter().map(|x| if self.1 { -(x.len() as f32) } else { x.len() as f32 }).collect())
        }
    }

    const UP: ByLen = ByLen(true, false);

    fn ranked() -> Vec<(String, f64)> {
        [("a", 0.9), ("ccc", 0.5), ("bb", 0.4), ("dddd", 0.1)]
            .into_iter()
            .map(|(t, s)| (t.to_string(), s))
            .collect()
    }

    fn ch(r: &dyn Reranker, ms: u64, top: usize) -> Choice<'_> {
        Choice {
            model: r,
            budget: Duration::from_millis(ms),
            top,
        }
    }

    fn one(r: &dyn Reranker, ms: u64) -> Vec<Choice<'_>> {
        vec![ch(r, ms, 0)]
    }

    fn run(c: &[Choice<'_>], q: &str, v: &mut [(String, f64)], top: usize, d: Option<Instant>) -> Outcome {
        let c: Vec<Choice<'_>> = c
            .iter()
            .map(|x| ch(x.model, x.budget.as_millis() as u64, if x.top == 0 { top } else { x.top }))
            .collect();
        apply(&c, q, v, |s: &String| s.as_str(), d)
    }

    fn texts(r: &[(String, f64)]) -> Vec<&str> {
        r.iter().map(|x| x.0.as_str()).collect()
    }

    #[test]
    fn reorders_the_top_only_and_keeps_scores_falling() {
        let mut r = ranked();
        assert_eq!(run(&one(&UP, 0), "q", &mut r, 3, None), Outcome::Done { n: 3, model: 0 });
        assert_eq!(texts(&r), ["ccc", "bb", "a", "dddd"]);
        let scores: Vec<f64> = r.iter().map(|x| x.1).collect();
        assert_eq!(scores, [0.9, 0.5, 0.4, 0.1]);
    }

    #[test]
    fn the_best_model_runs_when_the_call_allows_its_time() {
        let (best, fast) = (ByLen(true, true), UP);
        let both = |b: u64, f: u64| vec![ch(&best, b, 0), ch(&fast, f, 0)];
        let soon = Some(Instant::now() + Duration::from_secs(2));
        let mut r = ranked();
        assert_eq!(run(&both(500, 30), "q", &mut r, 4, soon), Outcome::Done { n: 4, model: 0 });
        assert_eq!(texts(&r), ["a", "bb", "ccc", "dddd"]);
        let mut r = ranked();
        assert_eq!(run(&both(5_000, 30), "q", &mut r, 4, soon), Outcome::Done { n: 4, model: 1 });
        assert_eq!(texts(&r), ["dddd", "ccc", "bb", "a"]);
        // The best not loaded: the fast one.
        let off = ByLen(false, true);
        let c = vec![ch(&off, 0, 0), ch(&fast, 0, 0)];
        assert_eq!(run(&c, "q", &mut ranked(), 4, None), Outcome::Done { n: 4, model: 1 });
        // Each model reorders its own depth: the best 4, the fast 2.
        let mut r = ranked();
        assert_eq!(
            apply(&[ch(&best, 0, 4), ch(&fast, 0, 2)], "q", &mut r, |s: &String| s.as_str(), None),
            Outcome::Done { n: 4, model: 0 }
        );
        let mut r2 = ranked();
        let late = Some(Instant::now() + Duration::from_secs(1));
        assert_eq!(
            apply(&[ch(&best, 5_000, 4), ch(&fast, 0, 2)], "q", &mut r2, |s: &String| s.as_str(), late),
            Outcome::Done { n: 2, model: 1 }
        );
        assert_eq!(texts(&r2), ["ccc", "a", "bb", "dddd"]);
        assert_eq!(texts(&r), ["a", "bb", "ccc", "dddd"]);
    }

    #[test]
    fn a_demoted_memory_stays_demoted() {
        let mut r = ranked();
        assert_eq!(run(&one(&UP, 0), "q", &mut r, 4, None), Outcome::Done { n: 4, model: 0 });
        // "dddd" came first; marked not relevant at 0.3 it falls below "bb" (0.4 > 0.9 * 0.3).
        demote(&mut r, |t: &String| (t == "dddd").then_some(0.3));
        assert_eq!(texts(&r), ["ccc", "bb", "dddd", "a"]);
    }

    #[test]
    fn skips_without_time_or_model() {
        let mut r = ranked();
        let now = Some(Instant::now());
        assert_eq!(run(&one(&UP, 5), "q", &mut r, 3, now), Outcome::Late);
        assert_eq!(run(&[], "q", &mut r, 3, None), Outcome::Unavailable);
        assert_eq!(run(&one(&ByLen(false, false), 0), "q", &mut r, 3, None), Outcome::Unavailable);
        assert_eq!(run(&one(&UP, 0), " ", &mut r, 3, None), Outcome::Skipped);
        assert_eq!(run(&one(&UP, 0), "q", &mut r, 0, None), Outcome::Skipped);
        assert_eq!(r[0].0, "a");
    }
}
