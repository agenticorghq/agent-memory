//! The `[recall]` configuration (architecture §12, recall §3.5): the deadline recall plans to.

/// Default relative-to-top score cutoff for pruning low-relevance recall tail noise.
/// Calibrated so RRF rank-30 multi-generator relevant hits (~0.27-0.31 of top) survive without
/// recall@k loss while single-generator low-rank tail noise (~0.15-0.21 of top, e.g. ~0.02 vs >=0.11)
/// is pruned cleanly.
pub const DEFAULT_MIN_SCORE_RATIO: f64 = 0.25;

/// Recall's deadline, its fusion reserve and the query cap.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RecallConfig {
    /// `recall.deadline_ms`: `D` when the call carries no `deadline_ms` (20 to 10,000). Long enough for a busy server to
    /// find everything and check it. One that is not busy answers long before (AM-ADR-146).
    pub deadline_ms: u64,
    /// `recall.fusion_reserve_ms` `R`: fusion, multipliers, collapse, packing and rendering
    /// (A1a-9 re-set it from 15 to 4 ms: measured fuse+pack p50 0.6, p99 1.1, p99.9 2.2, max 3.4 ms
    /// at 10k and 100k memories on the shared dev VM, bench `recall-fusion`). The cut-off is `D − R`.
    pub fusion_reserve_ms: u64,
    /// `recall.query_embed_max_tokens`: the query is embedded from its first tokens only (1 to
    /// 512); spotting, the lexical generator and episodes use the whole query.
    pub query_embed_max_tokens: usize,
    /// Experiment (default off): start the query embedding before spotting, rules and the walk.
    pub embed_first: bool,
    /// Experiment (default `None`: 24): lexical search keeps this many query terms, the ones in
    /// the fewest memories (the highest IDF).
    pub lexical_max_terms: Option<usize>,
    /// `recall.salience_factor`: rank with `I` (importance, recall §3.2). On by default since round
    /// 25: `I` is boost-only and reads only salience backed by evidence (feedback, outcomes, stakes,
    /// surprise, tags), so a memory without such evidence ranks with exactly 1. The affine form of
    /// round 24 (`0.9 + 0.3 · S`) was off (AM-ADR-90): it cost S3 1.7 NDCG points by reordering
    /// memories on novelty-only salience.
    pub salience_factor: bool,
    /// `recall.source_tag` (T1-A6, round 29): a recalled memory learned in another thread names
    /// it, `(from thread 'Billing retry')`. Only sessions with a title, a kind other than `main` or
    /// a fork point are named, so a store without threads renders exactly as before.
    pub source_tag: bool,
    /// Maximum top authorized candidates evaluated by the local neural [`crate::ports::Verifier`].
    pub verifier_top: usize,
    /// Remaining deadline budget (ms) required to invoke the local neural verifier.
    pub verifier_budget_ms: u64,
    /// Whether live `Recall` invokes the configured neural [`crate::ports::Verifier`] synchronously.
    /// Set `false` to run the verifier strictly in the asynchronous background consolidation pipeline
    /// (`0 ms` live Recall overhead; pre-computed `LinkType::Contradicts` edges still surface in `O(1)`).
    pub verify_on_read: bool,
    /// Opt-in second-stage answerability checker (T-A678, default `false`): re-reads only the 1–3
    /// memories Stage 1 is about to return using a low-rank adapter over the search encoder.
    pub second_stage_check: bool,
    /// Remaining deadline budget (ms) required to invoke the second-stage checker.
    pub second_stage_budget_ms: u64,
    /// Relative-to-top score floor (`0.0..=1.0`, default `0.25`) for pruning low-relevance tail
    /// entries in non-reading recalls. `0.0` disables tail pruning.
    pub min_score_ratio: f64,
}

impl Default for RecallConfig {
    fn default() -> Self {
        Self {
            deadline_ms: 250,
            fusion_reserve_ms: 4,
            query_embed_max_tokens: 32,
            embed_first: true,
            lexical_max_terms: None,
            salience_factor: true,
            source_tag: true,
            verifier_top: 6,
            verifier_budget_ms: 35,
            verify_on_read: true,
            second_stage_check: false,
            second_stage_budget_ms: 25,
            min_score_ratio: DEFAULT_MIN_SCORE_RATIO,
        }
    }
}

impl RecallConfig {
    /// The values with the documented ranges applied.
    pub fn clamped(self) -> Self {
        Self {
            deadline_ms: self.deadline_ms.clamp(20, 10_000),
            query_embed_max_tokens: self.query_embed_max_tokens.clamp(1, 512),
            verifier_top: self.verifier_top.min(24),
            verifier_budget_ms: self.verifier_budget_ms.clamp(1, 10_000),
            second_stage_budget_ms: self.second_stage_budget_ms.clamp(1, 10_000),
            min_score_ratio: if self.min_score_ratio.is_finite() {
                self.min_score_ratio.clamp(0.0, 1.0)
            } else {
                DEFAULT_MIN_SCORE_RATIO
            },
            ..self
        }
    }
}
