//! The `[recall]` configuration (architecture §12, recall §3.5): the deadline recall plans to.

/// Recall's deadline, its fusion reserve and the query cap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecallConfig {
    /// `recall.deadline_ms`: `D` when the call carries no `deadline_ms` (20 to 10,000).
    pub deadline_ms: u64,
    /// `recall.fusion_reserve_ms` `R`: fusion, multipliers, collapse, packing and rendering
    /// (A1a-9 re-sets it from the measured fusion time). The cut-off is `D − R`.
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
}

impl Default for RecallConfig {
    fn default() -> Self {
        Self {
            deadline_ms: 80,
            fusion_reserve_ms: 15,
            query_embed_max_tokens: 32,
            graph_waits_for_vector: false,
            embed_first: false,
            lexical_max_terms: None,
        }
    }
}

impl RecallConfig {
    /// The values with the documented ranges applied.
    pub fn clamped(self) -> Self {
        Self {
            deadline_ms: self.deadline_ms.clamp(20, 10_000),
            query_embed_max_tokens: self.query_embed_max_tokens.clamp(1, 512),
            ..self
        }
    }
}
