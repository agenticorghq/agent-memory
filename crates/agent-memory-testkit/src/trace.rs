//! Trace files: one JSON object per line; the first is `meta` (fixtures/README.md).

use std::path::{Path, PathBuf};

use serde_json::Value;

/// The fixtures directory next to this crate's sources.
pub fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures")
}

/// One trace file.
#[derive(Debug, Clone)]
pub struct Trace {
    pub path: PathBuf,
    pub name: String,
    pub meta: Value,
    /// `(line number, step)` for every line after `meta`.
    pub steps: Vec<(usize, Value)>,
}

impl Trace {
    pub fn suite(&self) -> &str {
        self.meta.get("suite").and_then(Value::as_str).unwrap_or("?")
    }

    pub fn phase(&self) -> &str {
        self.meta.get("phase").and_then(Value::as_str).unwrap_or("P1a")
    }

    pub fn modes(&self) -> Vec<String> {
        self.meta
            .get("modes")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
            .unwrap_or_else(|| vec!["settle".into()])
    }

    pub fn layer(&self) -> &str {
        self.meta.get("layer").and_then(Value::as_str).unwrap_or("engine")
    }

    /// `{"k": 10}` of `meta.metrics` (Recall@K, NDCG@K).
    pub fn k(&self) -> usize {
        self.meta
            .get("metrics")
            .and_then(|m| m.get("k"))
            .and_then(Value::as_u64)
            .unwrap_or(10) as usize
    }
}

/// Parses a trace file.
pub fn load(path: &Path) -> Result<Trace, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut lines = text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty());
    let (_, first) = lines.next().ok_or_else(|| format!("{}: empty trace", path.display()))?;
    let meta: Value = serde_json::from_str(first).map_err(|e| format!("{}:1: {e}", path.display()))?;
    if meta.get("t").and_then(Value::as_str) != Some("meta") {
        return Err(format!("{}:1: the first line is not meta", path.display()));
    }
    let mut steps = Vec::new();
    for (i, line) in lines {
        let v: Value = serde_json::from_str(line).map_err(|e| format!("{}:{}: {e}", path.display(), i + 1))?;
        steps.push((i + 1, v));
    }
    let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(Trace {
        path: path.to_path_buf(),
        name,
        meta,
        steps,
    })
}

/// Every trace of `fixtures/traces`, sorted by file name.
pub fn all(dir: &Path) -> Result<Vec<Trace>, String> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir.join("traces"))
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "jsonl"))
        .collect();
    paths.sort();
    paths.iter().map(|p| load(p)).collect()
}

/// `P0` < `P1a` < `P1b` < `P2` < `P3a` < `P3b` < `P4`.
pub fn phase_rank(p: &str) -> u8 {
    match p {
        "P0" => 0,
        "P1a" => 1,
        "P1b" => 2,
        "P2" => 3,
        "P3a" => 4,
        "P3b" => 5,
        _ => 6,
    }
}
