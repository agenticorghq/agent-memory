//! LongMemEval's official retrieval metrics: a line-by-line port of `src/retrieval/eval_utils.py`
//! (commit 9e0b455f) through the spike's Python port (`spikes/lme-baseline/py/common.py`):
//! `recall_any@k`, `recall_all@k` and `ndcg_any@k` (binary relevance; the DCG that discounts rank
//! `i` (from 2) by `log2(i)`), the turn-to-session aggregation, and the official averaging (abstention
//! questions and questions without a user evidence turn skipped). `tools/lme_crosscheck.py`
//! recomputes every number with the spike's Python port from the ranking files.

/// The cut-offs of the official script.
pub const KS: [usize; 6] = [1, 3, 5, 10, 30, 50];

/// The three metrics at one `k`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct At {
    pub recall_any: f64,
    pub recall_all: f64,
    pub ndcg_any: f64,
}

/// One question's metrics at every `k`, turn level and session level (from turns).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct QMetrics {
    pub turn: Vec<At>,
    pub session: Vec<At>,
}

fn dcg(rel: &[f64], k: usize) -> f64 {
    let r = &rel[..rel.len().min(k)];
    match r.split_first() {
        None => 0.0,
        Some((first, rest)) => first + rest.iter().enumerate().map(|(i, x)| x / ((i + 2) as f64).log2()).sum::<f64>(),
    }
}

fn ndcg(rankings: &[usize], correct: &[String], corpus: &[String], k: usize) -> f64 {
    let relevances: Vec<f64> = corpus.iter().map(|d| f64::from(u8::from(correct.contains(d)))).collect();
    let sorted: Vec<f64> = rankings.iter().take(k).map(|&i| relevances[i]).collect();
    let mut ideal = relevances.clone();
    ideal.sort_by(|a, b| b.total_cmp(a));
    let ideal_dcg = dcg(&ideal, k);
    if ideal_dcg == 0.0 {
        return 0.0;
    }
    dcg(&sorted, k) / ideal_dcg
}

/// `evaluate_retrieval`.
pub fn evaluate(rankings: &[usize], correct: &[String], corpus: &[String], k: usize) -> At {
    let recalled: std::collections::HashSet<&String> = rankings.iter().take(k).map(|&i| &corpus[i]).collect();
    At {
        recall_any: f64::from(u8::from(correct.iter().any(|d| recalled.contains(d)))),
        recall_all: f64::from(u8::from(correct.iter().all(|d| recalled.contains(d)))),
        ndcg_any: ndcg(rankings, correct, corpus, k),
    }
}

fn strip_turn(id: &str) -> String {
    match id.rsplit_once('_') {
        Some((s, _)) => s.to_string(),
        None => String::new(),
    }
}

/// `evaluate_retrieval_turn2session`: sessions of the turn ranking, `k` widened until `k`
/// distinct sessions are in (or the corpus is exhausted).
pub fn evaluate_turn2session(rankings: &[usize], correct: &[String], corpus: &[String], k: usize) -> At {
    let mut c: Vec<String> = correct.iter().map(|d| strip_turn(d)).collect();
    c.sort();
    c.dedup();
    let corpus_s: Vec<String> = corpus.iter().map(|d| strip_turn(d)).collect();
    let distinct = |ek: usize| {
        rankings
            .iter()
            .take(ek)
            .map(|&i| &corpus_s[i])
            .collect::<std::collections::HashSet<_>>()
            .len()
    };
    let mut ek = k;
    while ek <= corpus_s.len() && distinct(ek) < k {
        ek += 1;
    }
    evaluate(rankings, &c, &corpus_s, ek)
}

/// `metrics_for(rankings, corpus_ids, "turn")`: the positives are the corpus ids containing
/// `answer`.
pub fn metrics_for(rankings: &[usize], corpus: &[String]) -> QMetrics {
    let mut correct: Vec<String> = corpus.iter().filter(|d| d.contains("answer")).cloned().collect();
    correct.sort();
    correct.dedup();
    QMetrics {
        turn: KS.iter().map(|&k| evaluate(rankings, &correct, corpus, k)).collect(),
        session: KS.iter().map(|&k| evaluate_turn2session(rankings, &correct, corpus, k)).collect(),
    }
}

/// Means of a set of questions' metrics.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mean {
    pub n: usize,
    pub turn: Vec<At>,
    pub session: Vec<At>,
}

pub fn mean<'a>(qs: impl IntoIterator<Item = &'a QMetrics>) -> Mean {
    let mut m = Mean {
        n: 0,
        turn: vec![At::default(); KS.len()],
        session: vec![At::default(); KS.len()],
    };
    for q in qs {
        m.n += 1;
        for (acc, x) in m.turn.iter_mut().zip(&q.turn).chain(m.session.iter_mut().zip(&q.session)) {
            acc.recall_any += x.recall_any;
            acc.recall_all += x.recall_all;
            acc.ndcg_any += x.ndcg_any;
        }
    }
    if m.n > 0 {
        let n = m.n as f64;
        for a in m.turn.iter_mut().chain(m.session.iter_mut()) {
            a.recall_any /= n;
            a.recall_all /= n;
            a.ndcg_any /= n;
        }
    }
    m
}

/// The index of `k` in [`KS`].
pub fn ki(k: usize) -> usize {
    KS.iter().position(|&x| x == k).unwrap_or(0)
}

impl Mean {
    /// `{"turn": {"recall_any@1": ..}, "session": {..}}` as the spike's retrieval.json averages.
    pub fn to_json(&self) -> serde_json::Value {
        let level = |v: &[At]| {
            let mut o = serde_json::Map::new();
            for (k, a) in KS.iter().zip(v) {
                o.insert(format!("recall_any@{k}"), a.recall_any.into());
                o.insert(format!("recall_all@{k}"), a.recall_all.into());
                o.insert(format!("ndcg_any@{k}"), a.ndcg_any.into());
            }
            serde_json::Value::Object(o)
        };
        serde_json::json!({"n": self.n, "turn": level(&self.turn), "session": level(&self.session)})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn toy_case_matches_the_official_definitions() {
        // Corpus: two sessions; evidence turns a_1 and a_3 of session "answer_x".
        let corpus = ids(&["s_1", "answer_x_1", "noans_x_2", "answer_x_3", "t_1"]);
        // Ranked: s_1, answer_x_3, t_1, answer_x_1.
        let m = metrics_for(&[0, 3, 4, 1], &corpus);
        let at = |k| m.turn[ki(k)];
        assert_eq!((at(1).recall_any, at(1).recall_all), (0.0, 0.0));
        assert_eq!((at(3).recall_any, at(3).recall_all), (1.0, 0.0));
        assert_eq!(at(5).recall_all, 1.0);
        // DCG@3 = 0 + 1/log2(2) + 0 = 1; ideal = 1 + 1/log2(2) = 2.
        assert!((at(3).ndcg_any - 0.5).abs() < 1e-12);
        // Sessions: s, answer_x, t, answer_x, ...; positives {answer_x} (noans_x is another id).
        let s = m.session[ki(1)];
        assert_eq!((s.recall_any, s.recall_all), (0.0, 0.0));
        assert_eq!(m.session[ki(3)].recall_all, 1.0);
    }
}
