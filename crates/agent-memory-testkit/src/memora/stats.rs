//! Memora per-task aggregate stats and per-persona checkpoint persistence.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Value, json};

#[derive(Debug, Default, Clone)]
pub(crate) struct TaskStats {
    pub questions: usize,
    pub def_fama_sum: f64,
    pub def_mpa_sum: f64,
    pub def_faa_sum: f64,
    pub def_faa_n: usize,
    pub def_abstained: usize,
    pub rdr_fama_sum: f64,
    pub rdr_mpa_sum: f64,
    pub rdr_faa_sum: f64,
    pub rdr_faa_n: usize,
    pub rdr_ndcg10_sum: f64,
    pub rdr_ndcg_n: usize,
}

impl TaskStats {
    pub(crate) fn merge(&mut self, o: &TaskStats) {
        self.questions += o.questions;
        self.def_fama_sum += o.def_fama_sum;
        self.def_mpa_sum += o.def_mpa_sum;
        self.def_faa_sum += o.def_faa_sum;
        self.def_faa_n += o.def_faa_n;
        self.def_abstained += o.def_abstained;
        self.rdr_fama_sum += o.rdr_fama_sum;
        self.rdr_mpa_sum += o.rdr_mpa_sum;
        self.rdr_faa_sum += o.rdr_faa_sum;
        self.rdr_faa_n += o.rdr_faa_n;
        self.rdr_ndcg10_sum += o.rdr_ndcg10_sum;
        self.rdr_ndcg_n += o.rdr_ndcg_n;
    }

    pub(crate) fn to_raw_json(&self) -> Value {
        json!({
            "questions": self.questions,
            "def_fama_sum": self.def_fama_sum,
            "def_mpa_sum": self.def_mpa_sum,
            "def_faa_sum": self.def_faa_sum,
            "def_faa_n": self.def_faa_n,
            "def_abstained": self.def_abstained,
            "rdr_fama_sum": self.rdr_fama_sum,
            "rdr_mpa_sum": self.rdr_mpa_sum,
            "rdr_faa_sum": self.rdr_faa_sum,
            "rdr_faa_n": self.rdr_faa_n,
            "rdr_ndcg10_sum": self.rdr_ndcg10_sum,
            "rdr_ndcg_n": self.rdr_ndcg_n,
        })
    }

    pub(crate) fn from_raw_json(v: &Value) -> Self {
        let u = |k: &str| v.get(k).and_then(Value::as_u64).unwrap_or(0) as usize;
        let f = |k: &str| v.get(k).and_then(Value::as_f64).unwrap_or(0.0);
        Self {
            questions: u("questions"),
            def_fama_sum: f("def_fama_sum"),
            def_mpa_sum: f("def_mpa_sum"),
            def_faa_sum: f("def_faa_sum"),
            def_faa_n: u("def_faa_n"),
            def_abstained: u("def_abstained"),
            rdr_fama_sum: f("rdr_fama_sum"),
            rdr_mpa_sum: f("rdr_mpa_sum"),
            rdr_faa_sum: f("rdr_faa_sum"),
            rdr_faa_n: u("rdr_faa_n"),
            rdr_ndcg10_sum: f("rdr_ndcg10_sum"),
            rdr_ndcg_n: u("rdr_ndcg_n"),
        }
    }

    pub(crate) fn to_json(&self) -> Value {
        let pct = |s: f64, n: usize| if n == 0 { 0.0 } else { s * 100.0 / n as f64 };
        json!({
            "questions": self.questions,
            "default_recall": {
                "retrieval_fama": pct(self.def_fama_sum, self.questions),
                "mpa_pct": pct(self.def_mpa_sum, self.questions),
                "faa_pct": pct(self.def_faa_sum, self.def_faa_n),
                "abstain_pct": pct(self.def_abstained as f64, self.questions),
            },
            "reader_recall": {
                "retrieval_fama": pct(self.rdr_fama_sum, self.questions),
                "mpa_pct": pct(self.rdr_mpa_sum, self.questions),
                "faa_pct": pct(self.rdr_faa_sum, self.rdr_faa_n),
                "ndcg10": if self.rdr_ndcg_n == 0 { 0.0 } else { self.rdr_ndcg10_sum / self.rdr_ndcg_n as f64 },
            }
        })
    }
}

pub(crate) struct PersonaResult {
    pub period: String,
    pub persona: String,
    pub sessions: usize,
    pub turns: usize,
    pub remembers: usize,
    pub ingest_ms: f64,
    pub settle_ms: f64,
    pub def_lat_ms: Vec<f64>,
    pub rdr_lat_ms: Vec<f64>,
    pub by_task: BTreeMap<String, TaskStats>,
    pub per_q_lines: Vec<String>,
}

impl PersonaResult {
    pub(crate) fn save(&self, path: &Path) -> Result<(), String> {
        let by_task: serde_json::Map<String, Value> = self
            .by_task
            .iter()
            .map(|(k, v)| (k.clone(), v.to_raw_json()))
            .collect();
        let v = json!({
            "period": self.period,
            "persona": self.persona,
            "sessions": self.sessions,
            "turns": self.turns,
            "remembers": self.remembers,
            "ingest_ms": self.ingest_ms,
            "settle_ms": self.settle_ms,
            "def_lat_ms": self.def_lat_ms,
            "rdr_lat_ms": self.rdr_lat_ms,
            "by_task": by_task,
            "per_q_lines": self.per_q_lines,
        });
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string(&v).unwrap_or_default())
            .map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
    }

    pub(crate) fn load(path: &Path) -> Result<Self, String> {
        let v: Value = serde_json::from_str(
            &std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?,
        )
        .map_err(|e| format!("{}: {e}", path.display()))?;
        let mut by_task = BTreeMap::new();
        if let Some(m) = v.get("by_task").and_then(Value::as_object) {
            for (k, st) in m {
                by_task.insert(k.clone(), TaskStats::from_raw_json(st));
            }
        }
        let fvec = |k: &str| -> Vec<f64> {
            v.get(k)
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_f64).collect())
                .unwrap_or_default()
        };
        let svec = |k: &str| -> Vec<String> {
            v.get(k)
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
                .unwrap_or_default()
        };
        Ok(Self {
            period: v.get("period").and_then(Value::as_str).unwrap_or("").into(),
            persona: v.get("persona").and_then(Value::as_str).unwrap_or("").into(),
            sessions: v.get("sessions").and_then(Value::as_u64).unwrap_or(0) as usize,
            turns: v.get("turns").and_then(Value::as_u64).unwrap_or(0) as usize,
            remembers: v.get("remembers").and_then(Value::as_u64).unwrap_or(0) as usize,
            ingest_ms: v.get("ingest_ms").and_then(Value::as_f64).unwrap_or(0.0),
            settle_ms: v.get("settle_ms").and_then(Value::as_f64).unwrap_or(0.0),
            def_lat_ms: fvec("def_lat_ms"),
            rdr_lat_ms: fvec("rdr_lat_ms"),
            by_task,
            per_q_lines: svec("per_q_lines"),
        })
    }
}
