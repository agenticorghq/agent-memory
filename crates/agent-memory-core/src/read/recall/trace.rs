//! Per-branch timing of one `recall` (P1a A14 instrumentation): where a call's time goes, for the
//! latency harness. Collected only when the engine's trace is on (`Engine::set_recall_trace`);
//! it changes no answer and is not part of the wire.

use std::sync::{Arc, Mutex};
use std::time::Instant;

/// The embedding job's own clock: when it was queued, when a pool thread began it, when it ended.
#[derive(Debug)]
pub struct EmbedTiming {
    pub submitted: Instant,
    pub begun: Mutex<Option<Instant>>,
    pub ended: Mutex<Option<Instant>>,
}

impl EmbedTiming {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            submitted: Instant::now(),
            begun: Mutex::new(None),
            ended: Mutex::new(None),
        })
    }
}

/// What the selected operator required. This contains no user data, scores or source IDs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Operator {
    #[default]
    Browse,
    Identity,
    State,
    Time,
    Linked,
    Conflict,
    Property,
    Preference,
    Observation,
    Personal,
    Context,
}

/// Reason for the result of the bounded second look, before packing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReviewResult {
    #[default]
    Skipped,
    NoWitness,
    Weak,
    Competing,
    Message,
    Assertion,
    Corroborated,
    Context,
}

/// Counts only. Keep even a rejected candidate's identity and score private.
#[derive(Clone, Copy, Debug, Default)]
pub struct ReviewTrace {
    pub result: ReviewResult,
    pub considered: usize,
    pub scored: usize,
    pub above_floor: usize,
}

/// Subtractive stages of a single call, available only to the local tracing harness.
/// A nonempty shortlist doesn't tell us whether the *right* evidence was retrieved.
#[derive(Clone, Copy, Debug, Default)]
pub struct EvidenceTrace {
    pub review: ReviewTrace,
    pub operator: Operator,
    pub question: bool,
    pub eligible_memories: usize,
    pub eligible_snippets: usize,
    pub selected: usize,
    pub packed: usize,
    pub verification_us: u64,
}

/// Microseconds per branch of one call; `*_at_us` are counted from the call's receipt.
#[derive(Debug, Default, Clone)]
pub struct RecallTrace {
    pub evidence: EvidenceTrace,
    /// Time to acquire the evidence snapshot, plus admission checkout if split.
    pub reader_wait_us: u64,
    /// Time holding either snapshot, including release and any vector wait while held.
    pub reader_hold_us: u64,
    /// Fresh snapshot, privacy validation and response revision.
    pub validation_us: u64,
    /// Receipt to the embedding being queued. Early admission or `recall.embed_first`
    /// queues it before spotting, rules and the walk.
    pub pre_embed_us: u64,
    /// Resolving `about` and spotting names in the query.
    pub spot_us: u64,
    /// The rules and the walk from the seeds.
    pub walk_us: u64,
    /// Cutting the query to its first tokens (tokenizer), on the handler thread.
    pub cut_us: u64,
    /// Queued to a pool thread starting it.
    pub embed_queue_us: u64,
    /// The forward pass on the pool thread.
    pub embed_run_us: u64,
    /// When the embedding finished, from receipt (`None`: not finished when the call answered).
    pub embed_done_at_us: Option<u64>,
    /// Lexical: planning, FTS5 and the frequent-term scoring.
    pub lexical_us: u64,
    /// The binary-code scan and rerank, once the vector is there.
    pub v_search_us: u64,
    /// The graph's spreading activation.
    pub graph_us: u64,
    /// Waiting for the embedding before a split evidence snapshot or after the graph,
    /// until the original cut-off.
    pub wait_us: u64,
    /// The cross-encoder step (recall §3.7), inside `fuse_pack_us`.
    pub rerank_us: u64,
    /// The search of captured messages, inside `fuse_pack_us`.
    pub episodes_us: u64,
    /// Fusion, multipliers, collapse and packing.
    pub fuse_pack_us: u64,
    pub total_us: u64,
    pub late: bool,
    /// The embedding was done when L finished (the graph's second wave had V).
    pub embed_ready_after_l: bool,
    /// The embedding job's clock, to read after the call (a late embedding ends later).
    pub embed_timing: Option<Arc<EmbedTiming>>,
    /// The call's receipt, to turn the job's instants into offsets.
    pub received: Option<Instant>,
}

impl RecallTrace {
    pub(super) fn record_job(&mut self, received: Instant, timing: Option<Arc<EmbedTiming>>) {
        self.received = Some(received);
        self.embed_timing = timing;
        if let Some(t) = &self.embed_timing {
            let begun = t.begun.lock().ok().and_then(|b| *b);
            let ended = t.ended.lock().ok().and_then(|e| *e);
            if let Some(b) = begun {
                self.embed_queue_us = us(b.saturating_duration_since(t.submitted));
                if let Some(e) = ended {
                    self.embed_run_us = us(e.saturating_duration_since(b));
                    self.embed_done_at_us = Some(us(e.saturating_duration_since(received)));
                }
            }
        }
    }

    /// Fills the embedding's numbers from its clock, waiting up to `wait` for a late one to end.
    pub fn finish_embedding(&mut self, wait: std::time::Duration) {
        let (Some(t), Some(rx)) = (self.embed_timing.clone(), self.received) else {
            return;
        };
        let end = Instant::now() + wait;
        loop {
            let ended = t.ended.lock().ok().and_then(|e| *e);
            let begun = t.begun.lock().ok().and_then(|b| *b);
            if let (Some(b), Some(e)) = (begun, ended) {
                self.embed_queue_us = us(b.saturating_duration_since(t.submitted));
                self.embed_run_us = us(e.saturating_duration_since(b));
                self.embed_done_at_us = Some(us(e.saturating_duration_since(rx)));
                return;
            }
            if Instant::now() >= end {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
}

pub fn us(d: std::time::Duration) -> u64 {
    d.as_micros().min(u128::from(u64::MAX)) as u64
}
