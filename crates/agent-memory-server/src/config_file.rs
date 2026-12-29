//! The configuration file of architecture §12 (follow-up F2): `$AGENT_MEMORY_CONFIG`, else
//! `<config dir>/config.toml` (`$XDG_CONFIG_HOME/agent-memory`, macOS `~/Library/Application
//! Support/agent-memory`). Every key is optional; precedence is flag > environment variable > file
//! > default, and the P1a environment variables stay as overrides.
//!
//! No TOML crate is a dependency, so this reads the subset the file uses: `[table]` headers,
//! `key = value` with strings (basic and literal), integers, floats, booleans, arrays (several
//! lines allowed) and inline tables (flattened: `model.salience_weights.feedback`), comments.
//! An unknown key or table is a **warning** (the file may come from a newer version); a value of
//! the wrong type or out of range is an **error** that names the key and the line.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// A parsed value.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Str(String),
    Int(i64),
    Float(f64),
    Bool(bool),
    List(Vec<Value>),
}

#[derive(Clone, Copy)]
enum Kind {
    Str,
    /// One of these words.
    Word(&'static [&'static str]),
    Int(i64, i64),
    Float(f64, f64),
    Bool,
    Strs,
}

/// `(key, kind, applied)`: `applied` says whether this build acts on the key (the others are read
/// and validated, and noted at start when present: the feature they configure is not built yet).
const SCHEMA: &[(&str, Kind, bool)] = &[
    ("server.data_root", Kind::Str, true),
    ("server.backend", Kind::Word(&["sqlite", "postgres"]), true),
    ("server.postgres_url", Kind::Str, false),
    ("server.postgres_layout", Kind::Word(&["schema_per_agent", "shared"]), false),
    ("server.durability", Kind::Word(&["full", "normal"]), true),
    ("server.durability_mode", Kind::Word(&["commit_pool", "stage"]), true),
    ("server.durability_sync", Kind::Word(&["files", "syncfs"]), true),
    ("server.listen", Kind::Strs, true),
    ("server.max_connections", Kind::Int(0, 1 << 24), true),
    ("server.max_connections_per_ip", Kind::Int(0, 1 << 24), true),
    ("server.hello_deadline_s", Kind::Int(1, 3600), true),
    ("server.max_call_deadline_s", Kind::Int(1, 86_400), true),
    // Not in the §12 listing: the minimum time between two `tls rotate` runs (default 24 h).
    ("server.tls_rotate_window_s", Kind::Int(0, 31_536_000), true),
    ("http.enabled", Kind::Bool, false),
    ("http.cors_origins", Kind::Strs, false),
    ("http.openapi", Kind::Bool, false),
    ("http.ui", Kind::Bool, false),
    ("http.public_url", Kind::Str, false),
    ("inspect_http.listen", Kind::Str, true),
    ("inspect_http.tls", Kind::Bool, true),
    ("inspect_http.tls_cert", Kind::Str, true),
    ("inspect_http.tls_key", Kind::Str, true),
    ("inspect_http.allowed_origins", Kind::Strs, true),
    ("inspect_http.max_connections", Kind::Int(1, 16_384), true),
    ("inspect_http.static_dir", Kind::Str, true),
    ("inspect_http.public_url", Kind::Str, true),
    ("mcp_http.listen", Kind::Str, true),
    ("mcp_http.tls", Kind::Bool, true),
    ("mcp_http.tls_cert", Kind::Str, true),
    ("mcp_http.tls_key", Kind::Str, true),
    ("mcp_http.allowed_origins", Kind::Strs, true),
    ("mcp_http.public_url", Kind::Str, true),
    ("mcp_http.oauth_issuer", Kind::Str, true),
    ("mcp_http.max_connections", Kind::Int(1, 16_384), true),
    ("auth.agent_token_minutes", Kind::Int(5, 1440), true),
    ("auth.admin_token_minutes", Kind::Int(1, 1440), true),
    ("auth.enrollment_minutes", Kind::Int(1, 1440), true),
    (
        "client.keystore",
        Kind::Word(&["auto", "secure-enclave", "keychain", "tpm", "file"]),
        false,
    ),
    ("stores.max_open", Kind::Int(1, 1 << 20), true),
    ("stores.readers", Kind::Int(1, 1 << 20), false),
    ("stores.idle_close_minutes", Kind::Int(1, 1 << 20), false),
    ("stores.page_cache_mib", Kind::Int(1, 1 << 20), false),
    ("stores.cache_budget_mib", Kind::Int(1, 1 << 20), false),
    ("embedding.model", Kind::Str, false),
    ("embedding.download", Kind::Word(&["auto", "manual"]), true),
    ("embedding.mirrors", Kind::Strs, true),
    ("embedding.query_threads", Kind::Int(1, 64), true),
    ("embedding.background_threads", Kind::Int(1, 64), true),
    ("embedding.batch", Kind::Int(8, 32), false),
    ("embedding.max_tokens", Kind::Int(1, 8192), false),
    ("embedding.quant", Kind::Word(&["int8", "bf16"]), true),
    ("embedding.unload_after_minutes", Kind::Int(0, 1 << 20), true),
    ("search.code_candidates", Kind::Int(1, 1024), false),
    ("search.frequent_term_docs", Kind::Float(0.0, 1.0), true),
    ("search.frequent_term_window", Kind::Int(1, 1 << 24), true),
    ("search.frequent_term_floor", Kind::Int(0, 1 << 40), true),
    ("recall.deadline_ms", Kind::Int(20, 10_000), true),
    ("recall.fusion_reserve_ms", Kind::Int(0, 10_000), true),
    ("recall.query_embed_max_tokens", Kind::Int(1, 512), true),
    ("recall.embed_first", Kind::Bool, true),
    ("recall.salience_factor", Kind::Bool, true),
    ("recall.source_tag", Kind::Bool, true),
    ("recall.lexical_max_terms", Kind::Int(1, 1024), true),
    ("recall.verifier_model_dir", Kind::Str, true),
    ("recall.deep_verifier_model_dir", Kind::Str, true),
    ("recall.verify_on_read", Kind::Bool, true),
    ("recall.verifier_unload_after_minutes", Kind::Int(0, 1 << 20), true),
    ("recall.verifier_quant", Kind::Word(&["int8", "int16", "bf16"]), true),
    ("recall.verifier_top", Kind::Int(1, 24), true),
    ("recall.verifier_budget_ms", Kind::Int(1, 10_000), true),
    ("recall.second_stage_check", Kind::Bool, true),
    ("recall.second_stage_adapter", Kind::Str, true),
    ("recall.second_stage_budget_ms", Kind::Int(1, 10_000), true),
    ("recall.min_score_ratio", Kind::Float(0.0, 1.0), true),
    ("curator.mode", Kind::Word(&["off", "local", "command"]), true),
    ("curator.model_dir", Kind::Str, true),
    ("curator.command", Kind::Strs, true),
    ("curator.timeout_s", Kind::Int(1, 3600), true),
    ("curator.max_tokens", Kind::Int(16, 512), true),
    ("curator.threads", Kind::Int(1, 16), true),
    ("curator.auto_curate_writes", Kind::Bool, true),
    ("curator.check_saved_facts", Kind::Bool, true),
    ("curator.unload_after_minutes", Kind::Int(0, 1 << 20), true),
    ("curator.rem_interval_minutes", Kind::Int(0, 1 << 20), true),
    ("worker.extractor", Kind::Word(&["none", "command", "curator", "http"]), true),
    ("worker.prompt_profile", Kind::Word(&["agent", "conversation"]), true),
    ("worker.command", Kind::Strs, true),
    ("worker.timeout_s", Kind::Int(1, 86_400), true),
    ("workspace.roots", Kind::Strs, true),
    ("dogfood.log", Kind::Bool, true),
    ("dogfood.text", Kind::Bool, true),
    ("model.decay_base", Kind::Float(0.0, 1e6), false),
    ("model.cold_threshold", Kind::Float(-1e6, 1e6), false),
    ("model.hot_window_hours", Kind::Int(0, 1 << 20), false),
    ("model.reflection_threshold", Kind::Float(0.0, 1e6), true),
    ("model.replay_batch", Kind::Int(0, 200), true),
    ("identity.probation_days", Kind::Int(0, 3650), false),
    ("identity.probation_days_value_purpose", Kind::Int(0, 3650), false),
    ("identity.max_changes_per_day", Kind::Int(0, 1000), false),
    ("identity.self_model_max_tokens", Kind::Int(1, 1 << 20), false),
    ("limits.recall_max_tokens", Kind::Int(1, 1 << 20), false),
    ("limits.rules_always_max_tokens", Kind::Int(1, 1 << 20), true),
    ("limits.notes_max_tokens", Kind::Int(1, 1 << 20), true),
    ("limits.episode_retention_days", Kind::Int(0, 36_500), false),
    ("limits.staging_ttl_hours", Kind::Int(1, 1 << 20), false),
];

/// The weights of `model.salience_weights`, each 0 to 1.
const CHANNELS: &[&str] = &[
    "feedback",
    "outcome",
    "stakes",
    "surprise",
    "tag",
    "goal",
    "repetition",
    "social",
    "novelty",
    "self_report",
];

fn schema(key: &str) -> Option<(Kind, bool)> {
    if let Some(c) = key.strip_prefix("model.salience_weights.") {
        return CHANNELS.contains(&c).then_some((Kind::Float(0.0, 1.0), false));
    }
    SCHEMA
        .iter()
        .find(|(k, _, _)| *k == key)
        .map(|(_, kind, applied)| (*kind, *applied))
}

/// The file's validated values by `table.key`.
#[derive(Debug, Clone, Default)]
pub struct FileConfig {
    pub path: Option<PathBuf>,
    values: BTreeMap<String, (Value, usize)>,
    /// Non-fatal findings: unknown keys, keys this build reads but does not act on.
    pub warnings: Vec<String>,
}

// ---- the TOML subset ---------------------------------------------------------------------------

struct Lexer<'a> {
    b: &'a [u8],
    i: usize,
    line: usize,
}

impl Lexer<'_> {
    fn err<T>(&self, m: impl Into<String>) -> Result<T, String> {
        Err(format!("line {}: {}", self.line, m.into()))
    }

    fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }

    /// Spaces and tabs (and, with `lines`, newlines and comments).
    fn ws(&mut self, lines: bool) {
        while let Some(c) = self.peek() {
            match c {
                b' ' | b'\t' | b'\r' => self.i += 1,
                b'\n' if lines => {
                    self.line += 1;
                    self.i += 1;
                }
                b'#' if lines => {
                    while self.peek().is_some_and(|c| c != b'\n') {
                        self.i += 1;
                    }
                }
                _ => break,
            }
        }
    }

    fn bare(&mut self) -> String {
        let s = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-') {
            self.i += 1;
        }
        String::from_utf8_lossy(&self.b[s..self.i]).into_owned()
    }

    fn string(&mut self) -> Result<String, String> {
        let q = self.b[self.i];
        self.i += 1;
        let mut out = Vec::new();
        loop {
            match self.peek() {
                None | Some(b'\n') => return self.err("a string is not closed"),
                Some(c) if c == q => {
                    self.i += 1;
                    break;
                }
                Some(b'\\') if q == b'"' => {
                    self.i += 1;
                    let e = self.peek().ok_or("unterminated escape")?;
                    self.i += 1;
                    out.push(match e {
                        b'n' => b'\n',
                        b't' => b'\t',
                        b'r' => b'\r',
                        b'"' => b'"',
                        b'\\' => b'\\',
                        _ => return self.err(format!("unknown escape \\{}", e as char)),
                    });
                }
                Some(c) => {
                    out.push(c);
                    self.i += 1;
                }
            }
        }
        String::from_utf8(out).or_else(|_| self.err("a string is not UTF-8"))
    }

    fn value(&mut self) -> Result<Value, String> {
        self.ws(false);
        match self.peek() {
            Some(b'"') | Some(b'\'') => self.string().map(Value::Str),
            Some(b'[') => {
                self.i += 1;
                let mut items = Vec::new();
                loop {
                    self.ws(true);
                    match self.peek() {
                        Some(b']') => {
                            self.i += 1;
                            return Ok(Value::List(items));
                        }
                        None => return self.err("an array is not closed"),
                        _ => {}
                    }
                    items.push(self.value()?);
                    self.ws(true);
                    match self.peek() {
                        Some(b',') => self.i += 1,
                        Some(b']') => {}
                        _ => return self.err("expected , or ] in an array"),
                    }
                }
            }
            Some(_) => {
                let s = self.i;
                while self
                    .peek()
                    .is_some_and(|c| !matches!(c, b',' | b']' | b'}' | b'#' | b'\n' | b' ' | b'\t' | b'\r'))
                {
                    self.i += 1;
                }
                let t = String::from_utf8_lossy(&self.b[s..self.i]).replace('_', "");
                match t.as_str() {
                    "true" => Ok(Value::Bool(true)),
                    "false" => Ok(Value::Bool(false)),
                    "" => self.err("a value is missing"),
                    _ => t
                        .parse::<i64>()
                        .map(Value::Int)
                        .or_else(|_| t.parse::<f64>().map(Value::Float))
                        .or_else(|_| self.err(format!("{t:?} is not a string, number, boolean or array"))),
                }
            }
            None => self.err("a value is missing"),
        }
    }
}

/// `(key, value, line)` of every assignment, tables joined with a dot, inline tables flattened.
fn parse(text: &str) -> Result<Vec<(String, Value, usize)>, String> {
    let mut lx = Lexer {
        b: text.as_bytes(),
        i: 0,
        line: 1,
    };
    let mut table = String::new();
    let mut out = Vec::new();
    loop {
        lx.ws(true);
        let Some(c) = lx.peek() else { break };
        let line = lx.line;
        if c == b'[' {
            lx.i += 1;
            if lx.peek() == Some(b'[') {
                return lx.err("arrays of tables are not used in this file");
            }
            let name = lx.bare();
            if name.is_empty() || lx.peek() != Some(b']') {
                return lx.err("a table header is [name]");
            }
            lx.i += 1;
            table = name;
        } else {
            let key = if c == b'"' { lx.string()? } else { lx.bare() };
            if key.is_empty() {
                return lx.err("expected a key");
            }
            lx.ws(false);
            if lx.peek() != Some(b'=') {
                return lx.err(format!("expected = after {key}"));
            }
            lx.i += 1;
            lx.ws(false);
            let full = if table.is_empty() { key } else { format!("{table}.{key}") };
            if lx.peek() == Some(b'{') {
                lx.i += 1;
                loop {
                    lx.ws(false);
                    match lx.peek() {
                        Some(b'}') => {
                            lx.i += 1;
                            break;
                        }
                        Some(b',') => lx.i += 1,
                        Some(b'\n') | None => return lx.err("an inline table is closed on its line"),
                        _ => {
                            let k = lx.bare();
                            lx.ws(false);
                            if k.is_empty() || lx.peek() != Some(b'=') {
                                return lx.err("an inline table holds key = value pairs");
                            }
                            lx.i += 1;
                            let v = lx.value()?;
                            out.push((format!("{full}.{k}"), v, line));
                        }
                    }
                }
            } else {
                let v = lx.value()?;
                out.push((full, v, line));
            }
        }
        lx.ws(false);
        match lx.peek() {
            None | Some(b'\n') | Some(b'#') => {}
            Some(_) => return lx.err("unexpected text after a value"),
        }
    }
    Ok(out)
}

// ---- validation and access -----------------------------------------------------------------------

fn check(key: &str, kind: Kind, v: &Value) -> Result<(), String> {
    let bad = |want: &str| Err(format!("{key}: expected {want}"));
    match (kind, v) {
        (Kind::Str, Value::Str(_)) | (Kind::Bool, Value::Bool(_)) => Ok(()),
        (Kind::Word(ws), Value::Str(s)) => {
            if ws.contains(&s.as_str()) {
                Ok(())
            } else {
                Err(format!("{key}: {s:?} is not one of {}", ws.join(", ")))
            }
        }
        (Kind::Int(lo, hi), Value::Int(n)) => {
            if (lo..=hi).contains(n) {
                Ok(())
            } else {
                Err(format!("{key}: {n} is outside {lo} to {hi}"))
            }
        }
        (Kind::Float(lo, hi), Value::Float(_) | Value::Int(_)) => {
            let x = match v {
                Value::Float(x) => *x,
                Value::Int(n) => *n as f64,
                _ => 0.0,
            };
            if (lo..=hi).contains(&x) {
                Ok(())
            } else {
                Err(format!("{key}: {x} is outside {lo} to {hi}"))
            }
        }
        (Kind::Strs, Value::List(l)) if l.iter().all(|x| matches!(x, Value::Str(_))) => Ok(()),
        (Kind::Str | Kind::Word(_), _) => bad("a string"),
        (Kind::Int(..), _) => bad("an integer"),
        (Kind::Float(..), _) => bad("a number"),
        (Kind::Bool, _) => bad("true or false"),
        (Kind::Strs, _) => bad("a list of strings"),
    }
}

impl FileConfig {
    /// Parses and validates `text`; `name` is how errors and warnings call the file.
    pub fn from_text(text: &str, name: &str) -> Result<FileConfig, String> {
        let mut cfg = FileConfig::default();
        let mut seen = std::collections::BTreeSet::new();
        for (key, v, line) in parse(text).map_err(|e| format!("{name}: {e}"))? {
            let Some((kind, applied)) = schema(&key) else {
                let why = if key.ends_with("vector_wait_ms") {
                    " (removed: recall degrades at once until the model is ready, AM-ADR-81)"
                } else if key.starts_with("recall.rerank") {
                    " (removed: recall has no cross-encoder any more, AM-ADR-137)"
                } else if key == "recall.graph_waits_for_vector" {
                    " (removed: the graph no longer depends on the vector search, AM-ADR-138)"
                } else {
                    ""
                };
                cfg.warnings.push(format!("{name}:{line}: unknown key {key}{why}, ignored"));
                continue;
            };
            check(&key, kind, &v).map_err(|e| format!("{name}:{line}: {e}"))?;
            if !seen.insert(key.clone()) {
                return Err(format!("{name}:{line}: {key} is set twice"));
            }
            if !applied {
                cfg.warnings.push(format!(
                    "{name}:{line}: {key} is read but not applied yet (the feature it configures is not built)"
                ));
            }
            cfg.values.insert(key, (v, line));
        }
        Ok(cfg)
    }

    /// The default location: `$AGENT_MEMORY_CONFIG`, else `<config dir>/config.toml`.
    pub fn default_path() -> (PathBuf, bool) {
        match std::env::var_os("AGENT_MEMORY_CONFIG").filter(|p| !p.is_empty()) {
            Some(p) => (PathBuf::from(p), true),
            None => (agent_memory_platform::dirs::config_dir().join("config.toml"), false),
        }
    }

    /// Reads the file at `path`; a missing file is an empty configuration unless it was asked for
    /// by name (`must_exist`: `--config`, `$AGENT_MEMORY_CONFIG`).
    pub fn load(path: &Path, must_exist: bool) -> Result<FileConfig, String> {
        match std::fs::read_to_string(path) {
            Ok(t) => {
                let mut c = FileConfig::from_text(&t, &path.display().to_string())?;
                c.path = Some(path.to_path_buf());
                Ok(c)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !must_exist => Ok(FileConfig::default()),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    /// The default file (or the one `explicit` names).
    pub fn load_default(explicit: Option<&Path>) -> Result<FileConfig, String> {
        match explicit {
            Some(p) => FileConfig::load(p, true),
            None => {
                let (p, must) = FileConfig::default_path();
                FileConfig::load(&p, must)
            }
        }
    }

    /// Loads config for `agent-memoryd serve`:
    /// `--config` > `$AGENT_MEMORY_CONFIG` > `<config dir>/config.toml` > `<data_root>/config.toml`.
    /// When both `<config dir>/config.toml` and `<data_root>/config.toml` exist, warns explicitly
    /// which file was loaded and which was ignored.
    pub fn load_for_serve(explicit: Option<&Path>, data_root: &Path) -> Result<FileConfig, String> {
        if let Some(p) = explicit {
            return FileConfig::load(p, true);
        }
        let (default, must) = FileConfig::default_path();
        Self::load_with_fallback(&default, must, &data_root.join("config.toml"))
    }

    pub(crate) fn load_with_fallback(primary: &Path, must_exist: bool, data_root_config: &Path) -> Result<FileConfig, String> {
        if must_exist || primary.is_file() {
            let mut cfg = FileConfig::load(primary, must_exist)?;
            if !must_exist && data_root_config.is_file() && !same_path(primary, data_root_config) {
                cfg.warnings.push(format!(
                    "loaded {}; ignoring {} (pass --config or set AGENT_MEMORY_CONFIG to choose one)",
                    primary.display(),
                    data_root_config.display()
                ));
            }
            return Ok(cfg);
        }
        if data_root_config.is_file() {
            return FileConfig::load(data_root_config, true);
        }
        Ok(FileConfig::default())
    }

    pub fn has(&self, key: &str) -> bool {
        self.values.contains_key(key)
    }

    pub fn str(&self, key: &str) -> Option<&str> {
        match self.values.get(key)?.0 {
            Value::Str(ref s) => Some(s),
            _ => None,
        }
    }

    pub fn int(&self, key: &str) -> Option<i64> {
        match self.values.get(key)?.0 {
            Value::Int(n) => Some(n),
            _ => None,
        }
    }

    pub fn float(&self, key: &str) -> Option<f64> {
        match self.values.get(key)?.0 {
            Value::Float(x) => Some(x),
            Value::Int(n) => Some(n as f64),
            _ => None,
        }
    }

    pub fn bool(&self, key: &str) -> Option<bool> {
        match self.values.get(key)?.0 {
            Value::Bool(b) => Some(b),
            _ => None,
        }
    }

    pub fn strs(&self, key: &str) -> Option<Vec<String>> {
        match &self.values.get(key)?.0 {
            Value::List(l) => Some(
                l.iter()
                    .filter_map(|v| if let Value::Str(s) = v { Some(s.clone()) } else { None })
                    .collect(),
            ),
            _ => None,
        }
    }

    /// A path key such as `recall.verifier_model_dir`, with a leading `~` expanded.
    pub fn path(&self, key: &str) -> Option<PathBuf> {
        let p = self.str(key)?;
        match p.strip_prefix("~/") {
            Some(rest) => std::env::var_os("HOME").map(|h| PathBuf::from(h).join(rest)),
            None => Some(PathBuf::from(p)),
        }
    }

    /// `server.data_root` with a leading `~` expanded.
    pub fn data_root(&self) -> Option<PathBuf> {
        let p = self.str("server.data_root")?;
        match p.strip_prefix("~/") {
            Some(rest) => std::env::var_os("HOME").map(|h| PathBuf::from(h).join(rest)),
            None => Some(PathBuf::from(p)),
        }
    }

    /// Applies `[recall]` and `[limits]` and `[search]` to the engine's settings.
    pub fn apply_engine(&self, e: &mut agent_memory_core::EngineConfig) {
        if let Some(t) = self.float("model.reflection_threshold") {
            e.reflection_threshold = t as f32;
        }
        if let Some(n) = self.int("model.replay_batch") {
            e.replay_batch = n as usize;
        }
        let r = &mut e.recall;
        if let Some(n) = self.int("recall.deadline_ms") {
            r.deadline_ms = n as u64;
        }
        if let Some(n) = self.int("recall.fusion_reserve_ms") {
            r.fusion_reserve_ms = n as u64;
        }
        if let Some(n) = self.int("recall.query_embed_max_tokens") {
            r.query_embed_max_tokens = n as usize;
        }
        if let Some(b) = self.bool("recall.embed_first") {
            r.embed_first = b;
        }
        if let Some(b) = self.bool("recall.salience_factor") {
            r.salience_factor = b;
        }
        if let Some(b) = self.bool("recall.source_tag") {
            r.source_tag = b;
        }
        if let Some(n) = self.int("recall.lexical_max_terms") {
            r.lexical_max_terms = Some(n as usize);
        }
        if let Some(b) = self.bool("recall.verify_on_read") {
            r.verify_on_read = b;
        }
        if let Some(n) = self.int("recall.verifier_top") {
            r.verifier_top = n as usize;
        }
        if let Some(n) = self.int("recall.verifier_budget_ms") {
            r.verifier_budget_ms = n as u64;
        }
        if let Some(b) = self.bool("recall.second_stage_check") {
            r.second_stage_check = b;
        }
        if let Some(n) = self.int("recall.second_stage_budget_ms") {
            r.second_stage_budget_ms = n as u64;
        }
        if let Some(x) = self.float("recall.min_score_ratio") {
            r.min_score_ratio = x;
        }
        if let Some(b) = self.bool("curator.auto_curate_writes") {
            e.auto_curate_writes = b;
        }
        if let Some(b) = self.bool("curator.check_saved_facts") {
            e.check_saved_facts = b;
        }
        if let Some(n) = self.int("limits.rules_always_max_tokens") {
            e.rules_always_max_tokens = n as u32;
        }
        if let Some(n) = self.int("limits.notes_max_tokens") {
            e.notes_max_tokens = n as u32;
        }
        if let Some(x) = self.float("search.frequent_term_docs") {
            e.lexical.frequent_docs = x;
        }
        if let Some(n) = self.int("search.frequent_term_floor") {
            e.lexical.floor = n as u64;
        }
        if let Some(n) = self.int("search.frequent_term_window") {
            e.lexical.window = n as u32;
        }
    }

    /// `[server]` limits onto the connection limits.
    pub fn apply_limits(&self, l: &mut crate::conn::Limits) {
        use std::time::Duration;
        if let Some(n) = self.int("server.max_connections") {
            l.max_connections = n as usize;
        }
        if let Some(n) = self.int("server.max_connections_per_ip") {
            l.max_connections_per_ip = n as usize;
        }
        if let Some(n) = self.int("server.hello_deadline_s") {
            l.hello_deadline = Duration::from_secs(n as u64);
        }
        if let Some(n) = self.int("server.max_call_deadline_s") {
            l.max_call_deadline = Duration::from_secs(n as u64);
        }
    }

    /// The listeners of `server.listen`: `(unix, tls)` in the shape of the serve overrides.
    #[allow(clippy::type_complexity)]
    pub fn listeners(&self) -> Result<Option<(Option<PathBuf>, Option<std::net::SocketAddr>)>, String> {
        let Some(list) = self.strs("server.listen") else { return Ok(None) };
        let (mut unix, mut tls) = (None, None);
        for l in list {
            if let Some(p) = l.strip_prefix("unix:") {
                unix = Some(if p == "default" {
                    crate::layout::default_socket_path()
                } else {
                    PathBuf::from(p)
                });
            } else if let Some(a) = l.strip_prefix("tls://") {
                tls = Some(a.parse().map_err(|_| format!("server.listen: {l:?} is not tls://host:port"))?);
            } else {
                return Err(format!("server.listen: {l:?} is neither unix:<path>|default nor tls://host:port"));
            }
        }
        Ok(Some((unix, tls)))
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    a == b || matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(ca), Ok(cb)) if ca == cb)
}

#[cfg(test)]
#[path = "config_file_tests.rs"]
mod tests;
