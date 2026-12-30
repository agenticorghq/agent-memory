//! Fusion, multipliers and collapse of `recall` (recall §3.2, §3.3).
//!
//! `rrf(d) = Σ_g w_g / (k + rank_g(d))` over the lexical, vector and graph lists (ranks from 1;
//! the defaults below), then `final = rrf · T · C · S · B · I · R`: trust, confidence, status,
//! time-bounded and (P1b) the importance of salience and the activation of use. Collapse: memories with the same subject and a
//! cardinality-one predicate keep one (higher trust, then the latest `valid_from`); identical
//! normalized gists keep the highest score.

use std::collections::HashMap;

use super::graph::{distinct_claims, Support};
use crate::model::enums::{Status, Trust};
use crate::model::predicates;
use crate::read::said_by::SaidBy;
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

/// `S` with C4a2's staleness (ingestion §9.5): a memory whose source section changed or went away
/// ranks at 0.7 until it is re-read.
pub fn row_factor(m: &Memory) -> f64 {
    status_factor(m.status) * if m.stale { STALE_FACTOR } else { 1.0 }
}

pub const STALE_FACTOR: f64 = 0.7;

/// The salience that engine-computed channels alone can reach: `novelty`, `repetition`, `goal` and
/// `self_report` are capped at this by appraisal (model §4.3), and `social` with `novelty` stays under
/// it. Salience above it needs evidence: a person's feedback, an outcome, stakes, surprise or a tag.
pub const IMPORTANCE_FLOOR: f64 = crate::appraisal::combine::WEAK_CAP;
/// How much evidence-backed importance lifts a score (at `S = 1`, valence 0: ×1.2).
pub const IMPORTANCE_GAIN: f64 = 0.2;
/// How much the emotional intensity `|v|` of an evidence-backed memory adds to that (at `S = 1`,
/// `|v| = 1`: ×1.3). Good and bad outcomes count alike: valence's sign never lowers a score.
pub const AROUSAL_GAIN: f64 = 0.1;

/// `I`, importance (recall §3.2, model §4.6), boost-only: `1 + e · (0.2 + 0.1 · |v|)` with
/// `e = max(0, S − 0.55) / 0.45` the salience above what engine-computed channels can give on
/// their own. A memory without evidence (novelty, social, goal, repetition or self-report only), or
/// with no appraisal yet, ranks with exactly 1: importance raises what matters and never lowers the
/// rest (round 25; the affine `0.9 + 0.3 · S` it replaces cost S3 1.7 NDCG points, AM-ADR-90).
pub fn salience_factor(m: &Memory) -> f64 {
    if !crate::pipeline::appraise::is_appraised(m) {
        return 1.0;
    }
    importance(f64::from(m.appraisal.salience), f64::from(m.appraisal.valence))
}

/// The importance multiplier of a salience `s` and valence `v` (see [`salience_factor`]).
pub fn importance(s: f64, v: f64) -> f64 {
    // Salience is stored as f32: a memory capped at the floor reads 0.55000001, which is no evidence.
    let above = s.clamp(0.0, 1.0) - IMPORTANCE_FLOOR;
    if above <= 1e-6 {
        return 1.0;
    }
    let e = above / (1.0 - IMPORTANCE_FLOOR);
    1.0 + e * (IMPORTANCE_GAIN + AROUSAL_GAIN * v.abs().min(1.0))
}

/// `R` of a memory that has not been used for a very long time.
const R_MIN: f64 = 0.75;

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

/// `T · C · S · B · I · R` with `I` fully applied, the factors the bench may switch off (`I`, `R`).
pub fn factors_act(m: &Memory, t: Millis, act: Option<&crate::model::activation::Activation>, sw: &super::tuning::FactorTuning) -> f64 {
    factors_gated(m, t, act, sw, 1.0)
}

/// `T · C · S · B · I · R` where `I` and `R` lift by `gate` (0 to 1) of their boost: `1 + gate · (I − 1)`,
/// and `R` from its lowest value, so that a fresh memory never passes an older one that fits the question
/// clearly better.
pub fn factors_gated(
    m: &Memory,
    t: Millis,
    act: Option<&crate::model::activation::Activation>,
    sw: &super::tuning::FactorTuning,
    gate: f64,
) -> f64 {
    let i = if sw.no_salience {
        1.0
    } else {
        1.0 + gate.clamp(0.0, 1.0) * (salience_factor(m) - 1.0)
    };
    let r = if sw.no_activation {
        1.0
    } else {
        R_MIN + gate.clamp(0.0, 1.0) * (activation_factor(m, act, t) - R_MIN)
    };
    factors(m, t) * i * r
}

/// The multiplier `T · C · S · B` of a memory at time `t` (`I` and `R` are applied by
/// [`factors_gated`]). `t` is now, also for a question about the past: what was true then and was replaced since
/// is no plan.
pub fn factors(m: &Memory, t: Millis) -> f64 {
    let c = 0.5 + 0.5 * f64::from(m.confidence.clamp(0.0, 1.0));
    // B: a current time-bounded memory (a plan or a freeze): `valid_to` set and still ahead.
    // SPEC: the model's `Memory` carries no `time_bounded` flag (storage §7.4 has the column); E1b
    // reads "time-bounded" as "current with a `valid_to`" (a superseded row is never current).
    let b = if m.valid_to.is_some() && m.valid_at(t) { 1.15 } else { 1.0 };
    trust_factor(m.trust) * c * row_factor(m) * b
}

/// Closeness at or below which importance and use do not lift a memory, and at or above which they lift
/// fully (linear between).
pub const GATE_LOW: f64 = 0.6;
pub const GATE_HIGH: f64 = 0.9;

/// How close each candidate's relevance is to the best of its list, 0 to 1, the larger of its
/// lexical and vector closeness: lexical is the BM25 score over the list's best; vector is the
/// cosine's place between the list's lowest and highest (cosines of one store sit in a narrow band,
/// so a ratio would call everything close). A memory found only by the graph has closeness 0.
pub fn closeness(lexical: &[(MemRid, f64)], vector: &[(MemRid, f64)]) -> HashMap<MemRid, f64> {
    let mut out: HashMap<MemRid, f64> = HashMap::new();
    let top = lexical.iter().map(|x| x.1).fold(f64::MIN, f64::max);
    if top > 0.0 {
        for (rid, s) in lexical {
            let e = out.entry(*rid).or_default();
            *e = e.max((s / top).clamp(0.0, 1.0));
        }
    }
    let (lo, hi) = vector.iter().fold((f64::MAX, f64::MIN), |a, x| (a.0.min(x.1), a.1.max(x.1)));
    if vector.len() == 1 {
        out.insert(vector[0].0, 1.0);
    } else if hi > lo {
        for (rid, c) in vector {
            let e = out.entry(*rid).or_default();
            *e = e.max(((c - lo) / (hi - lo)).clamp(0.0, 1.0));
        }
    }
    out
}

/// How much of the boost of `I` and `R` a memory of closeness `q` gets: none below [`GATE_LOW`], all
/// from [`GATE_HIGH`]. Importance and use break near-ties; they never lift a memory past a clearly
/// more relevant one (recall §3.2: relevance decides).
pub fn near_tie_gate(q: f64) -> f64 {
    ((q - GATE_LOW) / (GATE_HIGH - GATE_LOW)).clamp(0.0, 1.0)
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

/// The fusion of a recall (round 47, AM-ADR-131): L, the vector list's first `size` hits and G as
/// [`rrf`] always fused them; the vector hits past `size` (a deep call) join as a tail with their
/// own share, only when no list of the head found them; and `extra` (0: off) fuses the whole vector
/// list a second time at `extra` times its weight. A memory's share from G is as strong as the entity
/// that led to it: what the question names counts in full, the session's focus a little.
pub fn rrf_deep(l: &[MemRid], v: &[MemRid], g: &[(MemRid, f64)], size: usize, extra: f64, cfg: &FusionConfig) -> HashMap<MemRid, f64> {
    let head = v.len().min(size);
    let mut fused = rrf(&[(l, cfg.w_lexical), (&v[..head], cfg.w_vector)], cfg);
    for (i, (rid, strength)) in g.iter().enumerate() {
        *fused.entry(*rid).or_default() += strength * cfg.w_graph / (cfg.k + (i + 1) as f64);
    }
    for (i, rid) in v.iter().enumerate() {
        let share = cfg.w_vector / (cfg.k + (i + 1) as f64);
        if i >= head {
            fused.entry(*rid).or_insert(share);
        }
        if extra > 0.0 {
            *fused.entry(*rid).or_default() += extra * share;
        }
    }
    fused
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
pub(crate) fn collapse(scored: Vec<(Memory, f64)>, said_by: &SaidBy) -> Vec<(Memory, f64)> {
    collapse_with_support(scored, &Support::default(), said_by)
}

/// Those of the memories that have the same words as another. Whether they say the same depends on who said them.
pub(crate) fn same_words<'a>(memories: impl Iterator<Item = &'a Memory> + Clone) -> Vec<MemRid> {
    let mut count: HashMap<u64, u32> = HashMap::new();
    memories.clone().for_each(|m| *count.entry(m.text_hash).or_default() += 1);
    memories.filter(|m| count[&m.text_hash] > 1).map(|m| m.rid).collect()
}

/// Keep the same slot authority rules and preserve separate claims along a supporting path
/// when their display gists are identical.
pub(crate) fn collapse_with_support(mut scored: Vec<(Memory, f64)>, support: &Support, said_by: &SaidBy) -> Vec<(Memory, f64)> {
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
    // Identical normalized gists of one speaker: the highest score stays (the list is in score order).
    let mut seen: HashMap<(u64, Option<NodeRid>), usize> = HashMap::new();
    let mut distinct: Vec<usize> = Vec::new();
    let mut out: Vec<(Memory, f64)> = Vec::with_capacity(keep.len());
    for (m, score) in keep.into_iter().flatten() {
        let key = (m.text_hash, said_by.node(m.rid));
        if let Some(&i) = seen.get(&key) {
            let first = &out[i].0;
            let different_hop = distinct_claims(first, &m)
                && support
                    .paths()
                    .iter()
                    .any(|p| (p.anchor == first.rid && p.evidence == m.rid) || (p.anchor == m.rid && p.evidence == first.rid));
            if !different_hop
                || distinct
                    .iter()
                    .any(|&j| out[j].0.text_hash == m.text_hash && out[j].0.triple == m.triple)
            {
                continue;
            }
            distinct.push(out.len());
        } else {
            seen.insert(key, out.len());
        }
        out.push((m, score));
    }
    out.sort_by(|a, b| {
        crate::model::lexical::score_key(b.1)
            .cmp(&crate::model::lexical::score_key(a.1))
            .then(a.0.rid.cmp(&b.0.rid))
    });
    out
}

/// Drops low-relevance tail entries whose score falls below `top_score * min_ratio`.
///
/// - Never drops verified/selected `answers` (`!unfiltered`): only prunes the `related` tail.
/// - In unfiltered (`Decision::Answerable`) mode, always keeps the top entry (`ranked[0]`) and
///   prunes `ranked[1..]` below `top_score * min_ratio`.
pub fn prune_tail<T>(ranked: &mut Vec<(T, f64)>, related: &mut Vec<(T, f64)>, unfiltered: bool, min_ratio: f64) {
    if !(min_ratio.is_finite() && min_ratio > 0.0) {
        return;
    }
    let top = ranked.iter().chain(related.iter()).map(|(_, s)| *s).fold(0.0_f64, f64::max);
    if top <= 0.0 {
        return;
    }
    let floor = top * min_ratio.min(1.0);
    if !related.is_empty() {
        related.retain(|(_, s)| *s >= floor);
    }
    if unfiltered && ranked.len() > 1 {
        let mut idx = 0usize;
        ranked.retain(|(_, s)| {
            let keep = idx == 0 || *s >= floor;
            idx += 1;
            keep
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appraisal::combine::{combine, signal};
    use crate::model::enums::Trust::*;

    fn near(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-9, "{a} vs {b}");
    }

    #[test]
    fn the_vector_tail_adds_without_reordering() {
        let cfg = FusionConfig::default();
        let (l, g) = ([MemRid(1), MemRid(2)], [(MemRid(5), 1.0)]);
        let deep = [MemRid(2), MemRid(3), MemRid(1), MemRid(4)];
        let head = rrf(
            &[(&l, cfg.w_lexical), (&deep[..2], cfg.w_vector), (&[MemRid(5)], cfg.w_graph)],
            &cfg,
        );
        assert_eq!(
            rrf_deep(&l, &deep[..2], &g, 50, 0.0, &cfg),
            head,
            "a call of 50 or fewer fuses as before"
        );
        let fused = rrf_deep(&l, &deep, &g, 2, 0.0, &cfg);
        near(fused[&MemRid(1)], head[&MemRid(1)]);
        near(fused[&MemRid(4)], cfg.w_vector / (cfg.k + 4.0));
        assert_eq!(fused.len(), 5);
        let twice = rrf_deep(&l, &deep, &g, 2, 1.0, &cfg);
        near(twice[&MemRid(2)], head[&MemRid(2)] + cfg.w_vector / (cfg.k + 1.0));
        near(twice[&MemRid(1)], head[&MemRid(1)] + cfg.w_vector / (cfg.k + 3.0));
    }

    #[test]
    fn importance_never_lowers_a_score() {
        for s in 0..=20 {
            for v in -10..=10 {
                assert!(importance(f64::from(s) / 20.0, f64::from(v) / 10.0) >= 1.0);
            }
        }
        near(importance(0.0, 0.0), 1.0);
        near(importance(IMPORTANCE_FLOOR, -1.0), 1.0);
        near(importance(1.0, 0.0), 1.2);
        near(importance(1.0, 1.0), 1.3);
        // Good and bad outcomes count alike.
        near(importance(0.9, -0.8), importance(0.9, 0.8));
    }

    #[test]
    fn engine_channels_alone_rank_flat() {
        // Novelty at its most, a person involved, a goal and repeated encounters: no evidence.
        let weak = combine(&[
            signal("novelty", 1.0, None, &[], "engine", Person),
            signal("social", 1.0, None, &[], "engine", Person),
        ]);
        near(
            importance(f64::from(weak.appraisal.salience), f64::from(weak.appraisal.valence)),
            1.0,
        );
        let capped = combine(&[
            signal("novelty", 1.0, None, &[], "engine", Person),
            signal("goal", 1.0, None, &[], "engine", Person),
            signal("repetition", 1.0, None, &[], "engine", Person),
            signal("self_report", 1.0, Some(1.0), &[], "self_report", Agent),
        ]);
        near(
            importance(f64::from(capped.appraisal.salience), f64::from(capped.appraisal.valence)),
            1.0,
        );
    }

    #[test]
    fn evidence_raises_and_emotion_raises_more() {
        // A revert on main with stakes (model §4.4's worked example): S 0.88, sad.
        let revert = combine(&[
            signal("outcome", 0.8, Some(-0.8), &["loss"], "revert", System),
            signal("stakes", 0.7, None, &[], "engine", System),
            signal("surprise", 0.7, None, &[], "engine", System),
        ]);
        let i_revert = importance(f64::from(revert.appraisal.salience), f64::from(revert.appraisal.valence));
        assert!(i_revert > 1.15 && i_revert <= 1.3, "{i_revert}");
        // Praise from a person.
        let praise = combine(&[signal("feedback", 0.8, Some(0.8), &["praised"], "person", Person)]);
        let i_praise = importance(f64::from(praise.appraisal.salience), f64::from(praise.appraisal.valence));
        assert!(i_praise > 1.0, "{i_praise}");
        assert!(i_revert > i_praise);
    }

    #[test]
    fn prune_tail_drops_low_score_related_without_touching_verified_answers() {
        let mut answers = vec![(1u32, 0.11), (2, 0.025)];
        let mut related = vec![(3u32, 0.065), (4, 0.035), (5, 0.020)];
        prune_tail(&mut answers, &mut related, false, 0.30);
        // Verified answers are never pruned, even when a paraphrase answer has a low RRF score.
        assert_eq!(answers, vec![(1, 0.11), (2, 0.025)]);
        // Related tail keeps entries >= 0.11 * 0.30 = 0.033 and drops 0.020 noise.
        assert_eq!(related, vec![(3, 0.065), (4, 0.035)]);
    }

    #[test]
    fn prune_tail_in_unfiltered_mode_keeps_top_and_drops_noise_tail() {
        let mut ranked = vec![(1u32, 0.11), (2, 0.07), (3, 0.034), (4, 0.020)];
        let mut related: Vec<(u32, f64)> = vec![];
        prune_tail(&mut ranked, &mut related, true, 0.30);
        assert_eq!(ranked, vec![(1, 0.11), (2, 0.07), (3, 0.034)]);

        // Even at ratio 1.0, the top item is preserved so an answerable recall is never emptied.
        let mut strict = vec![(1u32, 0.11), (2, 0.09)];
        prune_tail(&mut strict, &mut related, true, 1.0);
        assert_eq!(strict, vec![(1, 0.11)]);

        // Ratio 0.0 disables pruning completely.
        let mut disabled = vec![(1u32, 0.11), (2, 0.01)];
        prune_tail(&mut disabled, &mut related, true, 0.0);
        assert_eq!(disabled, vec![(1, 0.11), (2, 0.01)]);

        // Non-positive top score is a no-op (never drops everything on zero/negative scores).
        let mut zero_scores = vec![(1u32, 0.0), (2, -0.5)];
        let mut zero_related = vec![(3u32, 0.0)];
        prune_tail(&mut zero_scores, &mut zero_related, true, 0.5);
        assert_eq!(zero_scores, vec![(1, 0.0), (2, -0.5)]);
        assert_eq!(zero_related, vec![(3, 0.0)]);

        // Both ranked and related are pruned independently when unfiltered is true.
        let mut both_ranked = vec![(1u32, 0.10), (2, 0.01)];
        let mut both_related = vec![(3u32, 0.05), (4, 0.01)];
        prune_tail(&mut both_ranked, &mut both_related, true, 0.30);
        assert_eq!(both_ranked, vec![(1, 0.10)]);
        assert_eq!(both_related, vec![(3, 0.05)]);
    }
}
