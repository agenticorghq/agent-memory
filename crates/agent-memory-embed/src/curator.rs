//! Local pure-Rust CPU [`MemoryCurator`] powered by a fine-tuned quantized Qwen2.5 GGUF SLM.
//!
//! Runs strictly off-path in background consolidation or explicit `reconcile_observation`, using
//! a dedicated bounded rayon thread pool (`am-curator-*`) and a pre-computed system-prompt KV
//! prefix cache so live `Remember`, `Capture`, and `Recall` experience `0.0 ms` overhead.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use agent_memory_core::ports::{CuratorAction, EmbedError, ExistingMemoryView, MemoryCurator};
use agent_memory_core::write::curator_protocol::{format_user_prompt, parse_actions, SYSTEM_PROMPT};
use tokenizers::Tokenizer;

use crate::qwen_gguf::{KvCache, QwenGguf};

/// Environment variable pointing at a local quantized Curator GGUF model directory.
pub const CURATOR_DIR_ENV: &str = "AGENT_MEMORY_CURATOR_DIR";

/// Default maximum new JSON tokens generated per curation call.
pub const DEFAULT_MAX_NEW_TOKENS: usize = 192;

/// Default maximum total context sequence length (system prefix + existing + observation + output).
pub const DEFAULT_MAX_SEQ: usize = 1536;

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

/// Pure-Rust CPU local SLM implementing [`MemoryCurator`] with system-prompt KV prefix caching.
pub struct LocalSlmCurator {
    model: QwenGguf,
    tokenizer: Tokenizer,
    system_kv: KvCache,
    stop_ids: Vec<u32>,
    max_new_tokens: usize,
    pool: rayon::ThreadPool,
    gate: Mutex<()>,
}

impl LocalSlmCurator {
    /// Loads a quantized Qwen2.5 Curator directory (`model.gguf` + `tokenizer.json`) onto CPU and
    /// pre-computes the shared system-prompt KV cache once.
    pub fn load(dir: &Path, max_new_tokens: usize, threads: usize) -> Result<Self, EmbedError> {
        let gguf = find_gguf(dir)?;
        let tokenizer = Tokenizer::from_file(dir.join("tokenizer.json")).map_err(|e| ce("tokenizer.json", e))?;
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads.clamp(1, 8))
            .thread_name(|i| format!("am-curator-{i}"))
            .build()
            .map_err(|e| ce("thread pool", e))?;
        let model = QwenGguf::load(&gguf, DEFAULT_MAX_SEQ).map_err(|e| ce("gguf load", e))?;

        let mut stop_ids = model.config().eos_token_ids.clone();
        for tok in ["<|im_end|>", "<|endoftext|>"] {
            if let Some(id) = tokenizer.token_to_id(tok) {
                if !stop_ids.contains(&id) {
                    stop_ids.push(id);
                }
            }
        }

        // Pre-compute the constant ChatML system prefix KV cache once so every curation call
        // skips prefilling the system instructions (~40-50% prefill speedup for ~4 MB RAM).
        let sys_prompt = format!("<|im_start|>system\n{SYSTEM_PROMPT}<|im_end|>\n<|im_start|>user\n");
        let sys_ids = tokenizer
            .encode(sys_prompt, false)
            .map_err(|e| ce("system tokenize", e))?
            .get_ids()
            .to_vec();
        let mut system_kv = model.new_cache();
        pool.install(|| model.forward(&sys_ids, &mut system_kv))
            .map_err(|e| ce("system prefill", e))?;

        Ok(Self {
            model,
            tokenizer,
            system_kv,
            stop_ids,
            max_new_tokens: max_new_tokens.clamp(16, 512),
            pool,
            gate: Mutex::new(()),
        })
    }

    /// Runs greedy deterministic JSON generation for `(observation, existing)` on CPU.
    /// Returns `(raw_json, prompt_tokens, generated_tokens)`.
    pub fn generate_json(&self, observation: &str, existing: &[ExistingMemoryView]) -> Result<(String, usize, usize), EmbedError> {
        let user = format_user_prompt(observation, existing);
        let suffix = format!("{user}<|im_end|>\n<|im_start|>assistant\n");
        let mut user_ids = self
            .tokenizer
            .encode(suffix, false)
            .map_err(|e| ce("user tokenize", e))?
            .get_ids()
            .to_vec();

        // Guard sequence budget cleanly: truncate long user inputs if needed while preserving EOS/turn tail.
        let sys_len = self.system_kv.seq_len();
        let max_user = DEFAULT_MAX_SEQ.saturating_sub(sys_len + self.max_new_tokens + 8);
        if user_ids.len() > max_user && max_user > 32 {
            let tail_keep = 24;
            let head_keep = max_user - tail_keep;
            let mut trimmed = Vec::with_capacity(max_user);
            trimmed.extend_from_slice(&user_ids[..head_keep]);
            trimmed.extend_from_slice(&user_ids[user_ids.len() - tail_keep..]);
            user_ids = trimmed;
        }
        let prompt_tokens = user_ids.len();

        let _guard = self.gate.lock().unwrap_or_else(|e| e.into_inner());
        let generated = self.pool.install(|| -> Result<Vec<u32>, EmbedError> {
            let mut kv = self.system_kv.clone();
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
}

impl MemoryCurator for LocalSlmCurator {
    fn ready(&self) -> bool {
        true
    }

    fn reconcile(&self, observation: &str, existing: &[ExistingMemoryView]) -> Result<Vec<CuratorAction>, String> {
        let (raw, _, _) = self.generate_json(observation, existing).map_err(|e| e.to_string())?;
        parse_actions(&raw)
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

    #[test]
    fn detects_complete_json_objects_with_braces_in_strings() {
        assert!(!json_object_complete(r#"{"actions":[{"text":"hi"#));
        assert!(!json_object_complete(r#"{"actions":[{"text":"}"#));
        assert!(json_object_complete(r#"{"actions":[]}"#));
        assert!(json_object_complete(r#"{"actions":[{"text":"a } b"}]}"#));
    }
}
