//! Deterministic persona evaluation. The engine receives authored inputs and ordinary credentials.
//! Only the independent join and scorer see the expected results.
mod archive;
mod audit;
mod authored;
mod cases;
mod continuity;
mod replay;
mod report;
mod score;
mod types;

pub use types::{Mode, Split};

use crate::RunOptions;
use serde_json::Value;

#[derive(Debug)]
pub struct Config {
    pub seed: u64,
    pub sizes: Vec<usize>,
    pub personas: usize,
    pub iterations: usize,
    pub mode: Mode,
    pub split: Split,
}

/// A successful invocation can measure product failures. Inspect `passed` before using it as a gate.
pub fn run(options: &RunOptions, config: &Config) -> Result<Value, String> {
    report::run(options, config)
}
