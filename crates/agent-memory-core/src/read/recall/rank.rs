//! Fusion, multipliers and collapse of `recall` (recall §3.2, §3.3).
//!
//! `rrf(d) = Σ_g w_g / (k + rank_g(d))` over the lexical, vector and graph lists (ranks from 1;
//! the defaults below), then `final = rrf · T · C · S · B · I · R`: trust, confidence, status,
//! time-bounded and (P1b) the importance of salience and the activation of use. Collapse: memories with the same subject and a
//! cardinality-one predicate keep one (higher trust, then the latest `valid_from`); identical
//! normalized gists keep the highest score.

use std::collections::HashMap;

use crate::model::enums::{Status, Trust};
use crate::model::predicates;
use crate::storage::*;
use crate::text::name_key;

/// The fusion's settings: the generator weights and RRF's `k` (recall §3.2), calibrated by the
/// procedure of evaluation §4.2 (AM-ADR-76).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FusionConfig {
    pub k: f64,
    pub w_lexical: f64,
    pub w_vector: f64,
    pub w_graph: f64,
}

/// The weights E1 shipped (recall §3.2 as written in round 15): `w_L = 1.0`, `w_V = 1.0`,
/// `w_G = 0.8`, `k = 60`; the baseline of the first calibration.
pub const E1_FUSION: FusionConfig = FusionConfig {
    k: 60.0,
    w_lexical: 1.0,
    w_vector: 1.0,
    w_graph: 0.8,
};

impl Default for FusionConfig {
    /// The first calibration (E2-3, evaluation §4.2), run 2026-12-03 on LongMemEval-S through the
    /// engine (`agent-memory-bench longmemeval --grid`, results in
    /// `crates/agent-memory-testkit/external-results/longmemeval/`): of the 250-setting grid
    /// (weights in {0.5, 0.75, 1, 1.5, 2}, `k` in {20, 60}), the best on the fitting half of the 419
    /// scored questions (split seed 20261203, stratified by question type; ties toward E1's
    /// ratios) is `w_L = 1.0`, `w_V = 0.75`, `k = 20` (`w_G` is not measurable there: no entities, so
    /// G is empty; it keeps E1's ratio to `w_L`, 0.75 on the grid). Macro NDCG@10 over the question
    /// types: fit 0.758 against 0.751 for [`E1_FUSION`], confirming half 0.754 against 0.744; every
    /// S3 gate holds on the memory and SQLite backends (paraphrase gain +0.352 Recall@10).
    fn default() -> Self {
        Self {
            k: 20.0,
            w_lexical: 1.0,
            w_vector: 0.75,
            w_graph: 0.75,
        }
    }
}

/// `T`: admin, system and person 1.0, agent 0.9, external 0.6.
pub fn trust_factor(t: Trust) -> f64 {
    match t {
        Trust::Admin | Trust::System | Trust::Person => 1.0,
        Trust::Agent => 0.9,
        Trust::External => 0.6,
    }
}

/// `S`: active 1.0, own staged 0.85, suspect 0.7, probation 0.5.
pub fn status_factor(s: Status) -> f64 {
    match s {
        Status::Staged => 0.85,
        Status::Suspect => 0.7,
        Status::Probation => 0.5,
        _ => 1.0,
    }
}

/// `I`: `0.9 + 0.3 · S` (recall §3.2, model §4.6). A memory with no appraisal evidence yet (not
/// appraised, or written before P1b and not yet reached by the backfill, decision D6) ranks with 1.
pub fn salience_factor(m: &Memory) -> f64 {
    if crate::pipeline::appraise::is_appraised(m) {
        0.9 + 0.3 * f64::from(m.appraisal.salience.clamp(0.0, 1.0))
    } else {
        1.0
    }
}

/// `R`: `0.75 + 0.5 · σ(B + 1.0)` of the memory's base-level activation at `t` (recall §3.2); 1.0
/// for a memory with no recorded use (nothing is known).
pub fn activation_factor(m: &Memory, act: Option<&crate::model::activation::Activation>, t: Millis) -> f64 {
    match act {
        Some(a) if !a.events.is_empty() => {
            crate::model::activation::r_factor(a.base_level(t, crate::model::activation::decay_for(m.appraisal.salience)))
        }
        _ => 1.0,
    }
}

/// `T · C · S · B · I · R`, the factors the bench may switch off (`I`, `R`).
pub fn factors_act(
    m: &Memory,
    t: Millis,
    act: Option<&crate::model::activation::Activation>,
    sw: &super::tuning::FactorTuning,
) -> f64 {
    let i = if sw.no_salience { 1.0 / salience_factor(m) } else { 1.0 };
    factors(m, t) * i * if sw.no_activation { 1.0 } else { activation_factor(m, act, t) }
}

/// The multiplier `T · C · S · B · I` of a memory at time `t`.
pub fn factors(m: &Memory, t: Millis) -> f64 {
    let c = 0.5 + 0.5 * f64::from(m.confidence.clamp(0.0, 1.0));
    // B: a current time-bounded memory (a plan or a freeze): `valid_to` set and still ahead.
    // SPEC: the model's `Memory` carries no `time_bounded` flag (storage §7.4 has the column); E1b
    // reads "time-bounded" as "current with a `valid_to`" (a superseded row is never current).
    let b = if m.valid_to.is_some() && m.valid_at(t) { 1.15 } else { 1.0 };
    trust_factor(m.trust) * c * status_factor(m.status) * b * salience_factor(m)
}

/// Weighted reciprocal rank fusion of ranked lists of memory rids (best first).
pub fn rrf(lists: &[(&[MemRid], f64)], cfg: &FusionConfig) -> HashMap<MemRid, f64> {
    let mut out: HashMap<MemRid, f64> = HashMap::new();
    for (list, w) in lists {
        for (i, rid) in list.iter().enumerate() {
            *out.entry(*rid).or_default() += w / (cfg.k + (i + 1) as f64);
        }
    }
    out
}

/// The collapse key of a single-valued claim: its subject (node, or name key before the link
/// stage) and predicate.
fn claim_key(m: &Memory) -> Option<(String, String)> {
    let t = m.triple.as_ref()?;
    if !predicates::is_single(&t.predicate) {
        return None;
    }
    let subject = match m.subject_rid {
        Some(n) => format!("n:{}", n.0),
        None => format!("k:{}", name_key(&t.subject)),
    };
    Some((subject, t.predicate.clone()))
}

// SPEC: recall §3.3 says which memory survives a collapse but not its score; E1b gives the
// survivor the best score of its group, so a collapse never pushes the answer down the list.
/// Collapses scored memories (best first on return).
pub fn collapse(mut scored: Vec<(Memory, f64)>) -> Vec<(Memory, f64)> {
    scored.sort_by(|a, b| {
        crate::model::lexical::score_key(b.1)
            .cmp(&crate::model::lexical::score_key(a.1))
            .then(a.0.rid.cmp(&b.0.rid))
    });
    // Single-valued claims: the winner is the higher trust, then the later valid_from.
    let mut groups: HashMap<(String, String), usize> = HashMap::new();
    let mut keep: Vec<Option<(Memory, f64)>> = Vec::with_capacity(scored.len());
    for (m, s) in scored {
        match claim_key(&m).and_then(|k| groups.get(&k).copied().map(|i| (k, i))) {
            Some((_, i)) => {
                let Some((w, ws)) = keep[i].as_mut() else { continue };
                let better = m.trust.rank() > w.trust.rank() || (m.trust.rank() == w.trust.rank() && m.valid_from > w.valid_from);
                let best = ws.max(s);
                if better {
                    *w = m;
                }
                *ws = best;
            }
            None => {
                if let Some(k) = claim_key(&m) {
                    groups.insert(k, keep.len());
                }
                keep.push(Some((m, s)));
            }
        }
    }
    // Identical normalized gists: the highest score stays (the list is in score order).
    let mut seen: HashMap<u64, ()> = HashMap::new();
    let mut out: Vec<(Memory, f64)> = keep
        .into_iter()
        .flatten()
        .filter(|(m, _)| seen.insert(m.text_hash, ()).is_none())
        .collect();
    out.sort_by(|a, b| {
        crate::model::lexical::score_key(b.1)
            .cmp(&crate::model::lexical::score_key(a.1))
            .then(a.0.rid.cmp(&b.0.rid))
    });
    out
}
