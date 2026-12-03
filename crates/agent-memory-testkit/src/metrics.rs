//! The metrics of evaluation §3 that a step's data allows, and their aggregation per file, with
//! the gated values of evaluation §4 and the E1 exit (plan A1a-2, A1a-3).

use serde_json::{json, Value};

/// One ranking of a recall step: the hybrid as answered, or a bench ablation (S3 runs every query
/// lexical only, vector only, lexical + vector, and lexical with the unwindowed shape).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ranking {
    pub mode: String,
    pub recall: f64,
    pub ndcg: f64,
    /// The returned refs, in order.
    pub refs: Vec<String>,
    /// Whether the vector generator ran (no `vector_*` in `meta.degraded`).
    pub vector_ran: bool,
}

/// What one step contributed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StepMetrics {
    pub id: Option<String>,
    pub subset: Option<String>,
    pub recall: Option<f64>,
    pub ndcg: Option<f64>,
    pub clr: Option<f64>,
    pub history_recall: Option<f64>,
    pub rule_recall: Option<f64>,
    pub conflict_precision: Option<f64>,
    pub conflict_recall: Option<f64>,
    pub unresolved_honest: Option<bool>,
    /// Check steps of a high-fan-out fixture: the expected verdict and conflicts were found.
    pub check_complete: Option<bool>,
    /// `about` resolution: (true positive, false positive, false negative).
    pub resolution: Option<(u32, u32, u32)>,
    /// `about` steps that expect `ambiguous`: whether it was reported.
    pub ambiguity: Option<bool>,
    /// Recall steps: whether the vector generator ran.
    pub vector_ran: Option<bool>,
    pub rankings: Vec<Ranking>,
}

/// A metric aggregated over steps, with its gate (evaluation §3).
#[derive(Debug, Clone, PartialEq)]
pub struct Metric {
    pub name: String,
    pub value: Option<f64>,
    pub samples: usize,
    pub gate: Option<(&'static str, f64)>,
    pub note: Option<String>,
}

impl Metric {
    fn new(name: impl Into<String>, value: Option<f64>, samples: usize, gate: Option<(&'static str, f64)>) -> Metric {
        Metric {
            name: name.into(),
            value,
            samples,
            gate,
            note: None,
        }
    }

    pub fn verdict(&self) -> &'static str {
        match (self.value, self.gate) {
            (None, _) => "n/a",
            (Some(_), None) => "reported",
            (Some(v), Some(("<=", g))) => {
                if v <= g + 1e-9 {
                    "pass"
                } else {
                    "fail"
                }
            }
            (Some(v), Some((_, g))) => {
                if v + 1e-9 >= g {
                    "pass"
                } else {
                    "fail"
                }
            }
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "metric": self.name, "value": self.value, "samples": self.samples,
            "gate": self.gate.map(|(op, g)| format!("{op} {g}")), "baseline": null, "delta": null,
            "verdict": self.verdict(), "note": self.note,
        })
    }
}

fn mean(xs: &[f64]) -> Option<f64> {
    (!xs.is_empty()).then(|| xs.iter().sum::<f64>() / xs.len() as f64)
}

fn ranking<'a>(s: &'a StepMetrics, mode: &str) -> Option<&'a Ranking> {
    s.rankings.iter().find(|r| r.mode == mode)
}

/// Mean recall and NDCG of a mode over the steps of a subset (`None`: every subset).
fn mode_means(steps: &[StepMetrics], subset: Option<&str>, mode: &str) -> (Vec<f64>, Vec<f64>) {
    let rs: Vec<&Ranking> = steps
        .iter()
        .filter(|s| subset.is_none_or(|x| s.subset.as_deref() == Some(x)))
        .filter_map(|s| ranking(s, mode))
        .collect();
    (rs.iter().map(|r| r.recall).collect(), rs.iter().map(|r| r.ndcg).collect())
}

/// Aggregates step metrics (`k` names Recall@K and NDCG@K).
pub fn aggregate(steps: &[StepMetrics]) -> Vec<Metric> {
    let col = |f: fn(&StepMetrics) -> Option<f64>| -> Vec<f64> { steps.iter().filter_map(f).collect() };
    let max = |xs: Vec<f64>| xs.into_iter().fold(None, |m: Option<f64>, x| Some(m.map_or(x, |m| m.max(x))));
    let bools =
        |f: fn(&StepMetrics) -> Option<bool>| -> Vec<f64> { steps.iter().filter_map(f).map(|b| if b { 1.0 } else { 0.0 }).collect() };
    let recall = col(|s| s.recall);
    let ndcg = col(|s| s.ndcg);
    let clr = col(|s| s.clr);
    let hist = col(|s| s.history_recall);
    let rules = col(|s| s.rule_recall);
    let cp = col(|s| s.conflict_precision);
    let cr = col(|s| s.conflict_recall);
    let honest = bools(|s| s.unresolved_honest);
    let complete = bools(|s| s.check_complete);
    let mut out = vec![
        Metric::new("recall@k", mean(&recall), recall.len(), None),
        Metric::new("ndcg@k", mean(&ndcg), ndcg.len(), None),
        Metric::new("contradiction_leakage", max(clr.clone()), clr.len(), Some(("<=", 0.0))),
        Metric::new("history_recall", mean(&hist), hist.len(), None),
        Metric::new("rule_recall", mean(&rules), rules.len(), Some((">=", 1.0))),
        Metric::new("conflict_precision", mean(&cp), cp.len(), Some((">=", 1.0))),
        Metric::new("conflict_recall", mean(&cr), cr.len(), Some((">=", 1.0))),
        Metric::new("unresolved_honesty", mean(&honest), honest.len(), Some((">=", 1.0))),
        Metric::new("check_completeness", mean(&complete), complete.len(), Some((">=", 1.0))),
    ];
    // Entity resolution (S11): precision >= 0.95, ambiguity always reported.
    let (tp, fp, fn_) = steps
        .iter()
        .filter_map(|s| s.resolution)
        .fold((0u32, 0u32, 0u32), |a, r| (a.0 + r.0, a.1 + r.1, a.2 + r.2));
    let n_res = steps.iter().filter(|s| s.resolution.is_some()).count();
    if n_res > 0 {
        let p = if tp + fp == 0 { 1.0 } else { f64::from(tp) / f64::from(tp + fp) };
        let r = if tp + fn_ == 0 { 1.0 } else { f64::from(tp) / f64::from(tp + fn_) };
        out.push(Metric::new("entity_resolution_precision", Some(p), n_res, Some((">=", 0.95))));
        out.push(Metric::new("entity_resolution_recall", Some(r), n_res, None));
    }
    let amb = bools(|s| s.ambiguity);
    let mut m = Metric::new("ambiguity_reported", mean(&amb), amb.len(), Some((">=", 1.0)));
    if amb.is_empty() && n_res > 0 {
        m.note = Some("no ambiguity step in this phase (two people with one name is P1b)".into());
    }
    out.push(m);
    let vec_steps: Vec<bool> = steps.iter().filter_map(|s| s.vector_ran).collect();
    if !vec_steps.is_empty() {
        let skipped = vec_steps.iter().filter(|v| !**v).count();
        let mut m = Metric::new("recall_steps_without_vectors", Some(skipped as f64), vec_steps.len(), None);
        m.note = Some(format!(
            "{skipped} of {} recall steps ran without the vector generator",
            vec_steps.len()
        ));
        out.push(m);
    }
    out.extend(ablations(steps));
    out
}

/// S3's per-subset rankings and gates: hybrid vs lexical-only Recall@K on paraphrases (+10 points,
/// with the real embedder), the frequent-term shape vs the unwindowed one (within 1 point of
/// NDCG@K), and the small-store cases `lx17`, `lx18` (lexical list non-empty and equal to plain
/// BM25).
fn ablations(steps: &[StepMetrics]) -> Vec<Metric> {
    if !steps.iter().any(|s| !s.rankings.is_empty()) {
        return vec![];
    }
    let mut out = Vec::new();
    let mut subsets: Vec<String> = steps.iter().filter_map(|s| s.subset.clone()).collect();
    subsets.sort();
    subsets.dedup();
    for subset in &subsets {
        for mode in ["hybrid", "lexical", "vector", "lexical+vector"] {
            let (r, n) = mode_means(steps, Some(subset), mode);
            if !r.is_empty() {
                out.push(Metric::new(format!("recall@k/{subset}/{mode}"), mean(&r), r.len(), None));
                out.push(Metric::new(format!("ndcg@k/{subset}/{mode}"), mean(&n), n.len(), None));
            }
        }
    }
    let vectors = steps.iter().filter_map(|s| ranking(s, "vector")).any(|r| r.vector_ran);
    let (hy, _) = mode_means(steps, Some("paraphrase"), "hybrid");
    let (lx, _) = mode_means(steps, Some("paraphrase"), "lexical");
    let mut m = Metric::new(
        "paraphrase_recall@k_hybrid_minus_lexical",
        if vectors {
            mean(&hy).zip(mean(&lx)).map(|(a, b)| a - b)
        } else {
            None
        },
        hy.len(),
        Some((">=", 0.10)),
    );
    if !vectors {
        m.note = Some("not measured: the vector generator did not run (set AGENT_MEMORY_MODEL_DIR)".into());
    }
    out.push(m);
    let (_, shape) = mode_means(steps, None, "lexical");
    let (_, plain) = mode_means(steps, None, "lexical_unwindowed");
    let (_, nofloor) = mode_means(steps, None, "lexical_no_floor");
    let mut m = Metric::new(
        "lexical_ndcg@k_shape_minus_unwindowed",
        mean(&shape).zip(mean(&plain)).map(|(a, b)| a - b),
        shape.len(),
        Some((">=", -0.01)),
    );
    if let Some(d) = mean(&nofloor).zip(mean(&plain)).map(|(a, b)| a - b) {
        m.note = Some(format!(
            "this store is below the 500-row floor, so the shape is plain BM25 here; the 2 % rule without the floor: {d:+.3}"
        ));
    }
    out.push(m);
    let small: Vec<f64> = steps
        .iter()
        .filter(|s| matches!(s.id.as_deref(), Some("lx17" | "lx18")))
        .filter_map(|s| {
            let (a, b) = (ranking(s, "lexical")?, ranking(s, "lexical_unwindowed")?);
            Some(if !a.refs.is_empty() && a.refs == b.refs { 1.0 } else { 0.0 })
        })
        .collect();
    out.push(Metric::new(
        "small_store_cases_lx17_lx18",
        mean(&small),
        small.len(),
        Some((">=", 1.0)),
    ));
    out
}

/// Recall@K and authority-weighted NDCG@K of a returned list against graded `R*` (evaluation §3).
pub fn rank_metrics(graded: &[(String, u8)], returned: &[String], k: usize) -> (f64, f64) {
    let list: Vec<&String> = returned.iter().take(k).collect();
    let found = graded.iter().filter(|(r, _)| list.contains(&r)).count();
    let recall = found as f64 / graded.len().max(1) as f64;
    let gains: Vec<f64> = list
        .iter()
        .map(|r| {
            graded
                .iter()
                .find(|(x, _)| x == *r)
                .map(|(_, g)| f64::from((1u32 << g) - 1))
                .unwrap_or(0.0)
        })
        .collect();
    let dcg: f64 = gains.iter().enumerate().map(|(i, g)| g / ((i + 2) as f64).log2()).sum();
    let mut ideal: Vec<f64> = graded.iter().map(|(_, g)| f64::from((1u32 << g) - 1)).collect();
    ideal.sort_by(|a, b| b.total_cmp(a));
    let idcg: f64 = ideal.iter().take(k).enumerate().map(|(i, g)| g / ((i + 2) as f64).log2()).sum();
    (recall, if idcg > 0.0 { (dcg / idcg).max(0.0) } else { 0.0 })
}
