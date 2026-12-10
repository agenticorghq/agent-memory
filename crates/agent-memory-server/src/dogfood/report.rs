//! The dogfood scoreboard: what the log says about recall (round 37, AM-ADR-120).
//!
//! | Number | Meaning |
//! | --- | --- |
//! | recalls | `recall` calls that answered |
//! | empty | recalls that returned no memory |
//! | helpful | recalls with a returned memory later marked `helpful` (feedback, or reflect's `helped`) |
//! | not relevant | recalls with a returned memory later marked `irrelevant` or `harmful` (or `misled`) |
//! | learned after | recalls followed, within 30 minutes, by a `remember` that covers at least half of the query's terms: the agent had to find out what memory did not give it |
//! | misses | empty, or learned after |
//! | hit rate | recalls that returned something, were not marked not relevant, and were not missed |
//! | re-asks | person prompts that repeat a prompt of an earlier session (term Jaccard at least 0.5, three shared terms): what memory should have carried |
//! | re-ask recall@k | replay logs only: re-asks whose recall returned the earlier prompt's memory |
//!
//! A mark counts for the latest recall within an hour that returned the marked memory. Every
//! number is computed from the log alone: no model, no network.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;

use serde_json::{json, Value};

use super::line_terms;

const MARK_WINDOW_MS: i64 = 60 * 60 * 1000;
const LEARN_WINDOW_MS: i64 = 30 * 60 * 1000;
/// Two prompts of one session closer than this are the same conversation; without a session id,
/// prompts this far apart count as different sessions.
const SESSION_GAP_MS: i64 = 30 * 60 * 1000;
const REASK_JACCARD: f64 = 0.5;
const REASK_MIN_SHARED: usize = 3;

/// What the report reads.
#[derive(Default, Clone)]
pub struct Options {
    /// Only lines at or after this time (ms).
    pub since: Option<i64>,
    pub agent: Option<String>,
    /// Re-ask examples to list.
    pub examples: usize,
}

#[derive(Default, Clone)]
struct RecallRow {
    at: i64,
    ms: f64,
    empty: bool,
    degraded: bool,
    marked: bool,
    helpful: bool,
    not_relevant: bool,
    learned_after: bool,
}

impl RecallRow {
    fn miss(&self) -> bool {
        self.empty || self.learned_after
    }
    fn hit(&self) -> bool {
        !self.empty && !self.not_relevant && !self.learned_after
    }
}

/// The scoreboard of a set of log lines.
#[derive(Default)]
pub struct Board {
    recalls: Vec<RecallRow>,
    prompts: usize,
    reasks: Vec<(i64, String, String)>,
    /// Re-asks the replay can check, and those whose recall returned the earlier prompt.
    reask_checked: usize,
    reask_found: usize,
    remembers: usize,
    feedback: usize,
    errors: usize,
    skipped: usize,
}

fn day(ms: i64) -> String {
    agent_memory_proto::time::format_day(ms)
}

fn refs(v: &Value, field: &str) -> Vec<String> {
    v.get(field)
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default()
}

fn jaccard(a: &BTreeSet<String>, b: &BTreeSet<String>) -> (f64, usize) {
    let shared = a.intersection(b).count();
    let union = a.len() + b.len() - shared;
    (if union == 0 { 0.0 } else { shared as f64 / union as f64 }, shared)
}

fn cut(s: &str, n: usize) -> String {
    let one_line = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one_line.chars().count() <= n {
        one_line
    } else {
        format!("{}...", one_line.chars().take(n).collect::<String>())
    }
}

/// Parses the log's text (bad lines are counted as skipped) and scores it.
pub fn score(text: &str, o: &Options) -> Board {
    let mut lines: Vec<Value> = Vec::new();
    let mut skipped = 0;
    for l in text.lines().filter(|l| !l.trim().is_empty()) {
        match serde_json::from_str::<Value>(l) {
            Ok(v) if v.get("op").is_some() => lines.push(v),
            _ => skipped += 1,
        }
    }
    let at = |v: &Value| v.get("at").and_then(Value::as_i64).unwrap_or(0);
    lines.retain(|v| o.since.is_none_or(|s| at(v) >= s));
    if let Some(a) = &o.agent {
        lines.retain(|v| v.get("agent").and_then(Value::as_str) == Some(a.as_str()));
    }
    // Stable: lines of one millisecond keep the order they were written in.
    lines.sort_by_key(at);
    let mut b = Board {
        skipped,
        ..Default::default()
    };
    // (agent, ref) -> the latest recall that returned it.
    let mut returned: HashMap<(String, String), usize> = HashMap::new();
    // agent -> recalls (index, query terms) in order, for `learned after`.
    let mut queries: HashMap<String, Vec<(usize, BTreeSet<String>)>> = HashMap::new();
    // Replay: turn -> the recall made for it; and each prompt's memory.
    let mut recall_of_turn: HashMap<i64, Vec<String>> = HashMap::new();
    struct Prompt {
        at: i64,
        session: Option<String>,
        terms: BTreeSet<String>,
        text: String,
        r#ref: Option<String>,
        turn: Option<i64>,
    }
    let mut prompts: Vec<Prompt> = Vec::new();
    for v in &lines {
        let t = at(v);
        let agent = v.get("agent").and_then(Value::as_str).unwrap_or("").to_string();
        let ok = v.get("ok").and_then(Value::as_bool).unwrap_or(true);
        let op = v.get("op").and_then(Value::as_str).unwrap_or("");
        if !ok && op != "prompt" {
            b.errors += 1;
            continue;
        }
        let mark = |b: &mut Board, rs: &[String], good: bool| {
            for r in rs {
                if let Some(&i) = returned.get(&(agent.clone(), r.clone())) {
                    if t - b.recalls[i].at <= MARK_WINDOW_MS {
                        if good {
                            b.recalls[i].helpful = true;
                        } else {
                            b.recalls[i].not_relevant = true;
                        }
                    }
                }
            }
        };
        match op {
            "recall" => {
                let rs = refs(v, "refs");
                let i = b.recalls.len();
                b.recalls.push(RecallRow {
                    at: t,
                    ms: v.get("ms").and_then(Value::as_f64).unwrap_or(0.0),
                    empty: rs.is_empty(),
                    degraded: v.get("degraded").is_some(),
                    marked: v.get("marked").and_then(Value::as_u64).unwrap_or(0) > 0,
                    ..Default::default()
                });
                for r in &rs {
                    returned.insert((agent.clone(), r.clone()), i);
                }
                if let Some(turn) = v.get("turn").and_then(Value::as_i64) {
                    recall_of_turn.insert(turn, rs);
                }
                queries.entry(agent.clone()).or_default().push((i, line_terms(v, "query")));
            }
            "feedback" => {
                b.feedback += 1;
                let verdict = v.get("verdict").and_then(Value::as_str).unwrap_or("");
                if !verdict.is_empty() {
                    mark(&mut b, &refs(v, "refs"), verdict == "helpful");
                }
            }
            "reflect" => {
                b.feedback += 1;
                mark(&mut b, &refs(v, "helped"), true);
                mark(&mut b, &refs(v, "misled"), false);
                mark(&mut b, &refs(v, "irrelevant"), false);
            }
            "remember" => {
                b.remembers += 1;
                let rt = line_terms(v, "text");
                if let Some(qs) = queries.get(&agent) {
                    // The latest recall within the window whose query this remember answers.
                    for (i, q) in qs.iter().rev() {
                        if t - b.recalls[*i].at > LEARN_WINDOW_MS {
                            break;
                        }
                        let shared = q.intersection(&rt).count();
                        if !q.is_empty() && shared >= 2 && shared * 2 >= q.len() {
                            b.recalls[*i].learned_after = true;
                            break;
                        }
                    }
                }
            }
            "prompt" => {
                prompts.push(Prompt {
                    at: t,
                    session: v.get("session").and_then(Value::as_str).map(str::to_string),
                    terms: line_terms(v, "text"),
                    text: v.get("text").and_then(Value::as_str).unwrap_or("").to_string(),
                    r#ref: v.get("ref").and_then(Value::as_str).map(str::to_string),
                    turn: v.get("turn").and_then(Value::as_i64),
                });
            }
            _ => {}
        }
    }
    b.prompts = prompts.len();
    // Candidates through an inverted index: only earlier prompts sharing a term are compared.
    let mut by_term: HashMap<&str, Vec<usize>> = HashMap::new();
    for (j, p) in prompts.iter().enumerate() {
        let mut shared: BTreeMap<usize, usize> = BTreeMap::new();
        for t in &p.terms {
            for &i in by_term.get(t.as_str()).map_or(&[][..], Vec::as_slice) {
                *shared.entry(i).or_default() += 1;
            }
        }
        for t in &p.terms {
            by_term.entry(t.as_str()).or_default().push(j);
        }
        let linked: Vec<&Prompt> = shared
            .into_iter()
            .filter(|&(_, n)| n >= REASK_MIN_SHARED)
            .map(|(i, _)| &prompts[i])
            .filter(|q| match (&q.session, &p.session) {
                (Some(a), Some(c)) => a != c,
                _ => p.at - q.at > SESSION_GAP_MS,
            })
            .filter(|q| jaccard(&q.terms, &p.terms).0 >= REASK_JACCARD)
            .collect();
        let Some(first) = linked.first() else { continue };
        b.reasks.push((p.at, first.text.clone(), p.text.clone()));
        if let Some(got) = p.turn.and_then(|t| recall_of_turn.get(&t)) {
            let wanted: Vec<&String> = linked.iter().filter_map(|q| q.r#ref.as_ref()).collect();
            if !wanted.is_empty() {
                b.reask_checked += 1;
                if wanted.iter().any(|w| got.contains(w)) {
                    b.reask_found += 1;
                }
            }
        }
    }
    b
}

fn pct(n: usize, d: usize) -> String {
    if d == 0 {
        "-".into()
    } else {
        format!("{:.1} %", 100.0 * n as f64 / d as f64)
    }
}

fn quantile(xs: &[f64], q: f64) -> Option<f64> {
    if xs.is_empty() {
        return None;
    }
    let mut v = xs.to_vec();
    v.sort_by(f64::total_cmp);
    // Nearest rank: the smallest value with at least q of the values at or below it.
    let i = ((v.len() as f64 * q).ceil() as usize).clamp(1, v.len()) - 1;
    Some(v[i])
}

fn ms(x: Option<f64>) -> String {
    x.map_or("-".into(), |v| format!("{v:.1} ms"))
}

impl Board {
    fn count(&self, f: impl Fn(&RecallRow) -> bool) -> usize {
        self.recalls.iter().filter(|r| f(r)).count()
    }

    /// The numbers as JSON (`report --json`).
    pub fn json(&self) -> Value {
        let lat: Vec<f64> = self.recalls.iter().map(|r| r.ms).collect();
        let n = self.recalls.len();
        let rate = |k: usize| if n == 0 { Value::Null } else { json!(k as f64 / n as f64) };
        json!({
            "recalls": n,
            "hits": self.count(RecallRow::hit), "hit_rate": rate(self.count(RecallRow::hit)),
            "empty": self.count(|r| r.empty),
            "helpful": self.count(|r| r.helpful),
            "not_relevant": self.count(|r| r.not_relevant),
            "learned_after": self.count(|r| r.learned_after),
            "misses": self.count(RecallRow::miss),
            "marked_before_shown": self.count(|r| r.marked),
            "degraded": self.count(|r| r.degraded),
            "latency_ms": {"p50": quantile(&lat, 0.5), "p95": quantile(&lat, 0.95), "p99": quantile(&lat, 0.99)},
            "prompts": self.prompts, "reasks": self.reasks.len(),
            "reask_checked": self.reask_checked, "reask_found": self.reask_found,
            "remembers": self.remembers, "feedback": self.feedback, "errors": self.errors, "skipped_lines": self.skipped,
        })
    }

    /// The scoreboard as Markdown: totals, one row per day, and re-ask examples.
    pub fn markdown(&self, examples: usize) -> String {
        let n = self.recalls.len();
        let lat: Vec<f64> = self.recalls.iter().map(|r| r.ms).collect();
        let mut s = String::from("# Dogfood scoreboard\n\n| | |\n| --- | --- |\n");
        let mut row = |k: &str, v: String| {
            let _ = writeln!(s, "| {k} | {v} |");
        };
        row("Recalls", n.to_string());
        row("Hit rate", pct(self.count(RecallRow::hit), n));
        row(
            "Misses (empty or learned after)",
            format!(
                "{} ({} empty, {} learned after)",
                self.count(RecallRow::miss),
                self.count(|r| r.empty),
                self.count(|r| r.learned_after)
            ),
        );
        row("Marked not relevant", pct(self.count(|r| r.not_relevant), n));
        row("Marked helpful", pct(self.count(|r| r.helpful), n));
        row("Showed a memory marked before", self.count(|r| r.marked).to_string());
        row(
            "Recall latency p50 / p95 / p99",
            format!(
                "{} / {} / {}",
                ms(quantile(&lat, 0.5)),
                ms(quantile(&lat, 0.95)),
                ms(quantile(&lat, 0.99))
            ),
        );
        row("Degraded recalls", self.count(|r| r.degraded).to_string());
        row("Person prompts", self.prompts.to_string());
        row(
            "Re-asks",
            format!(
                "{} ({} per 100 prompts)",
                self.reasks.len(),
                if self.prompts == 0 {
                    "-".into()
                } else {
                    format!("{:.1}", 100.0 * self.reasks.len() as f64 / self.prompts as f64)
                }
            ),
        );
        if self.reask_checked > 0 {
            row(
                "Re-ask recall@k (replay)",
                format!(
                    "{} ({} of {})",
                    pct(self.reask_found, self.reask_checked),
                    self.reask_found,
                    self.reask_checked
                ),
            );
        }
        row("Remembers / feedback calls", format!("{} / {}", self.remembers, self.feedback));
        if self.errors + self.skipped > 0 {
            row("Failed calls / unreadable lines", format!("{} / {}", self.errors, self.skipped));
        }
        let mut days: BTreeMap<String, Vec<&RecallRow>> = BTreeMap::new();
        for r in &self.recalls {
            days.entry(day(r.at)).or_default().push(r);
        }
        let mut reasks_by_day: BTreeMap<String, usize> = BTreeMap::new();
        for (at, _, _) in &self.reasks {
            *reasks_by_day.entry(day(*at)).or_default() += 1;
        }
        if days.len() > 1 {
            s.push_str("\n## By day (UTC)\n\n| Day | Recalls | Hit rate | Misses | Not relevant | Re-asks | p95 |\n| --- | --- | --- | --- | --- | --- | --- |\n");
            for (d, rs) in &days {
                let m = rs.len();
                let lat: Vec<f64> = rs.iter().map(|r| r.ms).collect();
                let _ = writeln!(
                    s,
                    "| {d} | {m} | {} | {} | {} | {} | {} |",
                    pct(rs.iter().filter(|r| r.hit()).count(), m),
                    rs.iter().filter(|r| r.miss()).count(),
                    rs.iter().filter(|r| r.not_relevant).count(),
                    reasks_by_day.get(d).copied().unwrap_or(0),
                    ms(quantile(&lat, 0.95)),
                );
            }
        }
        let shown: Vec<_> = self
            .reasks
            .iter()
            .filter(|(_, a, b)| !a.is_empty() && !b.is_empty())
            .take(examples)
            .collect();
        if !shown.is_empty() {
            s.push_str("\n## Re-asks (earlier prompt, then the repeat)\n\n");
            for (at, a, b) in shown {
                let _ = writeln!(s, "- {}: \"{}\" then \"{}\"", day(*at), cut(a, 120), cut(b, 120));
            }
        }
        s
    }
}
