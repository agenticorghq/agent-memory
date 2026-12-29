//! BEAM per-category aggregate stats and per-chat checkpoint persistence.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Value, json};

#[derive(Debug, Default, Clone)]
pub(crate) struct BucketStats {
    pub total: usize,
    pub with_evidence: usize,
    pub def_any: usize,
    pub def_all: usize,
    pub def_ndcg10_sum: f64,
    pub def_abstained: usize,
    pub def_conflict: usize,
    pub def_answered: usize,
    pub rdr_any_5: usize,
    pub rdr_any_10: usize,
    pub rdr_any_20: usize,
    pub rdr_any_50: usize,
    pub rdr_any_200: usize,
    pub rdr_all_10: usize,
    pub rdr_all_20: usize,
    pub rdr_all_50: usize,
    pub rdr_all_200: usize,
    pub rdr_ndcg10_sum: f64,
}

impl BucketStats {
    pub(crate) fn merge(&mut self, other: &BucketStats) {
        self.total += other.total;
        self.with_evidence += other.with_evidence;
        self.def_any += other.def_any;
        self.def_all += other.def_all;
        self.def_ndcg10_sum += other.def_ndcg10_sum;
        self.def_abstained += other.def_abstained;
        self.def_conflict += other.def_conflict;
        self.def_answered += other.def_answered;
        self.rdr_any_5 += other.rdr_any_5;
        self.rdr_any_10 += other.rdr_any_10;
        self.rdr_any_20 += other.rdr_any_20;
        self.rdr_any_50 += other.rdr_any_50;
        self.rdr_any_200 += other.rdr_any_200;
        self.rdr_all_10 += other.rdr_all_10;
        self.rdr_all_20 += other.rdr_all_20;
        self.rdr_all_50 += other.rdr_all_50;
        self.rdr_all_200 += other.rdr_all_200;
        self.rdr_ndcg10_sum += other.rdr_ndcg10_sum;
    }

    pub(crate) fn to_raw_json(&self) -> Value {
        json!([
            self.total, self.with_evidence, self.def_any, self.def_all, self.def_ndcg10_sum,
            self.def_abstained, self.def_conflict, self.def_answered, self.rdr_any_5,
            self.rdr_any_10, self.rdr_any_20, self.rdr_any_50, self.rdr_any_200,
            self.rdr_all_10, self.rdr_all_20, self.rdr_all_50, self.rdr_all_200,
            self.rdr_ndcg10_sum
        ])
    }

    pub(crate) fn from_raw_json(v: &Value) -> Self {
        let a = v.as_array();
        let u = |i: usize| a.and_then(|x| x.get(i)).and_then(Value::as_u64).unwrap_or(0) as usize;
        let f = |i: usize| a.and_then(|x| x.get(i)).and_then(Value::as_f64).unwrap_or(0.0);
        Self {
            total: u(0), with_evidence: u(1), def_any: u(2), def_all: u(3), def_ndcg10_sum: f(4),
            def_abstained: u(5), def_conflict: u(6), def_answered: u(7), rdr_any_5: u(8),
            rdr_any_10: u(9), rdr_any_20: u(10), rdr_any_50: u(11), rdr_any_200: u(12),
            rdr_all_10: u(13), rdr_all_20: u(14), rdr_all_50: u(15), rdr_all_200: u(16),
            rdr_ndcg10_sum: f(17),
        }
    }

    pub(crate) fn to_json(&self) -> Value {
        let pct = |n: usize, d: usize| if d == 0 { 0.0 } else { (n as f64) * 100.0 / (d as f64) };
        let mean = |s: f64, d: usize| if d == 0 { 0.0 } else { s / (d as f64) };
        json!({
            "total_questions": self.total,
            "questions_with_source_ids": self.with_evidence,
            "default_recall": {
                "any_evidence_pct": pct(self.def_any, self.with_evidence),
                "all_evidence_pct": pct(self.def_all, self.with_evidence),
                "ndcg10": mean(self.def_ndcg10_sum, self.with_evidence),
                "abstain_pct": pct(self.def_abstained, self.total),
                "conflict_pct": pct(self.def_conflict, self.total),
                "answered_pct": pct(self.def_answered, self.total),
            },
            "reader_recall": {
                "any_at_5_pct": pct(self.rdr_any_5, self.with_evidence),
                "any_at_10_pct": pct(self.rdr_any_10, self.with_evidence),
                "any_at_20_pct": pct(self.rdr_any_20, self.with_evidence),
                "any_at_50_pct": pct(self.rdr_any_50, self.with_evidence),
                "any_at_200_pct": pct(self.rdr_any_200, self.with_evidence),
                "all_at_10_pct": pct(self.rdr_all_10, self.with_evidence),
                "all_at_20_pct": pct(self.rdr_all_20, self.with_evidence),
                "all_at_50_pct": pct(self.rdr_all_50, self.with_evidence),
                "all_at_200_pct": pct(self.rdr_all_200, self.with_evidence),
                "ndcg10": mean(self.rdr_ndcg10_sum, self.with_evidence),
            }
        })
    }
}

pub(crate) struct ChatRunResult {
    pub tier: String,
    pub chat_id: String,
    pub messages: usize,
    pub remembers: usize,
    pub ingest_ms: f64,
    pub settle_ms: f64,
    pub def_lat_ms: Vec<f64>,
    pub rdr_lat_ms: Vec<f64>,
    pub by_cat: BTreeMap<String, BucketStats>,
    pub per_q_lines: Vec<String>,
}

impl ChatRunResult {
    pub(crate) fn save(&self, path: &Path) -> Result<(), String> {
        let by_cat: serde_json::Map<String, Value> = self.by_cat.iter().map(|(k, v)| (k.clone(), v.to_raw_json())).collect();
        let v = json!({
            "tier": self.tier, "chat_id": self.chat_id, "messages": self.messages,
            "remembers": self.remembers, "ingest_ms": self.ingest_ms, "settle_ms": self.settle_ms,
            "def_lat_ms": self.def_lat_ms, "rdr_lat_ms": self.rdr_lat_ms,
            "by_cat": by_cat, "per_q_lines": self.per_q_lines,
        });
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string(&v).unwrap_or_default()).map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
    }

    pub(crate) fn load(path: &Path) -> Result<Self, String> {
        let v: Value = serde_json::from_str(&std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let mut by_cat = BTreeMap::new();
        if let Some(m) = v.get("by_cat").and_then(Value::as_object) {
            for (k, st) in m {
                by_cat.insert(k.clone(), BucketStats::from_raw_json(st));
            }
        }
        let fvec = |k: &str| v.get(k).and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
        let svec = |k: &str| v.get(k).and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
        Ok(Self {
            tier: v.get("tier").and_then(Value::as_str).unwrap_or("").into(),
            chat_id: v.get("chat_id").and_then(Value::as_str).unwrap_or("").into(),
            messages: v.get("messages").and_then(Value::as_u64).unwrap_or(0) as usize,
            remembers: v.get("remembers").and_then(Value::as_u64).unwrap_or(0) as usize,
            ingest_ms: v.get("ingest_ms").and_then(Value::as_f64).unwrap_or(0.0),
            settle_ms: v.get("settle_ms").and_then(Value::as_f64).unwrap_or(0.0),
            def_lat_ms: fvec("def_lat_ms"), rdr_lat_ms: fvec("rdr_lat_ms"),
            by_cat, per_q_lines: svec("per_q_lines"),
        })
    }
}
