//! Reports (evaluation §7): machine-readable JSON and a short Markdown summary.

use serde_json::{json, Value};

use crate::metrics::{aggregate, Metric};
use crate::runner::{ModeResult, Status};

/// The result of one trace file.
#[derive(Debug, Clone)]
pub struct FileResult {
    pub suite: String,
    pub file: String,
    pub phase: String,
    pub layer: String,
    pub schema_errors: Vec<String>,
    pub modes: Vec<ModeResult>,
}

/// Counts of step outcomes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub pass: u64,
    pub fail: u64,
    pub unsupported: u64,
    pub skipped: u64,
}

impl Counts {
    pub fn add(&mut self, s: Status) {
        match s {
            Status::Pass => self.pass += 1,
            Status::Fail => self.fail += 1,
            Status::Unsupported => self.unsupported += 1,
            Status::Skipped => self.skipped += 1,
        }
    }

    pub fn merge(&mut self, o: Counts) {
        self.pass += o.pass;
        self.fail += o.fail;
        self.unsupported += o.unsupported;
        self.skipped += o.skipped;
    }

    fn to_json(self) -> Value {
        json!({"pass": self.pass, "fail": self.fail, "unsupported": self.unsupported, "skipped": self.skipped})
    }
}

impl FileResult {
    pub fn counts(&self) -> Counts {
        let mut c = Counts::default();
        for m in &self.modes {
            for s in &m.steps {
                c.add(s.status);
            }
        }
        c
    }

    pub fn metrics(&self) -> Vec<Metric> {
        aggregate(&self.modes.iter().flat_map(|m| m.metrics.clone()).collect::<Vec<_>>())
    }
}

/// A whole run.
#[derive(Debug, Clone)]
pub struct Report {
    pub backend: String,
    pub suite_filter: String,
    pub files: Vec<FileResult>,
}

impl Report {
    /// Counts per suite (S1, S2, ...), in suite order.
    pub fn by_suite(&self) -> Vec<(String, Counts)> {
        let mut out: Vec<(String, Counts)> = Vec::new();
        for f in &self.files {
            match out.iter_mut().find(|(s, _)| *s == f.suite) {
                Some((_, c)) => c.merge(f.counts()),
                None => out.push((f.suite.clone(), f.counts())),
            }
        }
        out.sort_by_key(|(s, _)| s.trim_start_matches('S').parse::<u32>().unwrap_or(99));
        out
    }

    pub fn totals(&self) -> Counts {
        let mut c = Counts::default();
        for f in &self.files {
            c.merge(f.counts());
        }
        c
    }

    pub fn to_json(&self) -> Value {
        let files: Vec<Value> = self
            .files
            .iter()
            .map(|f| {
                json!({
                    "suite": f.suite, "file": f.file, "phase": f.phase, "layer": f.layer,
                    "schema_errors": f.schema_errors, "counts": f.counts().to_json(),
                    "metrics": f.metrics().iter().map(Metric::to_json).collect::<Vec<_>>(),
                    "modes": f.modes.iter().map(|m| json!({
                        "mode": m.mode,
                        "steps": m.steps.iter().map(|s| json!({
                            "line": s.line, "id": s.id, "t": s.t, "op": s.op,
                            "status": s.status.word(), "reason": s.reason,
                        })).collect::<Vec<_>>(),
                    })).collect::<Vec<_>>(),
                })
            })
            .collect();
        json!({
            "report": "agent-memory-bench/1",
            "backend": self.backend,
            "suite": self.suite_filter,
            "suites": self.by_suite().into_iter().map(|(s, c)| json!({"suite": s, "counts": c.to_json()})).collect::<Vec<_>>(),
            "totals": self.totals().to_json(),
            "files": files,
        })
    }

    /// The Markdown summary: counts per suite and file, gated metrics, failing steps.
    pub fn to_markdown(&self) -> String {
        let mut s = format!(
            "# agent-memory-bench: suite {} on the {} backend\n\n",
            self.suite_filter, self.backend
        );
        s.push_str("Steps are counted once per mode; `unsupported` means an operation this engine milestone does not build yet (not a failure); `skipped` steps belong to a later phase.\n\n");
        s.push_str("| Suite | Pass | Fail | Unsupported | Skipped |\n| --- | ---: | ---: | ---: | ---: |\n");
        for (suite, c) in self.by_suite() {
            s.push_str(&format!(
                "| {suite} | {} | {} | {} | {} |\n",
                c.pass, c.fail, c.unsupported, c.skipped
            ));
        }
        let t = self.totals();
        s.push_str(&format!(
            "| **All** | **{}** | **{}** | **{}** | **{}** |\n\n",
            t.pass, t.fail, t.unsupported, t.skipped
        ));
        s.push_str("| File | Modes | Pass | Fail | Unsupported | Skipped | Schema |\n| --- | --- | ---: | ---: | ---: | ---: | --- |\n");
        for f in &self.files {
            let c = f.counts();
            let modes: Vec<&str> = f.modes.iter().map(|m| m.mode.as_str()).collect();
            let schema = if f.schema_errors.is_empty() {
                "valid".to_string()
            } else {
                format!("{} errors", f.schema_errors.len())
            };
            s.push_str(&format!(
                "| {} | {} | {} | {} | {} | {} | {schema} |\n",
                f.file,
                modes.join(", "),
                c.pass,
                c.fail,
                c.unsupported,
                c.skipped
            ));
        }
        s.push_str("\n## Metrics (evaluation §3)\n\n| File | Metric | Value | Baseline | Delta | Gate | Verdict |\n| --- | --- | ---: | --- | --- | --- | --- |\n");
        for f in &self.files {
            for m in f.metrics().iter().filter(|m| m.value.is_some()) {
                let gate = m.gate.map(|(op, g)| format!("{op} {g}")).unwrap_or_else(|| "-".into());
                s.push_str(&format!(
                    "| {} | {} | {:.3} | - | - | {gate} | {} |\n",
                    f.file,
                    m.name,
                    m.value.unwrap_or(0.0),
                    m.verdict()
                ));
            }
        }
        s.push_str("\nMetrics without data (every step that feeds them is unsupported or skipped) are omitted.\n");
        let fails: Vec<String> = self
            .files
            .iter()
            .flat_map(|f| {
                f.modes.iter().flat_map(move |m| {
                    m.steps.iter().filter(|s| s.status == Status::Fail).map(move |st| {
                        format!(
                            "- {}:{} [{}] {} {}: {}",
                            f.file,
                            st.line,
                            m.mode,
                            st.op,
                            st.id.as_deref().unwrap_or(""),
                            st.reason.as_deref().unwrap_or("")
                        )
                    })
                })
            })
            .collect();
        s.push_str(&format!("\n## Failing steps ({})\n\n", fails.len()));
        for l in fails {
            s.push_str(&l);
            s.push('\n');
        }
        s
    }
}
