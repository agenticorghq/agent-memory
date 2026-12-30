//! Ports of the core besides storage (plan §2.2): one clock for everything time-dependent, the id
//! source and the embedder. The workspace port arrives with the manifest indexer.

use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};

/// One clock for everything time-dependent: validity, stages, decay, and the server's token and
/// enrollment expiry. The bench injects a [`VirtualClock`].
pub trait Clock: Send + Sync {
    fn now_ms(&self) -> i64;
}

/// Wall-clock time.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    }
}

/// A settable clock for the testkit and the bench: never moves on its own, never backwards.
#[derive(Debug, Default)]
pub struct VirtualClock {
    ms: AtomicI64,
}

impl VirtualClock {
    pub fn new(ms: i64) -> Self {
        Self { ms: AtomicI64::new(ms) }
    }

    /// Sets the time; refuses to move backwards.
    pub fn set(&self, ms: i64) -> Result<(), String> {
        let now = self.ms.load(Ordering::SeqCst);
        if ms < now {
            return Err(format!("the virtual clock never moves backwards ({ms} < {now})"));
        }
        self.ms.store(ms, Ordering::SeqCst);
        Ok(())
    }

    /// Moves the time forward by `by` milliseconds.
    pub fn advance(&self, by: i64) -> Result<(), String> {
        if by < 0 {
            return Err("the virtual clock never moves backwards".into());
        }
        self.ms.fetch_add(by, Ordering::SeqCst);
        Ok(())
    }
}

impl Clock for VirtualClock {
    fn now_ms(&self) -> i64 {
        self.ms.load(Ordering::SeqCst)
    }
}

/// A 128-bit UUID.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Uuid(pub [u8; 16]);

impl Uuid {
    /// The canonical hyphenated lower-case form.
    pub fn hyphenated(&self) -> String {
        let h = hex(&self.0);
        format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
    }

    /// The last 10 hex digits: the tail of a short ref (`m-` + these).
    pub fn tail10(&self) -> String {
        hex(&self.0[11..16])[..10].to_string()
    }

    /// Parses the hyphenated or plain 32-hex form.
    pub fn parse(s: &str) -> Option<Uuid> {
        let digits: Vec<u8> = s.bytes().filter(|b| *b != b'-').collect();
        if digits.len() != 32 || s.len() != 36 && s.len() != 32 {
            return None;
        }
        let mut out = [0u8; 16];
        for (i, pair) in digits.chunks(2).enumerate() {
            let hi = (pair[0] as char).to_digit(16)?;
            let lo = (pair[1] as char).to_digit(16)?;
            out[i] = (hi * 16 + lo) as u8;
        }
        Some(Uuid(out))
    }
}

/// Lower-case hex.
pub fn hex(b: &[u8]) -> String {
    const H: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(b.len() * 2);
    for &x in b {
        s.push(H[usize::from(x >> 4)] as char);
        s.push(H[usize::from(x & 15)] as char);
    }
    s
}

/// Ids for stored objects and tokens.
pub trait IdSource: Send + Sync {
    /// A UUIDv7 with the given millisecond time.
    fn uuid_v7(&self, now_ms: i64) -> Uuid;
    /// 128 random bits for tokens and lease tokens.
    fn token_128(&self) -> [u8; 16];
}

/// UUIDv7 layout: 48-bit time, version 7, variant 10, the rest from `rand`.
pub fn uuid_v7_from(now_ms: i64, rand: [u8; 16]) -> Uuid {
    let mut b = rand;
    let t = (now_ms.max(0) as u64).to_be_bytes();
    b[..6].copy_from_slice(&t[2..8]);
    b[6] = 0x70 | (b[6] & 0x0f);
    b[8] = 0x80 | (b[8] & 0x3f);
    Uuid(b)
}

fn splitmix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// Deterministic ids from a seed and a counter (tests and the bench: the same trace gives the same
/// refs). Not for tokens in a server.
#[derive(Debug)]
pub struct SeqIds {
    seed: u64,
    counter: AtomicU64,
}

impl SeqIds {
    pub fn new(seed: u64) -> Self {
        Self {
            seed,
            counter: AtomicU64::new(0),
        }
    }

    fn next(&self) -> [u8; 16] {
        let n = self.counter.fetch_add(1, Ordering::SeqCst);
        let a = splitmix(self.seed ^ splitmix(n));
        let b = splitmix(a ^ n.rotate_left(17));
        let mut out = [0u8; 16];
        out[..8].copy_from_slice(&a.to_be_bytes());
        out[8..].copy_from_slice(&b.to_be_bytes());
        out
    }
}

impl IdSource for SeqIds {
    fn uuid_v7(&self, now_ms: i64) -> Uuid {
        uuid_v7_from(now_ms, self.next())
    }
    fn token_128(&self) -> [u8; 16] {
        self.next()
    }
}

/// Ids seeded from the process's hash randomness and the time. Unique, not cryptographic: the
/// server's credential paths use the platform's random source (`agent-memory-platform`).
#[derive(Debug)]
pub struct RandomIds(SeqIds);

impl Default for RandomIds {
    fn default() -> Self {
        use std::hash::{BuildHasher, Hasher};
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_i64(SystemClock.now_ms());
        h.write_u32(std::process::id());
        RandomIds(SeqIds::new(h.finish()))
    }
}

impl IdSource for RandomIds {
    fn uuid_v7(&self, now_ms: i64) -> Uuid {
        self.0.uuid_v7(now_ms)
    }
    fn token_128(&self) -> [u8; 16] {
        self.0.token_128()
    }
}

/// Why the text is embedded: prefixes are applied per purpose (the default model has none).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Query,
    Document,
}

/// The embedder's state (`status`, `meta.degraded`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EmbedderState {
    /// P1a-A5: the model is not installed and nothing is fetching it (`download = "manual"`).
    Missing,
    /// P1a-A5: the model is downloading (`meta.degraded: ["vector_downloading"]`).
    Downloading {
        done: u64,
        total: u64,
    },
    Loading,
    Ready,
    Unloaded,
    Failed(String),
}

/// What an embedder produces: the model, its weights hash, dimensions, pooling, prefixes, the
/// token limit and the code centre from the model manifest (server and CLI §9; storage §10.3).
#[derive(Debug, Clone, PartialEq)]
pub struct EmbeddingSpaceSpec {
    pub model: String,
    /// blake3 hex of the weights file.
    pub weights_hash: String,
    pub dims: u32,
    pub pooling: String,
    pub query_prefix: String,
    pub doc_prefix: String,
    pub max_tokens: u32,
    pub code_center: Vec<f32>,
}

impl EmbeddingSpaceSpec {
    /// `<model>@<weights hash12>/<dims>/c<centre hash8>` (storage §7.4 `embedding_spaces.name`).
    pub fn space_name(&self) -> String {
        let c = crate::model::vectors::center_hash(&self.code_center);
        format!(
            "{}@{}/{}/c{}",
            self.model,
            &self.weights_hash[..self.weights_hash.len().min(12)],
            self.dims,
            &c[..8]
        )
    }

    /// Whether `space` was produced by the same embedding model and settings (independent of the
    /// code centre stored in `space.code_center`).
    pub fn matches_model(&self, space: &crate::model::vectors::EmbeddingSpace) -> bool {
        space.model == self.model
            && space.weights_hash == self.weights_hash
            && space.dims == self.dims
            && space.pooling == self.pooling
            && space.query_prefix == self.query_prefix
            && space.doc_prefix == self.doc_prefix
            && space.max_tokens == self.max_tokens
    }

    /// Finds the bank's active space for this model (main or `#aside`).
    ///
    /// Prefers an exact `space_name()` match (the current default centre) and falls back to any
    /// active space built by the same model so existing banks keep their stored `code_center`
    /// without rewriting stored codes on upgrade.
    pub fn find_space<'a>(
        &self,
        spaces: &'a [crate::model::vectors::EmbeddingSpace],
        aside: bool,
    ) -> Option<&'a crate::model::vectors::EmbeddingSpace> {
        let suffix = crate::model::vectors::ASIDE_SUFFIX;
        let exact = if aside {
            format!("{}{}", self.space_name(), suffix)
        } else {
            self.space_name()
        };
        if let Some(s) = spaces
            .iter()
            .find(|s| s.state == crate::model::vectors::SpaceState::Active && s.name == exact)
        {
            return Some(s);
        }
        spaces
            .iter()
            .find(|s| s.state == crate::model::vectors::SpaceState::Active && s.name.ends_with(suffix) == aside && self.matches_model(s))
    }

    /// Resolves the bank's active base space name (without `#aside`) for vector search.
    pub fn resolve_space_name(&self, spaces: &[crate::model::vectors::EmbeddingSpace]) -> Option<String> {
        if let Some(main) = self.find_space(spaces, false) {
            return Some(main.name.clone());
        }
        self.find_space(spaces, true)
            .and_then(|aside| aside.name.strip_suffix(crate::model::vectors::ASIDE_SUFFIX))
            .map(str::to_string)
    }
}

/// An embedding failure; never carries input text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbedError(pub String);

impl std::fmt::Display for EmbedError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for EmbedError {}

/// What a query is embedded from (recall §3.5): its first tokens, and a key naming exactly that
/// cut, so the per-store query-embedding cache is keyed by the truncated token sequence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryCut {
    pub text: String,
    pub key: String,
}

/// The embedding model (plan §2.2).
pub trait Embedder: Send + Sync {
    fn space(&self) -> &EmbeddingSpaceSpec;
    fn max_batch(&self) -> usize;
    fn state(&self) -> EmbedderState;
    /// Unit-norm vectors of exactly `space().dims`; prefixes applied per purpose.
    fn embed(&self, purpose: Purpose, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError>;
    // P1a-A14
    /// The first `cap` tokens of a query (the cut text is what gets embedded). The default cuts at
    /// `cap` whitespace-separated words, a token being at most a word; a model with a tokenizer
    /// overrides it to cut at tokens.
    fn query_cut(&self, text: &str, cap: usize) -> QueryCut {
        let cut: Vec<&str> = text.split_whitespace().take(cap.max(1)).collect();
        let text = cut.join(" ");
        let key = blake3::hash(text.as_bytes()).to_hex().to_string();
        QueryCut { text, key }
    }
}

/// Calibrated probabilities from a local Laya-style non-autoregressive System-1 semantic decision
/// encoder for a `(left, right)` pair.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct VerifierScores {
    /// `right` does not answer `left` (or misses the requested attribute, person, or scope).
    pub absent: f32,
    /// `right` directly answers `left` (or supplies a required hop/endpoint, or entails `left`).
    pub support: f32,
    /// `left` and `right` assert incompatible concurrent claims about the same subject/slot/event.
    pub contradict: f32,
    /// `right` is related background discussion, not a grounded direct answer.
    pub context_only: f32,
    /// `left` (newer assertion) explicitly updates, replaces, or supersedes `right` (older
    /// assertion), warranting bi-temporal `valid_to` invalidation (`0.0` on 3/4-class models).
    pub supersedes: f32,
}

/// How the later of two memories bears on the earlier one, as probabilities. What is missing to one is
/// the chance that they answer different questions and have nothing to do with each other.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Relation {
    /// The later one says the same again.
    pub same: f32,
    /// The later one says that the answer has changed.
    pub replaces: f32,
    /// Both claim to be the answer, and they cannot both be.
    pub conflicts: f32,
}

impl Relation {
    /// How likely the two answer the same question.
    pub fn related(&self) -> f32 {
        self.same + self.replaces + self.conflicts
    }

    /// How likely the later one can stand for the earlier one: it says the same, or what became of it.
    pub fn covers(&self) -> f32 {
        self.same + self.replaces
    }

    /// How likely they answer it differently, whether or not one says that the answer changed.
    pub fn disagree(&self) -> f32 {
        self.replaces + self.conflicts
    }
}

/// Local neural semantic verifier (read path, implemented in `agent-memory-embed`).
/// Replaces rule-based English syntax verifiers while `agent-memory-core` enforces deterministic
/// privacy, trust, bi-temporal snapshot, entity-scope, and rule invariants.
pub trait Verifier: Send + Sync {
    /// Whether the verifier can score. An idle-unloaded verifier is ready: it reloads on demand.
    fn ready(&self) -> bool;
    /// For `Status`: `ready`, `unloaded` or `loading`.
    fn state(&self) -> &'static str {
        if self.ready() {
            "ready"
        } else {
            "loading"
        }
    }
    /// Frees the weights after the configured idle time. True when it did.
    fn unload_if_idle(&self) -> bool {
        false
    }
    /// Batch-scores `(left, right)` text pairs; returns one [`VerifierScores`] per pair.
    fn verify(&self, pairs: &[(&str, &str)]) -> Result<Vec<VerifierScores>, EmbedError>;
    /// Bounded-wait batch scoring for latency-sensitive synchronous `Recall` reads.
    /// Returns `Ok(None)` when the verifier CPU slot is saturated beyond `max_wait`, allowing
    /// `Recall` to shed sync verification (`verifier_late`) cleanly without starving readers.
    fn verify_within(&self, pairs: &[(&str, &str)], _max_wait: std::time::Duration) -> Result<Option<Vec<VerifierScores>>, EmbedError> {
        self.verify(pairs).map(Some)
    }
    /// A larger model that Recall has read the best memories again: slower, and right more often.
    fn deeper(&self) -> Option<&dyn Verifier> {
        None
    }
    /// How each `(later, earlier)` pair of memories is related. `None`: this model cannot tell, so the
    /// background pipeline links and closes nothing by meaning.
    fn relate(&self, _pairs: &[(&str, &str)]) -> Result<Option<Vec<Relation>>, EmbedError> {
        Ok(None)
    }
    /// [`Verifier::relate`] for a caller that waits. `None` also when the model is busy or not in memory for `max_wait`.
    fn relate_within(&self, pairs: &[(&str, &str)], _max_wait: std::time::Duration) -> Result<Option<Vec<Relation>>, EmbedError> {
        self.relate(pairs)
    }
    /// Whether the model was trained to tell what a query asks for, from the pair (query,
    /// [`QueryIntent::PAIR`]).
    fn reads_intent(&self) -> bool {
        false
    }
}

/// Optional deeper second-stage answerability checker (T-A678) that re-reads only the 1–3
/// memories `Recall` is about to return. Built as a low-rank adapter over the already-loaded
/// search encoder so it adds zero base-model RAM.
pub trait SecondStageChecker: Send + Sync {
    /// Whether the second-stage checker is loaded and ready to score.
    fn ready(&self) -> bool;
    /// Scores `(query, candidate_text)` pairs, returning calibrated answerability probabilities
    /// in `[0.0, 1.0]` (`>= 0.5` confirms the candidate answers the query).
    fn check(&self, pairs: &[(&str, &str)]) -> Result<Vec<f32>, EmbedError>;
    /// Bounded-wait scoring for latency-sensitive `Recall`. Returns `Ok(None)` when saturated
    /// beyond `max_wait`, allowing `Recall` to shed the second stage cleanly without failing.
    fn check_within(&self, pairs: &[(&str, &str)], _max_wait: std::time::Duration) -> Result<Option<Vec<f32>>, EmbedError> {
        self.check(pairs).map(Some)
    }
}

/// What a Recall query asks for. It decides whether the answer has to be verified.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueryIntent {
    /// Whatever is relevant: a task, a request for instructions, "show me everything about".
    Browse,
    /// The name of a thing, such as "spare keys".
    Label,
    /// Something that a memory either states or does not.
    Question,
    /// The order of two dated events, or the time between them.
    Comparison,
}

impl QueryIntent {
    /// Stands in for the memory in the pair that asks a verifier for the intent of a query.
    pub const PAIR: &'static str = "[intent]";

    /// The first four classes stand for the intents (`tools/train-verifier/answerability.py`).
    /// `marked`: the query has a question mark. That is a question in every language, so whatever
    /// else the model takes it for, it never escapes the check of its answer as a [`Self::Browse`].
    pub fn from_scores(s: &VerifierScores, marked: bool) -> Self {
        [
            (if marked { -1.0 } else { s.absent }, Self::Browse),
            (s.support, Self::Label),
            (s.contradict, Self::Question),
            (s.context_only, Self::Comparison),
        ]
        .into_iter()
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map_or(Self::Question, |(_, intent)| intent)
    }
}

/// Snapshot view of an active memory supplied to a background [`MemoryCurator`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExistingMemoryView {
    pub r#ref: String,
    pub kind: crate::model::enums::Kind,
    pub text: String,
    pub valid_from_ms: i64,
}

/// Structured maintenance action proposed by a background [`MemoryCurator`].
/// Every action is validated by deterministic core policy, trust, and drift-budget invariants
/// before mutating the store.
#[derive(Debug, Clone, PartialEq)]
pub enum CuratorAction {
    /// Add a structured memory distilled from observations.
    Add {
        kind: crate::model::enums::Kind,
        text: String,
        about: Vec<String>,
        triple: Option<crate::model::memory::RawTriple>,
        valid_from_ms: Option<i64>,
        salience: Option<f32>,
    },
    /// Supersede an outdated active memory with revised state or preference at write time.
    Supersede {
        target_ref: String,
        new_text: String,
        triple: Option<crate::model::memory::RawTriple>,
        reason: String,
    },
    /// Record an explicit write-time contradiction edge between two active memories.
    FlagConflict { ref_a: String, ref_b: String, slot: String },
    /// Evolve a relationship memory about a person or peer agent.
    UpdateRelationship {
        counterpart: String,
        summary: String,
        lineage_refs: Vec<String>,
    },
    /// Propose a probationary core-memory trait/value/purpose backed by lineage.
    ProposeIdentity {
        facet: crate::model::identity::Facet,
        text: String,
        lineage_refs: Vec<String>,
    },
    /// Store or revise a procedural playbook ("how things work" -> `Kind::Lesson` /
    /// `StoredKind::Procedure`), optionally superseding an earlier active playbook version.
    UpsertProcedure {
        title: String,
        trigger: String,
        steps: Vec<String>,
        about: Vec<String>,
        supersedes_ref: Option<String>,
    },
}

impl CuratorAction {
    /// Keeps what was said, word for word. It holds since `at`.
    pub fn said(text: &str, at: crate::storage::Millis) -> Self {
        Self::Add {
            kind: crate::model::enums::Kind::Fact,
            text: text.trim().into(),
            about: vec![],
            triple: None,
            valid_from_ms: Some(at),
            salience: None,
        }
    }
}

/// A sentence of a conversation, and who said it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Said<'a> {
    pub speaker: &'a str,
    pub text: &'a str,
}

/// What a curator makes of a sentence.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Reading {
    /// It states something worth remembering.
    pub keep: bool,
    /// It cannot be understood without what was said before it.
    pub leans: bool,
    /// These are somebody else's words, which the speaker quotes, forwards or pastes.
    pub quoted: bool,
    /// A user tells the assistant with it how to work or answer from now on, or takes that back. Then it is kept, too.
    pub wish: bool,
}

/// What a curator does first about an observation, without the words it would write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    /// The bank needs no change.
    Nothing,
    Add,
    Supersede,
    FlagConflict,
    UpdateRelationship,
    ProposeIdentity,
    UpsertProcedure,
}

impl Choice {
    /// The choice that a list of actions starts with.
    pub fn first(actions: &[CuratorAction]) -> Self {
        match actions.first() {
            None => Choice::Nothing,
            Some(CuratorAction::Add { .. }) => Choice::Add,
            Some(CuratorAction::Supersede { .. }) => Choice::Supersede,
            Some(CuratorAction::FlagConflict { .. }) => Choice::FlagConflict,
            Some(CuratorAction::UpdateRelationship { .. }) => Choice::UpdateRelationship,
            Some(CuratorAction::ProposeIdentity { .. }) => Choice::ProposeIdentity,
            Some(CuratorAction::UpsertProcedure { .. }) => Choice::UpsertProcedure,
        }
    }
}

/// Background self-maintaining memory curator (local fine-tuned SLM or pluggable LLM endpoint).
/// Runs asynchronously off the write/read hot paths to keep memory reconciled, structured, and
/// current.
pub trait MemoryCurator: Send + Sync {
    /// Whether the curator model/endpoint is configured and available to process jobs (an
    /// idle-unloaded local curator still returns `true` so callers wake and reload it on demand).
    fn ready(&self) -> bool {
        true
    }
    /// Live residency state for observability (`"ready"`, `"unloaded"`, or `"loading"`).
    fn state(&self) -> &'static str {
        if self.ready() {
            "ready"
        } else {
            "loading"
        }
    }
    /// Drops resident model weights when the curator has been idle past its configured timeout.
    /// Returns `true` when weights were actually released.
    fn unload_if_idle(&self) -> bool {
        false
    }
    /// Whether the same question gets the same answer, so that one which is no use is not asked for again.
    fn repeats_itself(&self) -> bool {
        false
    }
    fn reconcile(&self, observation: &str, existing: &[ExistingMemoryView]) -> Result<Vec<CuratorAction>, String>;

    /// Whether the text in its actions is fit to be remembered. A small model reads well and writes badly: it
    /// copies what it was shown, mixes notes and drops what it was told. One that says `false` is never asked to
    /// write, and what somebody told it is kept word for word.
    fn writes(&self) -> bool {
        true
    }

    /// Reads a conversation sentence by sentence. A curator that writes well says `None` and gets the
    /// whole conversation through [`Self::reconcile`]; for the others, what they keep is quoted.
    fn read(&self, _said: &[Said<'_>]) -> Result<Option<Vec<Reading>>, String> {
        Ok(None)
    }

    /// How likely it is, for each of `older`, that it no longer holds now that `said` is true, whether or
    /// not `said` repeats the question it answers. `None` when this curator cannot tell.
    fn outdated(&self, _said: &str, _older: &[&str]) -> Result<Option<Vec<f32>>, String> {
        Ok(None)
    }

    /// Loads what the next call needs, so that the call itself spends its time on the answer.
    fn warm(&self) {}

    /// What [`Self::reconcile`] would do first, answered by `until`. `None` when that is too soon:
    /// asking the same again continues where this call stopped. A curator that cannot stop halfway,
    /// such as an external command, answers late.
    fn choose(&self, observation: &str, existing: &[ExistingMemoryView], _until: std::time::Instant) -> Result<Option<Choice>, String> {
        self.reconcile(observation, existing).map(|a| Some(Choice::first(&a)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_clock_never_goes_back() {
        let c = VirtualClock::new(1000);
        c.advance(5).unwrap();
        assert_eq!(c.now_ms(), 1005);
        assert!(c.set(1004).is_err());
        c.set(2000).unwrap();
        assert_eq!(c.now_ms(), 2000);
    }

    #[test]
    fn uuid_v7_layout_and_refs() {
        let ids = SeqIds::new(7);
        let u = ids.uuid_v7(1_772_355_600_000);
        let s = u.hyphenated();
        assert_eq!(&s[14..15], "7", "version 7");
        assert!(matches!(&s[19..20], "8" | "9" | "a" | "b"), "variant");
        assert_eq!(Uuid::parse(&s), Some(u));
        assert_eq!(u.tail10().len(), 10);
        assert_ne!(ids.uuid_v7(0), ids.uuid_v7(0));
        assert_eq!(SeqIds::new(7).uuid_v7(1_772_355_600_000), u, "deterministic");
    }
}
