//! The metrics of evaluation §3 that a step's data allows, and their aggregation per file.

use serde_json::{json, Value};

/// What one step contributed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StepMetrics {
    pub recall: Option<f64>,
    pub ndcg: Option<f64>,
    pub clr: Option<f64>,
    pub history_recall: Option<f64>,
    pub rule_recall: Option<f64>,
    pub conflict_precision: Option<f64>,
    pub conflict_recall: Option<f64>,
    pub unresolved_honest: Option<bool>,
}

/// A metric aggregated over steps, with its gate (evaluation §3).
#[derive(Debug, Clone, PartialEq)]
pub struct Metric {
    pub name: &'static str,
    pub value: Option<f64>,
    pub samples: usize,
    pub gate: Option<(&'static str, f64)>,
}

impl Metric {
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
            "verdict": self.verdict(),
        })
    }
}

fn mean(xs: &[f64]) -> Option<f64> {
    (!xs.is_empty()).then(|| xs.iter().sum::<f64>() / xs.len() as f64)
}

/// Aggregates step metrics (`k` names Recall@K and NDCG@K).
pub fn aggregate(steps: &[StepMetrics]) -> Vec<Metric> {
    let col = |f: fn(&StepMetrics) -> Option<f64>| -> Vec<f64> { steps.iter().filter_map(f).collect() };
    let max = |xs: Vec<f64>| xs.into_iter().fold(None, |m: Option<f64>, x| Some(m.map_or(x, |m| m.max(x))));
    let recall = col(|s| s.recall);
    let ndcg = col(|s| s.ndcg);
    let clr = col(|s| s.clr);
    let hist = col(|s| s.history_recall);
    let rules = col(|s| s.rule_recall);
    let cp = col(|s| s.conflict_precision);
    let cr = col(|s| s.conflict_recall);
    let honest: Vec<f64> = steps
        .iter()
        .filter_map(|s| s.unresolved_honest.map(|b| if b { 1.0 } else { 0.0 }))
        .collect();
    vec![
        Metric {
            name: "recall@k",
            value: mean(&recall),
            samples: recall.len(),
            gate: None,
        },
        Metric {
            name: "ndcg@k",
            value: mean(&ndcg),
            samples: ndcg.len(),
            gate: None,
        },
        Metric {
            name: "contradiction_leakage",
            value: max(clr.clone()),
            samples: clr.len(),
            gate: Some(("<=", 0.0)),
        },
        Metric {
            name: "history_recall",
            value: mean(&hist),
            samples: hist.len(),
            gate: None,
        },
        Metric {
            name: "rule_recall",
            value: mean(&rules),
            samples: rules.len(),
            gate: Some((">=", 1.0)),
        },
        Metric {
            name: "conflict_precision",
            value: mean(&cp),
            samples: cp.len(),
            gate: Some((">=", 1.0)),
        },
        Metric {
            name: "conflict_recall",
            value: mean(&cr),
            samples: cr.len(),
            gate: Some((">=", 1.0)),
        },
        Metric {
            name: "unresolved_honesty",
            value: mean(&honest),
            samples: honest.len(),
            gate: Some((">=", 1.0)),
        },
    ]
}
