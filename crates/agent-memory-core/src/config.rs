//! The `[recall]` configuration (architecture §12, recall §3.5): the deadline recall plans to.

/// Recall's deadline, its fusion reserve and the query cap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecallConfig {
    /// `recall.deadline_ms`: `D` when the call carries no `deadline_ms` (20 to 10,000).
    pub deadline_ms: u64,
    /// `recall.fusion_reserve_ms` `R`: fusion, multipliers, collapse, packing and rendering
    /// (A1a-9 re-set it from 15 to 4 ms: measured fuse+pack p50 0.6, p99 1.1, p99.9 2.2, max 3.4 ms
    /// at 10k and 100k memories on the shared dev VM, bench `recall-fusion`). The cut-off is `D − R`.
    pub fusion_reserve_ms: u64,
    /// `recall.query_embed_max_tokens`: the query is embedded from its first tokens only (1 to
    /// 512); spotting, the lexical generator and episodes use the whole query.
    pub query_embed_max_tokens: usize,
    /// Wait for the vector branch (until the cut-off) before the graph's second wave, so that the
    /// answer does not depend on timing. Recall §3.5 starts the second wave when L is done with
    /// whatever V has by then (`false`, the server's default); the deterministic evaluation
    /// harnesses set `true`.
    pub graph_waits_for_vector: bool,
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
    /// `recall.rerank_top`: the top candidates the cross-encoder reorders (recall §3.7); 0 is off,
    /// and so is an engine without a reranker (`rerank_unavailable`).
    pub rerank_top: usize,
    /// `recall.rerank_best_top`: the candidates the best cross-encoder reorders when it runs (it
    /// has the time to read deeper; 0 is off for that model).
    pub rerank_best_top: usize,
    /// `recall.rerank_budget_ms`: the time the fast cross-encoder needs. It runs only when that much
    /// is left before the call's `deadline_ms` (without one: the later of the server's deadline and
    /// the 99 ms end-to-end target).
    pub rerank_budget_ms: u64,
    /// `recall.rerank_best_budget_ms`: the time the best cross-encoder needs; it runs instead of the
    /// fast one when the call leaves that much (a caller asks for it with a longer `deadline_ms`).
    pub rerank_best_budget_ms: u64,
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
}

impl Default for RecallConfig {
    fn default() -> Self {
        Self {
            deadline_ms: 80,
            fusion_reserve_ms: 4,
            query_embed_max_tokens: 32,
            graph_waits_for_vector: false,
            embed_first: true,
            lexical_max_terms: None,
            salience_factor: true,
            rerank_top: 0,
            rerank_best_top: 0,
            rerank_budget_ms: 30,
            rerank_best_budget_ms: 500,
            source_tag: true,
            verifier_top: 6,
            verifier_budget_ms: 35,
            verify_on_read: true,
        }
    }
}

impl RecallConfig {
    /// The values with the documented ranges applied.
    pub fn clamped(self) -> Self {
        Self {
            deadline_ms: self.deadline_ms.clamp(20, 10_000),
            query_embed_max_tokens: self.query_embed_max_tokens.clamp(1, 512),
            rerank_top: self.rerank_top.min(100),
            rerank_best_top: self.rerank_best_top.min(100),
            rerank_budget_ms: self.rerank_budget_ms.clamp(1, 10_000),
            rerank_best_budget_ms: self.rerank_best_budget_ms.clamp(1, 10_000),
            verifier_top: self.verifier_top.min(24),
            verifier_budget_ms: self.verifier_budget_ms.clamp(1, 10_000),
            ..self
        }
    }
}
