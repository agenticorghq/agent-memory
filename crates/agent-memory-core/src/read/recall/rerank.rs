//! The cross-encoder step (recall §3.7): after fusion, the factors and collapse, the top
//! `recall.rerank_top` candidates are scored jointly with the query by a cross-encoder and
//! reordered by it. The candidates below them keep their order. The scores shown stay the fused
//! scores, handed out again in the new order, so they still fall from first to last.
//!
//! Why this step: RRF keeps ranks but loses margins, and the generators see the query and a memory
//! apart. A cross-encoder reads both together. On LongMemEval-S (round 26) it took turn NDCG@10
//! from 0.736 to 0.824 with the top 20 reordered, on both halves of the fixed split.

use std::time::{Duration, Instant};

use crate::ports::Reranker;

/// What the step did, for `meta.degraded` and the trace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Reordered this many candidates.
    Done(usize),
    /// Not run: fewer than 2 candidates, an empty query or `rerank_top` 0.
    Skipped,
    /// Not run: too little time left before the call's deadline (`rerank_late`).
    Late,
    /// The cross-encoder is missing, not loaded or failed (`rerank_unavailable`).
    Unavailable,
}

/// Reorders the first `top` of `ranked` by the cross-encoder, unless less than `budget` is left
/// before `deadline`.
pub fn apply<T: Clone>(
    r: Option<&dyn Reranker>,
    query: &str,
    ranked: &mut [(T, f64)],
    text: impl Fn(&T) -> &str,
    top: usize,
    deadline: Option<Instant>,
    budget: Duration,
) -> Outcome {
    let n = top.min(ranked.len());
    if n < 2 || query.trim().is_empty() {
        return Outcome::Skipped;
    }
    let Some(r) = r.filter(|r| r.ready()) else {
        return Outcome::Unavailable;
    };
    if deadline.is_some_and(|d| Instant::now() + budget > d) {
        return Outcome::Late;
    }
    let passages: Vec<&str> = ranked[..n].iter().map(|(m, _)| text(m)).collect();
    match r.score(query, &passages) {
        Ok(s) if s.len() == n => {
            reorder(&mut ranked[..n], &s);
            Outcome::Done(n)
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

    struct ByLen;
    impl Reranker for ByLen {
        fn ready(&self) -> bool {
            true
        }
        fn score(&self, _q: &str, p: &[&str]) -> Result<Vec<f32>, EmbedError> {
            Ok(p.iter().map(|x| x.len() as f32).collect())
        }
    }

    fn ranked() -> Vec<(String, f64)> {
        [("a", 0.9), ("ccc", 0.5), ("bb", 0.4), ("dddd", 0.1)]
            .into_iter()
            .map(|(t, s)| (t.to_string(), s))
            .collect()
    }

    fn run(r: Option<&dyn Reranker>, q: &str, v: &mut [(String, f64)], top: usize, d: Option<Instant>, b: u64) -> Outcome {
        apply(r, q, v, |s: &String| s.as_str(), top, d, Duration::from_millis(b))
    }

    #[test]
    fn reorders_the_top_only_and_keeps_scores_falling() {
        let mut r = ranked();
        assert_eq!(run(Some(&ByLen), "q", &mut r, 3, None, 0), Outcome::Done(3));
        let texts: Vec<&str> = r.iter().map(|x| x.0.as_str()).collect();
        assert_eq!(texts, ["ccc", "bb", "a", "dddd"]);
        let scores: Vec<f64> = r.iter().map(|x| x.1).collect();
        assert_eq!(scores, [0.9, 0.5, 0.4, 0.1]);
    }

    #[test]
    fn a_demoted_memory_stays_demoted() {
        let mut r = ranked();
        assert_eq!(run(Some(&ByLen), "q", &mut r, 4, None, 0), Outcome::Done(4));
        // "dddd" came first; marked not relevant at 0.3 it falls below "bb" (0.4 > 0.9 * 0.3).
        demote(&mut r, |t: &String| (t == "dddd").then_some(0.3));
        let texts: Vec<&str> = r.iter().map(|x| x.0.as_str()).collect();
        assert_eq!(texts, ["ccc", "bb", "dddd", "a"]);
    }

    #[test]
    fn skips_without_time_or_model() {
        let mut r = ranked();
        let now = Instant::now();
        assert_eq!(run(Some(&ByLen), "q", &mut r, 3, Some(now), 5), Outcome::Late);
        assert_eq!(run(None, "q", &mut r, 3, None, 0), Outcome::Unavailable);
        assert_eq!(run(Some(&ByLen), " ", &mut r, 3, None, 0), Outcome::Skipped);
        assert_eq!(run(Some(&ByLen), "q", &mut r, 0, None, 0), Outcome::Skipped);
        assert_eq!(r[0].0, "a");
    }
}
