//! Optional, strictly bounded semantic span alignment backed by the already-loaded
//! local embedder (`crate::ports::Embedder`).
//!
//! Authority invariants:
//! - Never runs when vectors are disabled, embedder is not `Ready`, or the call's
//!   deadline leaves less than `MIN_RESERVE`.
//! - Hard-capped per Recall call (`MAX_PAIRS`) and per span (`MAX_SPAN_BYTES`) so
//!   worst-case tail latency stays bounded.
//! - Used ONLY to align open-vocabulary object/action phrases AFTER the caller has
//!   already proved subject identity, polarity, modality, answer-slot presence, and
//!   absence of conflicting concrete modifiers or siblings.

use std::cell::Cell;
use std::time::{Duration, Instant};

use crate::ports::{Embedder, EmbedderState, Purpose};

const MIN_RESERVE: Duration = Duration::from_millis(15);
const MAX_PAIRS: usize = 4;
const MAX_SPAN_BYTES: usize = 160;

pub(in crate::read::recall) struct SpanAligner<'a> {
    embedder: Option<&'a dyn Embedder>,
    deadline: Option<Instant>,
    used: Cell<usize>,
}

impl<'a> SpanAligner<'a> {
    pub(in crate::read::recall) fn new(embedder: Option<&'a dyn Embedder>, deadline: Option<Instant>) -> Self {
        Self {
            embedder,
            deadline,
            used: Cell::new(0),
        }
    }

    pub(in crate::read::recall) fn disabled() -> Self {
        Self {
            embedder: None,
            deadline: None,
            used: Cell::new(0),
        }
    }

    /// Cosine similarity in `[-1.0, 1.0]` between two short spans, or `None` if
    /// vectors are unavailable, the budget is exhausted, or the deadline is tight.
    pub(in crate::read::recall) fn similarity(&self, left: &str, right: &str) -> Option<f32> {
        let embedder = self.embedder?;
        if embedder.state() != EmbedderState::Ready {
            return None;
        }
        let left = left.trim();
        let right = right.trim();
        if left.is_empty() || right.is_empty() || left.len() > MAX_SPAN_BYTES || right.len() > MAX_SPAN_BYTES {
            return None;
        }
        if left.eq_ignore_ascii_case(right) {
            return Some(1.0);
        }
        let used = self.used.get();
        if used >= MAX_PAIRS {
            return None;
        }
        if self.deadline.is_some_and(|d| Instant::now() + MIN_RESERVE >= d) {
            return None;
        }
        self.used.set(used + 1);
        let vecs = embedder.embed(Purpose::Query, &[left, right]).ok()?;
        let [a, b] = vecs.as_slice() else { return None };
        if a.len() != b.len() || a.is_empty() {
            return None;
        }
        let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
        dot.is_finite().then_some(dot)
    }

    pub(in crate::read::recall) fn similar(&self, left: &str, right: &str, threshold: f32) -> bool {
        self.similarity(left, right).is_some_and(|s| s >= threshold)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::{EmbedError, EmbeddingSpaceSpec};

    struct Stub {
        ready: bool,
        vecs: Vec<Vec<f32>>,
        spec: EmbeddingSpaceSpec,
    }

    impl Stub {
        fn new(ready: bool, vecs: Vec<Vec<f32>>) -> Self {
            Self {
                ready,
                vecs,
                spec: EmbeddingSpaceSpec {
                    model: "stub".into(),
                    weights_hash: "0".repeat(16),
                    dims: 2,
                    pooling: "cls".into(),
                    query_prefix: String::new(),
                    doc_prefix: String::new(),
                    max_tokens: 32,
                    code_center: vec![0.0, 0.0],
                },
            }
        }
    }

    impl Embedder for Stub {
        fn space(&self) -> &EmbeddingSpaceSpec {
            &self.spec
        }
        fn max_batch(&self) -> usize {
            8
        }
        fn state(&self) -> EmbedderState {
            if self.ready {
                EmbedderState::Ready
            } else {
                EmbedderState::Unloaded
            }
        }
        fn embed(&self, _purpose: Purpose, _texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
            Ok(self.vecs.clone())
        }
    }

    #[test]
    fn disabled_not_ready_expired_and_capped_return_none() {
        assert_eq!(SpanAligner::disabled().similarity("spare cord", "extra cord"), None);
        let cold = Stub::new(false, vec![vec![1.0, 0.0], vec![1.0, 0.0]]);
        assert_eq!(SpanAligner::new(Some(&cold), None).similarity("a", "b"), None);

        let warm = Stub::new(true, vec![vec![0.8, 0.6], vec![0.8, 0.6]]);
        let tight = Some(Instant::now() + Duration::from_millis(2));
        assert_eq!(SpanAligner::new(Some(&warm), tight).similarity("a", "b"), None);

        let aligner = SpanAligner::new(Some(&warm), None);
        for _ in 0..MAX_PAIRS {
            assert!(aligner.similar("a", "b", 0.99));
        }
        assert_eq!(aligner.similarity("a", "b"), None);
    }
}
