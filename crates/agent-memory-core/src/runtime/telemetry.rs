//! Privacy-safe, host-agnostic runtime metrics (zero raw memory text or secrets).
//!
//! Tracks bounded latency ring buffers and counters per verb, recall quality signals
//! (`hits`/`empty`, `answer_status`, `Reflect`/`Feedback` `helped`/`misled`, conflicts &
//! supersessions), and background curator distillation yield. Exposed via `StatusOutput.metrics`
//! with strict tenant scoping: agent callers receive only their own agent's slice; admin callers
//! receive either one named agent's slice or the full server aggregate including process RSS.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Mutex;

use agent_memory_proto::v1::{CountGroup, CuratorMetrics, RecallQualityMetrics, RuntimeMetrics, VerbMetrics};

/// Maximum latency samples retained per bucket (bounded O(1) memory).
const MAX_SAMPLES: usize = 1024;

#[derive(Default, Clone)]
struct LatencyRing {
    samples: VecDeque<f64>,
}

impl LatencyRing {
    fn push(&mut self, ms: f64) {
        if self.samples.len() >= MAX_SAMPLES {
            self.samples.pop_front();
        }
        self.samples.push_back(ms.max(0.0));
    }

    fn quantiles(&self) -> (f64, f64) {
        quantiles_from(self.samples.iter().copied())
    }
}

fn quantiles_from(iter: impl Iterator<Item = f64>) -> (f64, f64) {
    let mut v: Vec<f64> = iter.collect();
    if v.is_empty() {
        return (0.0, 0.0);
    }
    v.sort_by(f64::total_cmp);
    let at = |q: f64| -> f64 {
        let idx = ((v.len() as f64 * q).ceil() as usize).clamp(1, v.len()) - 1;
        (v[idx] * 100.0).round() / 100.0
    };
    (at(0.50), at(0.95))
}

#[derive(Default, Clone)]
struct VerbBucket {
    calls: u64,
    errors: u64,
    latencies: LatencyRing,
    error_codes: BTreeMap<String, u64>,
}

impl VerbBucket {
    fn record(&mut self, ms: f64, error_code: Option<&str>) {
        self.calls += 1;
        self.latencies.push(ms);
        if let Some(code) = error_code {
            self.errors += 1;
            *self.error_codes.entry(code.to_string()).or_default() += 1;
        }
    }

    fn merge_into(&self, dst: &mut VerbBucket) {
        dst.calls += self.calls;
        dst.errors += self.errors;
        for &s in &self.latencies.samples {
            dst.latencies.push(s);
        }
        for (k, v) in &self.error_codes {
            *dst.error_codes.entry(k.clone()).or_default() += *v;
        }
    }

    fn to_wire(&self, verb: &str) -> VerbMetrics {
        let (p50_ms, p95_ms) = self.latencies.quantiles();
        VerbMetrics {
            verb: verb.to_string(),
            calls: self.calls,
            errors: self.errors,
            p50_ms,
            p95_ms,
            error_codes: self
                .error_codes
                .iter()
                .map(|(k, &v)| CountGroup { key: k.clone(), count: v })
                .collect(),
        }
    }
}

#[derive(Default, Clone)]
struct QualityBucket {
    total: u64,
    hits: u64,
    empty: u64,
    answered: u64,
    conflict: u64,
    insufficient: u64,
    helped: u64,
    misled: u64,
    conflicts_flagged: u64,
    supersessions: u64,
}

impl QualityBucket {
    fn merge_into(&self, dst: &mut QualityBucket) {
        dst.total += self.total;
        dst.hits += self.hits;
        dst.empty += self.empty;
        dst.answered += self.answered;
        dst.conflict += self.conflict;
        dst.insufficient += self.insufficient;
        dst.helped += self.helped;
        dst.misled += self.misled;
        dst.conflicts_flagged += self.conflicts_flagged;
        dst.supersessions += self.supersessions;
    }

    fn to_wire(&self) -> RecallQualityMetrics {
        RecallQualityMetrics {
            total: self.total,
            hits: self.hits,
            empty: self.empty,
            answered: self.answered,
            conflict: self.conflict,
            insufficient: self.insufficient,
            helped: self.helped,
            misled: self.misled,
            conflicts_flagged: self.conflicts_flagged,
            supersessions: self.supersessions,
        }
    }
}

#[derive(Default, Clone)]
struct DistillBucket {
    episodes: u64,
    lessons: u64,
    latencies: LatencyRing,
}

impl DistillBucket {
    fn merge_into(&self, dst: &mut DistillBucket) {
        dst.episodes += self.episodes;
        dst.lessons += self.lessons;
        for &s in &self.latencies.samples {
            dst.latencies.push(s);
        }
    }
}

/// Background review rounds ([`crate::pipeline::rem`]).
#[derive(Default, Clone, Copy)]
struct ReviewBucket {
    rounds: u64,
    merged: u64,
    procedures: u64,
}

impl ReviewBucket {
    fn merge_into(self, dst: &mut ReviewBucket) {
        dst.rounds += self.rounds;
        dst.merged += self.merged;
        dst.procedures += self.procedures;
    }
}

#[derive(Default)]
struct AgentSlice {
    verbs: BTreeMap<String, VerbBucket>,
    quality: QualityBucket,
    distill: DistillBucket,
    review: ReviewBucket,
}

#[derive(Default)]
struct State {
    /// Metrics keyed by agent_id (store-scoped operations + episode distillation).
    by_agent: HashMap<String, AgentSlice>,
    /// Server-scoped operations without an agent (e.g., anonymous/admin lifecycle calls).
    server_verbs: BTreeMap<String, VerbBucket>,
}

/// Thread-safe, zero-text telemetry collector held by [`crate::Engine`].
#[derive(Default)]
pub struct Telemetry {
    state: Mutex<State>,
}

impl Telemetry {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Records one RPC call's latency and optional normalized error code word.
    pub fn record_verb(&self, agent: Option<&str>, verb: &str, ms: f64, error_code: Option<&str>) {
        let mut s = self.lock();
        let bucket = match agent.filter(|a| !a.is_empty()) {
            Some(a) => s
                .by_agent
                .entry(a.to_string())
                .or_default()
                .verbs
                .entry(verb.to_string())
                .or_default(),
            None => s.server_verbs.entry(verb.to_string()).or_default(),
        };
        bucket.record(ms, error_code);
    }

    /// Records recall result quality counters (hit vs empty + answer status).
    pub fn record_recall(&self, agent: &str, hit: bool, answer_status: Option<&str>) {
        let mut s = self.lock();
        let q = &mut s.by_agent.entry(agent.to_string()).or_default().quality;
        q.total += 1;
        if hit {
            q.hits += 1;
        } else {
            q.empty += 1;
        }
        match answer_status.unwrap_or("") {
            "answerable" | "answered" => q.answered += 1,
            "conflict" => q.conflict += 1,
            // Not judged, so in no group: `total` minus the groups counts them.
            "" => {}
            _ => q.insufficient += 1,
        }
    }

    /// Records `Reflect` / `Feedback` usefulness signals (`helped` vs `misled`).
    pub fn record_feedback(&self, agent: &str, helped: u64, misled: u64) {
        if helped == 0 && misled == 0 {
            return;
        }
        let mut s = self.lock();
        let q = &mut s.by_agent.entry(agent.to_string()).or_default().quality;
        q.helped += helped;
        q.misled += misled;
    }

    /// Records conflicts flagged and supersessions committed (via `Reconcile`, distillation, or consolidation).
    pub fn record_curation(&self, agent: &str, conflicts_flagged: u64, supersessions: u64) {
        if conflicts_flagged == 0 && supersessions == 0 {
            return;
        }
        let mut s = self.lock();
        let q = &mut s.by_agent.entry(agent.to_string()).or_default().quality;
        q.conflicts_flagged += conflicts_flagged;
        q.supersessions += supersessions;
    }

    /// Records one completed subconscious episode distillation round.
    pub fn record_distill(&self, agent: &str, lessons: u64, conflicts_flagged: u64, supersessions: u64, ms: f64) {
        let mut s = self.lock();
        let slice = s.by_agent.entry(agent.to_string()).or_default();
        slice.distill.episodes += 1;
        slice.distill.lessons += lessons;
        slice.distill.latencies.push(ms);
        slice.quality.conflicts_flagged += conflicts_flagged;
        slice.quality.supersessions += supersessions;
    }

    /// Records one background review round.
    pub fn record_review(&self, agent: &str, r: &crate::pipeline::rem::Review) {
        let mut s = self.lock();
        let slice = s.by_agent.entry(agent.to_string()).or_default();
        slice.review.rounds += 1;
        slice.review.merged += r.merged;
        slice.review.procedures += r.procedures;
        slice.quality.supersessions += r.merged;
    }

    /// Produces a privacy-safe wire snapshot.
    /// - `agent = Some(a)`: strictly scoped to agent `a` (safe for agent callers and per-agent admin queries).
    /// - `agent = None`: server-wide aggregate across all agents + server ops (admin only).
    pub fn snapshot(
        &self,
        agent: Option<&str>,
        queue_depth: u32,
        dead_jobs: u32,
        verifier_state: &str,
        curator_state: &str,
        include_rss: bool,
    ) -> RuntimeMetrics {
        let s = self.lock();
        let (verbs_map, quality, distill, review) = match agent {
            Some(a) => match s.by_agent.get(a) {
                Some(slice) => (slice.verbs.clone(), slice.quality.clone(), slice.distill.clone(), slice.review),
                None => (
                    BTreeMap::new(),
                    QualityBucket::default(),
                    DistillBucket::default(),
                    ReviewBucket::default(),
                ),
            },
            None => {
                let mut verbs: BTreeMap<String, VerbBucket> = BTreeMap::new();
                for (k, b) in &s.server_verbs {
                    b.merge_into(verbs.entry(k.clone()).or_default());
                }
                let mut quality = QualityBucket::default();
                let mut distill = DistillBucket::default();
                let mut review = ReviewBucket::default();
                for slice in s.by_agent.values() {
                    for (k, b) in &slice.verbs {
                        b.merge_into(verbs.entry(k.clone()).or_default());
                    }
                    slice.quality.merge_into(&mut quality);
                    slice.distill.merge_into(&mut distill);
                    slice.review.merge_into(&mut review);
                }
                (verbs, quality, distill, review)
            }
        };
        drop(s);
        let verbs = verbs_map.iter().map(|(k, b)| b.to_wire(k)).collect();
        let (distill_p50_ms, distill_p95_ms) = distill.latencies.quantiles();
        let curator = CuratorMetrics {
            queue_depth,
            dead_jobs,
            episodes_distilled: distill.episodes,
            lessons_distilled: distill.lessons,
            distill_p50_ms,
            distill_p95_ms,
            verifier_state: verifier_state.to_string(),
            curator_state: curator_state.to_string(),
            process_rss_bytes: if include_rss { process_rss_bytes() } else { 0 },
            // Absent until a round has run, so a server without reviews answers as before.
            rem_rounds: (review.rounds > 0).then_some(review.rounds),
            rem_merged: (review.rounds > 0).then_some(review.merged),
            rem_procedures: (review.rounds > 0).then_some(review.procedures),
        };
        RuntimeMetrics {
            verbs,
            recall_quality: Some(quality.to_wire()),
            curator: Some(curator),
        }
    }
}

/// Reads current process resident memory (`VmRSS`) safely on Linux without unsafe FFI; returns `0`
/// on platforms without `/proc/self/status`.
pub fn process_rss_bytes() -> u64 {
    let Ok(text) = std::fs::read_to_string("/proc/self/status") else {
        return 0;
    };
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let kb = rest.split_whitespace().next().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
            return kb.saturating_mul(1024);
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn telemetry_scopes_per_agent_and_aggregates_for_admin() {
        let t = Telemetry::new();
        t.record_verb(Some("bank-a"), "Recall", 4.0, None);
        t.record_verb(Some("bank-a"), "Recall", 10.0, None);
        t.record_verb(Some("bank-a"), "Recall", 20.0, Some("deadline_exceeded"));
        t.record_recall("bank-a", true, Some("answerable"));
        t.record_recall("bank-a", false, Some("abstain"));
        t.record_feedback("bank-a", 3, 1);
        t.record_distill("bank-a", 2, 1, 1, 150.0);

        t.record_verb(Some("bank-b"), "Remember", 2.5, None);
        t.record_verb(None, "AgentDelete", 6.0, None);

        let a = t.snapshot(Some("bank-a"), 2, 0, "ready", "ready", false);
        assert_eq!(a.verbs.len(), 1);
        assert_eq!(a.verbs[0].verb, "Recall");
        assert_eq!(a.verbs[0].calls, 3);
        assert_eq!(a.verbs[0].errors, 1);
        assert_eq!(a.verbs[0].p50_ms, 10.0);
        assert_eq!(a.verbs[0].p95_ms, 20.0);
        assert_eq!(a.verbs[0].error_codes.len(), 1);
        assert_eq!(a.verbs[0].error_codes[0].key, "deadline_exceeded");
        let rq = a.recall_quality.unwrap();
        assert_eq!((rq.total, rq.hits, rq.empty, rq.answered, rq.insufficient), (2, 1, 1, 1, 1));
        assert_eq!((rq.helped, rq.misled, rq.conflicts_flagged, rq.supersessions), (3, 1, 1, 1));
        let cur = a.curator.unwrap();
        assert_eq!((cur.episodes_distilled, cur.lessons_distilled, cur.process_rss_bytes), (1, 2, 0));

        // Bank B cannot see Bank A's metrics.
        let b = t.snapshot(Some("bank-b"), 0, 0, "ready", "disabled", false);
        assert_eq!(b.verbs.len(), 1);
        assert_eq!(b.verbs[0].verb, "Remember");
        assert_eq!(b.recall_quality.unwrap().total, 0);

        // Server-wide admin snapshot aggregates everything.
        let all = t.snapshot(None, 2, 0, "ready", "ready", true);
        assert_eq!(all.verbs.len(), 3);
        assert_eq!(all.recall_quality.unwrap().total, 2);
    }
}
