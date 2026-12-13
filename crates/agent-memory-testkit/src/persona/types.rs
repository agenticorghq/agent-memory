//! The replay boundary deliberately excludes annotations. Labels never enter requests.
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Split {
    Fit,
    Confirm,
    Heldout,
    Audit,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Immediate,
    Settled,
    Reopened,
}
#[derive(Clone, Debug, PartialEq)]
pub struct History {
    /// Number of leading background writes to settle before the authored turn sequence.
    pub preload: usize,
    pub steps: Vec<Step>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub at_ms: i64,
    pub session: String,
    /// Unique source label for a write, or the case ID for a probe.
    pub id: String,
    pub method: &'static str,
    pub input: Value,
    pub probe: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Answerable,
    Absent,
    Ambiguous,
    Conflict,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Gold {
    pub id: String,
    pub category: &'static str,
    pub kind: Kind,
    pub groups: Vec<Vec<String>>,
    pub snippet_groups: Vec<Vec<String>>,
    pub forbidden: Vec<String>,
    pub required_rules: Vec<String>,
    pub required_text: Vec<String>,
    pub forbidden_text: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum Execution {
    #[default]
    Completed,
    Error(String),
    Blocked(String),
    Unsupported(String),
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Observation {
    pub id: String,
    pub execution: Execution,
    pub ranked: Vec<String>,
    pub snippets: Vec<String>,
    pub rules: Vec<String>,
    /// Text of each response surface, excluding the request and metadata.
    pub surfaces: Vec<(String, String)>,
    pub answer_status: Option<String>,
    pub diagnostics: Vec<String>,
    pub tokens: Option<u64>,
    pub elapsed_us: u64,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ranking {
    pub recall: f64,
    pub precision: f64,
    pub f1: f64,
    pub mrr: f64,
    pub ndcg: f64,
    pub complete: bool,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Score {
    pub primary: Option<Ranking>,
    pub snippets: Option<Ranking>,
    pub injection: Option<bool>,
    pub forbidden_hits: Vec<String>,
    pub missing_rules: Vec<String>,
    pub violations: Vec<String>,
}
