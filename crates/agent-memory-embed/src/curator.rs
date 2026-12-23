//! Local pure-Rust CPU [`MemoryCurator`] powered by a fine-tuned quantized Qwen2.5 GGUF SLM.
//!
//! It never runs inside `Remember`, `Capture` or `Recall`. In the background it reads what was said, on threads
//! that let the rest of the machine go first (`am-listener-*`). It writes only for a `Reconcile` call, whose
//! caller waits (`am-curator-*`).

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, TryLockError};
use std::time::{Duration, Instant};

use agent_memory_core::ports::{Choice, CuratorAction, EmbedError, ExistingMemoryView, MemoryCurator, Reading, Said};
use agent_memory_core::write::curator_protocol::{format_user_prompt, parse_actions, SYSTEM_PROMPT};
use candle_core::Tensor;
use tokenizers::Tokenizer;

use crate::hash_file;
use crate::idle::IdleModel;
use crate::outdated::{self, Outdated};
use crate::qwen_gguf::{KvCache, Part, QwenGguf};
use crate::readout::{self, ReadOut};

/// Environment variable pointing at a local quantized Curator GGUF model directory.
pub const CURATOR_DIR_ENV: &str = "AGENT_MEMORY_CURATOR_DIR";

/// Environment variable overriding `[curator] unload_after_minutes` (`0` = keep permanently loaded).
pub const CURATOR_UNLOAD_MINUTES_ENV: &str = "AGENT_MEMORY_CURATOR_UNLOAD_MINUTES";

/// Default idle duration before [`ManagedCurator`] releases its GGUF weights back to the OS
/// (matches `ManagedEmbedder`'s 15-minute idle policy).
pub const DEFAULT_UNLOAD_AFTER: Duration = Duration::from_secs(15 * 60);

/// How many threads work on the curator's answers. It has all the time in the world, and more threads need more
/// processor time for the same work: they wait for each other after every layer.
pub const DEFAULT_THREADS: usize = 1;

/// How many threads candle's own pool gets, read once by candle when it first multiplies quantized matrices. That
/// pool belongs to the process and not to us: left alone it takes every core, whatever `[curator] threads` says,
/// and its threads spin while they wait, also for one that has lost its core to another program.
pub const CANDLE_THREADS_ENV: &str = "CANDLE_NUM_THREADS";

/// Default maximum new JSON tokens generated per curation call.
pub const DEFAULT_MAX_NEW_TOKENS: usize = 192;

/// Default maximum total context sequence length (system prefix + existing + observation + output).
pub const DEFAULT_MAX_SEQ: usize = 1536;

/// Prompt tokens read at a time by [`LocalSlmCurator::choose`]: how often it looks at the clock.
const STEP_TOKENS: usize = 16;

/// The most tokens the model reads at once. Fewer cost more each, because every pass fetches all weights.
const PASS_TOKENS: usize = 256;

/// The words that name each choice in the curator's JSON.
const CHOICES: [(&str, Choice); 6] = [
    ("add", Choice::Add),
    ("supersede", Choice::Supersede),
    ("flag_conflict", Choice::FlagConflict),
    ("update_relationship", Choice::UpdateRelationship),
    ("propose_identity", Choice::ProposeIdentity),
    ("upsert_procedure", Choice::UpsertProcedure),
];

fn ce(what: &str, err: impl std::fmt::Display) -> EmbedError {
    EmbedError(format!("curator {what}: {err}"))
}

fn find_gguf(dir: &Path) -> Result<PathBuf, EmbedError> {
    for name in ["model.gguf", "curator.gguf", "model-q4_0.gguf", "model-q8_0.gguf"] {
        let p = dir.join(name);
        if p.is_file() {
            return Ok(p);
        }
    }
    Err(EmbedError(format!(
        "no GGUF model file found in {} (expected model.gguf)",
        dir.display()
    )))
}

/// A choice being made: the prompt and the answer so far, and how much of them the model has read.
struct Run {
    tokens: Vec<u32>,
    prompt: usize,
    read: usize,
    kv: KvCache,
}

/// Pure-Rust CPU local SLM implementing [`MemoryCurator`] with system-prompt KV prefix caching.
pub struct LocalSlmCurator {
    model: QwenGguf,
    tokenizer: Tokenizer,
    /// The state after the instructions for [`Self::generate_json`], made by the first call that writes.
    system_kv: OnceLock<KvCache>,
    stop_ids: Vec<u32>,
    max_new_tokens: usize,
    /// Writes, for a caller who waits.
    pool: rayon::ThreadPool,
    /// Reads, in the background.
    quiet: rayon::ThreadPool,
    /// How every answer starts, whatever it says.
    opening: Vec<u32>,
    /// One call at a time. Holds the choice that ran out of time.
    gate: Mutex<Option<Run>>,
    /// The state after [`readout::SYSTEM`], of the layers that read for the read-outs.
    reader_kv: KvCache,
    /// `None` for weights that no read-out was fitted on.
    readout: Option<ReadOut>,
    /// `None` for weights that no adapter was trained for.
    outdated: Option<Outdated>,
}

impl LocalSlmCurator {
    /// Loads a quantized Qwen2.5 Curator directory (`model.gguf` + `tokenizer.json`) onto CPU.
    pub fn load(dir: &Path, max_new_tokens: usize, threads: usize) -> Result<Self, EmbedError> {
        Self::load_with(dir, max_new_tokens, threads, || ())
    }

    /// As [`Self::load`]. The threads that work in the background call `yields` first.
    fn load_with(dir: &Path, max_new_tokens: usize, threads: usize, yields: fn()) -> Result<Self, EmbedError> {
        let gguf = find_gguf(dir)?;
        let tokenizer = Tokenizer::from_file(dir.join("tokenizer.json")).map_err(|e| ce("tokenizer.json", e))?;
        let threads = |name: &'static str, on_start: fn()| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(threads.clamp(1, 8))
                .thread_name(move |i| format!("{name}-{i}"))
                .start_handler(move |_| on_start())
                .build()
                .map_err(|e| ce("thread pool", e))
        };
        let pool = threads("am-curator", || ())?;
        let quiet = threads("am-listener", yields)?;
        let model = pool
            .install(|| QwenGguf::load(&gguf, DEFAULT_MAX_SEQ))
            .map_err(|e| ce("gguf load", e))?;

        let mut stop_ids = model.config().eos_token_ids.clone();
        for tok in ["<|im_end|>", "<|endoftext|>"] {
            if let Some(id) = tokenizer.token_to_id(tok) {
                if !stop_ids.contains(&id) {
                    stop_ids.push(id);
                }
            }
        }

        let reader_kv = prefix(&model, &tokenizer, &pool, readout::SYSTEM, readout::LAYERS)?;
        let hash = pool.install(|| hash_file(&gguf)).map_err(|e| ce("hash", e))?;
        let readout = ReadOut::of(&hash, model.config().hidden_size);
        let outdated = Outdated::of(&hash, model.config());

        let start = |answer: &str| tokenizer.encode(answer, false).map(|t| t.get_ids().to_vec());
        let nothing = start(r#"{"actions":[]}"#).map_err(|e| ce("tokenize", e))?;
        let something = start(r#"{"actions":[{"action":""#).map_err(|e| ce("tokenize", e))?;
        let opening = nothing
            .iter()
            .zip(&something)
            .take_while(|(a, b)| a == b)
            .map(|(a, _)| *a)
            .collect();

        Ok(Self {
            model,
            tokenizer,
            system_kv: OnceLock::new(),
            stop_ids,
            max_new_tokens: max_new_tokens.clamp(16, 512),
            pool,
            quiet,
            opening,
            gate: Mutex::new(None),
            reader_kv,
            readout,
            outdated,
        })
    }

    /// The state after the instructions for writing. Most conversations are only read, and never need it.
    fn system_kv(&self) -> Result<&KvCache, EmbedError> {
        if let Some(kv) = self.system_kv.get() {
            return Ok(kv);
        }
        let system = format!("<|im_start|>system\n{SYSTEM_PROMPT}<|im_end|>\n<|im_start|>user\n");
        let layers = self.model.config().num_hidden_layers;
        let kv = prefix(&self.model, &self.tokenizer, &self.pool, &system, layers)?;
        Ok(self.system_kv.get_or_init(|| kv))
    }

    /// The tokens after the system prompt, cut to leave room for the answer.
    fn prompt(&self, observation: &str, existing: &[ExistingMemoryView]) -> Result<Vec<u32>, EmbedError> {
        let user = format_user_prompt(observation, existing);
        let suffix = format!("{user}<|im_end|>\n<|im_start|>assistant\n");
        let ids = self.tokenizer.encode(suffix, false).map_err(|e| ce("user tokenize", e))?;
        let mut user_ids = ids.get_ids().to_vec();

        // Truncate long user inputs while preserving the EOS/turn tail.
        let sys_len = self.system_kv()?.seq_len();
        let max_user = DEFAULT_MAX_SEQ.saturating_sub(sys_len + self.max_new_tokens + 8);
        if user_ids.len() > max_user && max_user > 32 {
            let tail_keep = 24;
            user_ids.drain(max_user - tail_keep..user_ids.len() - tail_keep);
        }
        Ok(user_ids)
    }

    /// Runs greedy deterministic JSON generation for `(observation, existing)` on CPU.
    /// Returns `(raw_json, prompt_tokens, generated_tokens)`.
    pub fn generate_json(&self, observation: &str, existing: &[ExistingMemoryView]) -> Result<(String, usize, usize), EmbedError> {
        let user_ids = self.prompt(observation, existing)?;
        let prompt_tokens = user_ids.len();

        let system_kv = self.system_kv()?;
        let _guard = self.gate.lock().unwrap_or_else(|e| e.into_inner());
        let generated = self.pool.install(|| -> Result<Vec<u32>, EmbedError> {
            let mut kv = system_kv.clone();
            let logits = self.model.forward(&user_ids, &mut kv).map_err(|e| ce("prefill", e))?;
            let mut next = QwenGguf::argmax(&logits).map_err(|e| ce("argmax", e))?;
            let mut out = Vec::with_capacity(self.max_new_tokens);

            for _ in 0..self.max_new_tokens {
                if self.stop_ids.contains(&next) {
                    break;
                }
                out.push(next);
                // Early exit once the generated JSON object closes cleanly.
                if out.len() >= 4 {
                    if let Ok(partial) = self.tokenizer.decode(&out, true) {
                        if json_object_complete(&partial) {
                            break;
                        }
                    }
                }
                let logits = self.model.forward(&[next], &mut kv).map_err(|e| ce("decode", e))?;
                next = QwenGguf::argmax(&logits).map_err(|e| ce("argmax", e))?;
            }
            Ok(out)
        })?;

        let raw = self.tokenizer.decode(&generated, true).map_err(|e| ce("decode text", e))?;
        Ok((raw, prompt_tokens, generated.len()))
    }

    /// What "keep" and "leans" are fitted on: the state after the sentence, read on its own, and the mean
    /// over it.
    pub fn sentence_state(&self, speaker: &str, text: &str) -> Result<Vec<f32>, EmbedError> {
        Ok(self.sentence_states(&[Said { speaker, text }])?.remove(0))
    }

    /// [`Self::sentence_state`] of each.
    pub fn sentence_states(&self, said: &[Said<'_>]) -> Result<Vec<Vec<f32>>, EmbedError> {
        let mut starts: Vec<(&str, KvCache)> = vec![];
        let mut ids = Vec::with_capacity(said.len());
        for s in said {
            if !starts.iter().any(|(speaker, _)| *speaker == s.speaker) {
                starts.push((s.speaker, self.heard(s.speaker)?));
            }
            ids.push(self.line(s.text)?);
        }
        let start = |s: &Said<'_>| starts.iter().find(|(speaker, _)| *speaker == s.speaker).map(|(_, kv)| kv.clone());
        let mut rows = Vec::with_capacity(said.len());
        for pass in passes(&ids) {
            let mut caches: Vec<KvCache> = said[pass.clone()].iter().filter_map(start).collect();
            let mut parts: Vec<Part<'_>> = ids[pass.clone()]
                .iter()
                .zip(&mut caches)
                .map(|(tokens, cache)| Part { tokens, cache })
                .collect();
            rows.extend(self.states(&mut parts, &ids[pass])?);
        }
        Ok(rows)
    }

    /// What "quoted" is fitted on, for each sentence that a speaker says in a row: the state after the
    /// sentence and the mean over it, then both for the sentence before and the one after, or zeros.
    pub fn stretch_states(&self, speaker: &str, sentences: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
        let nothing = vec![0.0; 2 * self.model.config().hidden_size];
        let ids = sentences.iter().map(|text| self.line(text)).collect::<Result<Vec<_>, _>>()?;
        // One row of zeros before the first and after the last.
        let mut rows = vec![nothing.clone()];
        let start = self.heard(speaker)?;
        let mut kv = start.clone();
        for pass in passes(&ids) {
            let tokens = ids[pass.clone()].concat();
            if kv.seq_len() + tokens.len() > DEFAULT_MAX_SEQ {
                kv = start.clone();
            }
            let mut part = [Part {
                tokens: &tokens,
                cache: &mut kv,
            }];
            rows.extend(self.states(&mut part, &ids[pass])?);
        }
        rows.push(nothing);
        Ok(rows.windows(3).map(|r| [&r[1][..], &r[0], &r[2]].concat()).collect())
    }

    fn line(&self, text: &str) -> Result<Vec<u32>, EmbedError> {
        let ids = self
            .tokenizer
            .encode(format!("\n{text}"), false)
            .map_err(|e| ce("line tokenize", e))?;
        Ok(ids.get_ids().to_vec())
    }

    /// The state in which the model hears the first sentence of `speaker`.
    fn heard(&self, speaker: &str) -> Result<KvCache, EmbedError> {
        let ids = self
            .tokenizer
            .encode(readout::said_by(speaker), false)
            .map_err(|e| ce("speaker tokenize", e))?;
        let mut kv = self.reader_kv.clone();
        let _guard = self.gate.lock().unwrap_or_else(|e| e.into_inner());
        self.quiet
            .install(|| {
                let tokens = ids.get_ids();
                self.model.read(&mut [Part { tokens, cache: &mut kv }], readout::LAYERS)
            })
            .map_err(|e| ce("read", e))?;
        Ok(kv)
    }

    /// Reads `parts`, which hold `sentences` one behind the other: the state after each and the mean over it.
    fn states(&self, parts: &mut [Part<'_>], sentences: &[Vec<u32>]) -> Result<Vec<Vec<f32>>, EmbedError> {
        let _guard = self.gate.lock().unwrap_or_else(|e| e.into_inner());
        let read = || {
            let states = self.model.read(parts, readout::LAYERS)?.squeeze(0)?;
            let mut at = 0;
            let row = |ids: &Vec<u32>| {
                let own = states.narrow(0, at, ids.len())?;
                at += ids.len();
                Tensor::cat(&[own.get(ids.len() - 1)?, own.mean(0)?], 0)?.to_vec1()
            };
            sentences.iter().map(row).collect::<candle_core::Result<Vec<_>>>()
        };
        self.quiet.install(read).map_err(|e| ce("read", e))
    }

    /// How likely it is that each of `older` no longer holds, now that `said` was said. `None` without an adapter.
    fn odds_outdated(&self, said: &str, older: &[&str]) -> Result<Option<Vec<f32>>, EmbedError> {
        let Some(outdated) = &self.outdated else { return Ok(None) };
        let question = |older: &&str| {
            let ids = self.tokenizer.encode(outdated::question(said, older), false);
            ids.map(|ids| ids.get_ids().to_vec()).map_err(|e| ce("pair tokenize", e))
        };
        let ids = older.iter().map(question).collect::<Result<Vec<_>, _>>()?;
        let mut odds = Vec::with_capacity(older.len());
        for pass in passes(&ids) {
            let _guard = self.gate.lock().unwrap_or_else(|e| e.into_inner());
            let parts: Vec<&[u32]> = ids[pass].iter().map(Vec::as_slice).collect();
            let read = || {
                let states = self.model.adapted_states(&parts, outdated.adapter())?.squeeze(0)?;
                let mut end = 0;
                let answer = |ids: &&[u32]| {
                    end += ids.len();
                    outdated.odds(&states.get(end - 1)?)
                };
                parts.iter().map(answer).collect::<candle_core::Result<Vec<_>>>()
            };
            odds.extend(self.quiet.install(read).map_err(|e| ce("read", e))?);
        }
        Ok(Some(odds))
    }

    /// The first action word [`Self::generate_json`] would write, and nothing after it.
    fn first_choice(&self, observation: &str, existing: &[ExistingMemoryView], until: Instant) -> Result<Option<Choice>, EmbedError> {
        let mut tokens = self.prompt(observation, existing)?;
        let prompt = tokens.len();
        let system_kv = self.system_kv()?;
        // Another call is running; it will not be over in time.
        let mut gate = match self.gate.try_lock() {
            Ok(g) => g,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
            Err(TryLockError::WouldBlock) => return Ok(None),
        };
        let mut run = match gate.take() {
            Some(r) if r.tokens.starts_with(&tokens) => r,
            _ => {
                tokens.extend(&self.opening);
                Run {
                    tokens,
                    prompt,
                    read: 0,
                    kv: system_kv.clone(),
                }
            }
        };
        let mut step = Duration::ZERO;
        loop {
            let started = Instant::now();
            if started + step > until {
                *gate = Some(run);
                return Ok(None);
            }
            let next = (run.read + STEP_TOKENS).min(run.tokens.len());
            let part = &run.tokens[run.read..next];
            if next < run.tokens.len() {
                self.quiet
                    .install(|| self.model.state(part, &mut run.kv))
                    .map_err(|e| ce("prefill", e))?;
            } else {
                let logits = self
                    .quiet
                    .install(|| self.model.forward(part, &mut run.kv))
                    .map_err(|e| ce("decode", e))?;
                run.tokens.push(QwenGguf::argmax(&logits).map_err(|e| ce("argmax", e))?);
                let answer = &run.tokens[run.prompt..];
                let text = self.tokenizer.decode(answer, true).map_err(|e| ce("decode text", e))?;
                let over = run.tokens.last().is_some_and(|t| self.stop_ids.contains(t)) || answer.len() > self.max_new_tokens;
                if let Some(c) = choice_in(&text) {
                    return Ok(Some(c));
                }
                if over {
                    return Err(ce("answer", "names no action"));
                }
            }
            run.read = next;
            step = step.max(started.elapsed());
        }
    }
}

/// How to read `texts` in passes of at most [`PASS_TOKENS`], or of one longer text.
fn passes(texts: &[Vec<u32>]) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = vec![];
    let mut tokens = 0;
    for (i, ids) in texts.iter().enumerate() {
        tokens += ids.len();
        match out.last_mut().filter(|_| tokens <= PASS_TOKENS) {
            Some(pass) => pass.end = i + 1,
            None => {
                out.push(i..i + 1);
                tokens = ids.len();
            }
        }
    }
    out
}

/// The state of the first `layers` layers after `text`, for prompts that always start the same.
fn prefix(model: &QwenGguf, tokenizer: &Tokenizer, pool: &rayon::ThreadPool, text: &str, layers: usize) -> Result<KvCache, EmbedError> {
    let ids = tokenizer.encode(text, false).map_err(|e| ce("system tokenize", e))?;
    let mut kv = model.new_cache();
    let tokens = ids.get_ids();
    pool.install(|| model.read(&mut [Part { tokens, cache: &mut kv }], layers))
        .map_err(|e| ce("system prefill", e))?;
    Ok(kv)
}

/// The choice that the beginning of an answer already settles.
fn choice_in(answer: &str) -> Option<Choice> {
    let (_, actions) = answer.split_once('[')?;
    if actions.trim_start().starts_with(']') {
        return Some(Choice::Nothing);
    }
    let (_, word) = actions.split_once(r#""action":""#)?;
    let mut fits = CHOICES.iter().filter(|(name, _)| match word.split_once('"') {
        Some((whole, _)) => *name == whole,
        None => !word.is_empty() && name.starts_with(word),
    });
    fits.next().filter(|_| fits.next().is_none()).map(|c| c.1)
}

impl MemoryCurator for LocalSlmCurator {
    fn ready(&self) -> bool {
        true
    }

    fn state(&self) -> &'static str {
        "ready"
    }

    fn repeats_itself(&self) -> bool {
        true
    }

    fn reconcile(&self, observation: &str, existing: &[ExistingMemoryView]) -> Result<Vec<CuratorAction>, String> {
        let (raw, _, _) = self.generate_json(observation, existing).map_err(|e| e.to_string())?;
        parse_actions(&raw)
    }

    fn read(&self, said: &[Said<'_>]) -> Result<Option<Vec<Reading>>, String> {
        let Some(readout) = &self.readout else { return Ok(None) };
        let read = || -> Result<Vec<Reading>, EmbedError> {
            let states = self.sentence_states(said)?;
            let mut readings: Vec<Reading> = states.iter().map(|s| readout.sentence(s)).collect();
            // Whose words they are only matters for what may end up in a memory: up to the last sentence that is
            // kept, which the one after it helps to judge.
            let Some(last) = readings.iter().rposition(|r| r.keep) else {
                return Ok(readings);
            };
            let heard = &said[..said.len().min(last + 2)];
            let mut rest = readings.iter_mut();
            for stretch in heard.chunk_by(|a, b| a.speaker == b.speaker) {
                let texts: Vec<&str> = stretch.iter().map(|s| s.text).collect();
                for (state, reading) in self.stretch_states(stretch[0].speaker, &texts)?.iter().zip(&mut rest) {
                    reading.quoted = readout.quoted(state);
                }
            }
            Ok(readings)
        };
        read().map(Some).map_err(|e| e.to_string())
    }

    fn outdated(&self, said: &str, older: &[&str]) -> Result<Option<Vec<f32>>, String> {
        self.odds_outdated(said, older).map_err(|e| e.to_string())
    }

    fn choose(&self, observation: &str, existing: &[ExistingMemoryView], until: Instant) -> Result<Option<Choice>, String> {
        self.first_choice(observation, existing, until).map_err(|e| e.to_string())
    }
}

/// Lifecycle wrapper around [`LocalSlmCurator`] with lazy loading and idle unloading, mirroring
/// [`crate::managed::ManagedEmbedder`].
///
/// - When `unload_after > 0` (default 15 minutes): validates model files at startup without
///   allocating weights (`state() == "unloaded"`), loads single-flight on first `reconcile()`,
///   and releases weights back to the OS once idle with zero in-flight calls.
/// - When `unload_after == 0`: eagerly loads weights at startup and keeps them permanently warm.
pub struct ManagedCurator {
    model: IdleModel<dyn MemoryCurator>,
}

impl ManagedCurator {
    /// Validates the GGUF curator directory on disk and configures lazy/idle-unload lifecycle.
    /// When `unload_after` is zero, loads the model eagerly at startup and never auto-unloads.
    /// The threads that work in the background call `yields` first: a server lowers their priority there.
    pub fn open(dir: PathBuf, max_new_tokens: usize, threads: usize, yields: fn(), unload_after: Duration) -> Result<Self, EmbedError> {
        let _ = find_gguf(&dir)?;
        let tok = dir.join("tokenizer.json");
        if !tok.is_file() {
            return Err(ce("tokenizer.json", format!("missing {}", tok.display())));
        }
        Self::open_with_loader(unload_after, move || {
            let loaded = LocalSlmCurator::load_with(&dir, max_new_tokens, threads, yields)?;
            Ok(Arc::new(loaded) as Arc<dyn MemoryCurator>)
        })
    }

    /// Constructs a [`ManagedCurator`] backed by a custom loader closure (used by [`Self::open`]
    /// and deterministic lifecycle unit tests).
    pub fn open_with_loader<F>(unload_after: Duration, loader: F) -> Result<Self, EmbedError>
    where
        F: Fn() -> Result<Arc<dyn MemoryCurator>, EmbedError> + Send + Sync + 'static,
    {
        Ok(Self {
            model: IdleModel::new(unload_after, loader)?,
        })
    }

    /// Configured idle timeout (`Duration::ZERO` means stay permanently loaded).
    pub fn unload_after(&self) -> Duration {
        self.model.unload_after()
    }

    /// Whether the curator weights are currently resident in memory.
    pub fn is_loaded(&self) -> bool {
        self.model.is_loaded()
    }

    /// Number of times the model has been loaded (initial load + reloads after idle unload).
    pub fn loads(&self) -> u64 {
        self.model.loads()
    }

    /// Number of times the model has been unloaded due to idleness.
    pub fn unloads(&self) -> u64 {
        self.model.unloads()
    }

    /// Unloads resident weights when no call is in flight and at least `idle` has elapsed since
    /// the last call completed. Returns `true` if weights were dropped.
    pub fn unload_if_idle_for(&self, idle: Duration) -> bool {
        self.model.unload_if_idle_for(idle)
    }
}

impl MemoryCurator for ManagedCurator {
    fn ready(&self) -> bool {
        true
    }

    fn state(&self) -> &'static str {
        self.model.residency()
    }

    fn unload_if_idle(&self) -> bool {
        self.model.unload_if_idle()
    }

    /// The model does. Loading it can fail for a while.
    fn repeats_itself(&self) -> bool {
        self.model.residency() == "ready"
    }

    fn reconcile(&self, observation: &str, existing: &[ExistingMemoryView]) -> Result<Vec<CuratorAction>, String> {
        self.model.acquire().map_err(|e| e.to_string())?.reconcile(observation, existing)
    }

    fn read(&self, said: &[Said<'_>]) -> Result<Option<Vec<Reading>>, String> {
        self.model.acquire().map_err(|e| e.to_string())?.read(said)
    }

    fn outdated(&self, said: &str, older: &[&str]) -> Result<Option<Vec<f32>>, String> {
        self.model.acquire().map_err(|e| e.to_string())?.outdated(said, older)
    }

    fn warm(&self) {
        // A failed load is reported by the call that needs the model.
        let _ = self.model.acquire();
    }

    fn choose(&self, observation: &str, existing: &[ExistingMemoryView], until: Instant) -> Result<Option<Choice>, String> {
        self.model
            .acquire()
            .map_err(|e| e.to_string())?
            .choose(observation, existing, until)
    }
}

/// Returns true as soon as `s` contains a balanced top-level `{ ... }` JSON object.
fn json_object_complete(s: &str) -> bool {
    let bytes = s.as_bytes();
    let Some(start) = bytes.iter().position(|&b| b == b'{') else {
        return false;
    };
    let mut depth = 0usize;
    let mut in_str = false;
    let mut esc = false;
    for &b in &bytes[start..] {
        if in_str {
            if esc {
                esc = false;
            } else if b == b'\\' {
                esc = true;
            } else if b == b'"' {
                in_str = false;
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'{' => depth += 1,
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Barrier;

    #[test]
    fn detects_complete_json_objects_with_braces_in_strings() {
        assert!(!json_object_complete(r#"{"actions":[{"text":"hi"#));
        assert!(!json_object_complete(r#"{"actions":[{"text":"}"#));
        assert!(json_object_complete(r#"{"actions":[]}"#));
        assert!(json_object_complete(r#"{"actions":[{"text":"a } b"}]}"#));
    }

    #[test]
    fn a_choice_is_settled_by_the_first_action_word() {
        assert_eq!(choice_in(r#"{"actions":["#), None);
        assert_eq!(choice_in(r#"{"actions":[]"#), Some(Choice::Nothing));
        assert_eq!(choice_in(r#"{"actions":[{"action":""#), None);
        assert_eq!(choice_in(r#"{"actions":[{"action":"up"#), None, "two words start like this");
        assert_eq!(choice_in(r#"{"actions":[{"action":"ups"#), Some(Choice::UpsertProcedure));
        assert_eq!(
            choice_in(r#"{"actions":[{"action":"supersede","target_ref"#),
            Some(Choice::Supersede)
        );
        assert_eq!(choice_in(r#"{"actions":[{"action":"additional""#), None);
    }

    struct StubCurator {
        drops: Arc<AtomicUsize>,
        calls: Arc<AtomicUsize>,
        enter: Option<Arc<Barrier>>,
        release: Option<Arc<Barrier>>,
    }

    impl Drop for StubCurator {
        fn drop(&mut self) {
            self.drops.fetch_add(1, Ordering::SeqCst);
        }
    }

    impl MemoryCurator for StubCurator {
        fn reconcile(&self, _observation: &str, _existing: &[ExistingMemoryView]) -> Result<Vec<CuratorAction>, String> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if let Some(b) = &self.enter {
                b.wait();
            }
            if let Some(b) = &self.release {
                b.wait();
            }
            Ok(Vec::new())
        }
    }

    #[test]
    fn managed_curator_lazy_loads_unloads_when_idle_and_reloads_on_demand() {
        let drops = Arc::new(AtomicUsize::new(0));
        let calls = Arc::new(AtomicUsize::new(0));
        let (d, c) = (drops.clone(), calls.clone());
        let managed = ManagedCurator::open_with_loader(Duration::from_millis(30), move || {
            Ok(Arc::new(StubCurator {
                drops: d.clone(),
                calls: c.clone(),
                enter: None,
                release: None,
            }) as Arc<dyn MemoryCurator>)
        })
        .unwrap();

        // Starts unloaded (zero weights in RAM) yet reports ready() == true so callers wake it.
        assert!(managed.ready());
        assert!(!managed.is_loaded());
        assert_eq!(managed.state(), "unloaded");
        assert_eq!(managed.loads(), 0);

        // First reconcile lazily loads and runs.
        assert_eq!(managed.reconcile("obs 1", &[]).unwrap(), Vec::new());
        assert!(managed.is_loaded());
        assert_eq!(managed.state(), "ready");
        assert_eq!(managed.loads(), 1);
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // Before idle timeout expires, stays loaded.
        assert!(!managed.unload_if_idle_for(Duration::from_secs(60)));
        assert!(managed.is_loaded());
        assert_eq!(drops.load(Ordering::SeqCst), 0);

        // After idle timeout, unloads and actually drops the underlying instance.
        std::thread::sleep(Duration::from_millis(45));
        assert!(managed.unload_if_idle());
        assert!(!managed.is_loaded());
        assert_eq!(managed.state(), "unloaded");
        assert_eq!(managed.unloads(), 1);
        assert_eq!(drops.load(Ordering::SeqCst), 1);

        // Next reconcile seamlessly reloads on demand.
        assert_eq!(managed.reconcile("obs 2", &[]).unwrap(), Vec::new());
        assert!(managed.is_loaded());
        assert_eq!(managed.state(), "ready");
        assert_eq!(managed.loads(), 2);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn managed_curator_zero_timeout_loads_eagerly_and_never_unloads() {
        let drops = Arc::new(AtomicUsize::new(0));
        let calls = Arc::new(AtomicUsize::new(0));
        let (d, c) = (drops.clone(), calls.clone());
        let managed = ManagedCurator::open_with_loader(Duration::ZERO, move || {
            Ok(Arc::new(StubCurator {
                drops: d.clone(),
                calls: c.clone(),
                enter: None,
                release: None,
            }) as Arc<dyn MemoryCurator>)
        })
        .unwrap();

        assert!(managed.is_loaded());
        assert_eq!(managed.state(), "ready");
        assert_eq!(managed.loads(), 1);
        assert!(!managed.unload_if_idle());
        assert!(managed.is_loaded());
        assert_eq!(drops.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn managed_curator_never_unloads_while_reconcile_is_in_flight() {
        let drops = Arc::new(AtomicUsize::new(0));
        let calls = Arc::new(AtomicUsize::new(0));
        let enter = Arc::new(Barrier::new(2));
        let release = Arc::new(Barrier::new(2));
        let (d, c, e, r) = (drops.clone(), calls.clone(), enter.clone(), release.clone());
        let managed = Arc::new(
            ManagedCurator::open_with_loader(Duration::from_millis(10), move || {
                Ok(Arc::new(StubCurator {
                    drops: d.clone(),
                    calls: c.clone(),
                    enter: Some(e.clone()),
                    release: Some(r.clone()),
                }) as Arc<dyn MemoryCurator>)
            })
            .unwrap(),
        );

        let m_bg = managed.clone();
        let handle = std::thread::spawn(move || m_bg.reconcile("slow obs", &[]).unwrap());
        enter.wait();
        std::thread::sleep(Duration::from_millis(25));
        // Even though elapsed > timeout, reconcile is still in flight so unload MUST refuse.
        assert!(!managed.unload_if_idle());
        assert!(managed.is_loaded());
        assert_eq!(drops.load(Ordering::SeqCst), 0);

        release.wait();
        handle.join().unwrap();

        std::thread::sleep(Duration::from_millis(25));
        assert!(managed.unload_if_idle());
        assert!(!managed.is_loaded());
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn managed_curator_open_validates_missing_files_before_lazy_start() {
        let err = ManagedCurator::open(PathBuf::from("/nonexistent-curator-dir"), 128, 2, || (), DEFAULT_UNLOAD_AFTER)
            .err()
            .expect("missing directory must fail fast");
        assert!(err.0.contains("no GGUF model file"), "{err}");
    }
}
