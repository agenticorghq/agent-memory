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
    vector_late: bool,
    truncated: bool,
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
    answer_status: BTreeMap<String, usize>,
    abstain_reasons: BTreeMap<String, usize>,
    degraded_reasons: BTreeMap<String, usize>,
    contexts: usize,
    context_ms: Vec<f64>,
    context_pinned_present: usize,
    context_brief_present: usize,
    context_reminders_present: usize,
    captures: usize,
    capture_ms: Vec<f64>,
    capture_events_accepted: u64,
    reconciles: usize,
    reconcile_ms: Vec<f64>,
    reconcile_added: u64,
    reconcile_superseded: u64,
    reconcile_conflicts: u64,
    reconcile_procedures: u64,
    reconcile_rejected: u64,
    remember_ms: Vec<f64>,
    prompts: usize,
    reasks: Vec<(i64, String, String)>,
    /// Re-asks the replay can check, and those whose recall returned the earlier prompt.
    reask_checked: usize,
    reask_found: usize,
    remembers: usize,
    feedback: usize,
    errors: usize,
    error_codes: BTreeMap<String, usize>,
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
            if let Some(code) = v.get("error_code").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                *b.error_codes.entry(code.to_string()).or_default() += 1;
            }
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
                let deg_reasons = refs(v, "degraded");
                for reason in &deg_reasons {
                    *b.degraded_reasons.entry(reason.clone()).or_default() += 1;
                }
                let i = b.recalls.len();
                if let Some(ans) = v.get("answer_status").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                    *b.answer_status.entry(ans.to_string()).or_default() += 1;
                }
                if let Some(why) = v.get("abstain_reason").and_then(Value::as_str) {
                    *b.abstain_reasons.entry(why.to_string()).or_default() += 1;
                }
                b.recalls.push(RecallRow {
                    at: t,
                    ms: v.get("ms").and_then(Value::as_f64).unwrap_or(0.0),
                    empty: rs.is_empty(),
                    degraded: !deg_reasons.is_empty(),
                    vector_late: deg_reasons.iter().any(|r| r == "vector_late"),
                    truncated: v.get("truncated").and_then(Value::as_bool).unwrap_or(false),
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
            "context" => {
                b.contexts += 1;
                for reason in refs(v, "degraded") {
                    *b.degraded_reasons.entry(reason).or_default() += 1;
                }
                if let Some(lat) = v.get("ms").and_then(Value::as_f64) {
                    b.context_ms.push(lat);
                }
                if v.get("pinned_present").and_then(Value::as_bool).unwrap_or(false) {
                    b.context_pinned_present += 1;
                }
                if v.get("brief_present").and_then(Value::as_bool).unwrap_or(false) {
                    b.context_brief_present += 1;
                }
                if v.get("reminders_present").and_then(Value::as_bool).unwrap_or(false) {
                    b.context_reminders_present += 1;
                }
            }
            "capture" => {
                b.captures += 1;
                if let Some(lat) = v.get("ms").and_then(Value::as_f64) {
                    b.capture_ms.push(lat);
                }
                b.capture_events_accepted += v.get("accepted").and_then(Value::as_u64).unwrap_or(0);
            }
            "reconcile" => {
                b.reconciles += 1;
                if let Some(lat) = v.get("ms").and_then(Value::as_f64) {
                    b.reconcile_ms.push(lat);
                }
                b.reconcile_added += v.get("added").and_then(Value::as_u64).unwrap_or(0);
                b.reconcile_superseded += v.get("superseded").and_then(Value::as_u64).unwrap_or(0);
                b.reconcile_conflicts += v.get("conflicts_flagged").and_then(Value::as_u64).unwrap_or(0);
                b.reconcile_procedures += v.get("procedures_upserted").and_then(Value::as_u64).unwrap_or(0);
                b.reconcile_rejected += v.get("rejected").and_then(Value::as_u64).unwrap_or(0);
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
                if let Some(lat) = v.get("ms").and_then(Value::as_f64) {
                    b.remember_ms.push(lat);
                }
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

/// Limits that `report --check-slo` holds Recall to. `None`: not checked.
#[derive(Default, Clone)]
pub struct Slo {
    pub max_p50_ms: Option<f64>,
    pub max_p95_ms: Option<f64>,
    pub max_vector_late_pct: Option<f64>,
}

/// Fewer recalls than this say too little about a percentile to fail a check.
pub const SLO_MIN_RECALLS: usize = 20;

impl Board {
    pub fn recalls(&self) -> usize {
        self.recalls.len()
    }

    /// One line for each limit the log is over. Too few recalls breach nothing.
    pub fn breaches(&self, slo: &Slo) -> Vec<String> {
        let n = self.recalls.len();
        if n < SLO_MIN_RECALLS {
            return vec![];
        }
        let lat: Vec<f64> = self.recalls.iter().map(|r| r.ms).collect();
        let late = 100.0 * self.count(|r| r.vector_late) as f64 / n as f64;
        [
            ("recall p50", quantile(&lat, 0.5), slo.max_p50_ms, "ms"),
            ("recall p95", quantile(&lat, 0.95), slo.max_p95_ms, "ms"),
            ("late vectors", Some(late), slo.max_vector_late_pct, "%"),
        ]
        .into_iter()
        .filter_map(|(name, got, limit, unit)| {
            let (got, limit) = (got?, limit?);
            (got > limit).then(|| format!("{name} is {got:.1} {unit}, over the limit of {limit} {unit}"))
        })
        .collect()
    }

    fn count(&self, f: impl Fn(&RecallRow) -> bool) -> usize {
        self.recalls.iter().filter(|r| f(r)).count()
    }

    /// The numbers as JSON (`report --json`).
    pub fn json(&self) -> Value {
        let lat: Vec<f64> = self.recalls.iter().map(|r| r.ms).collect();
        let n = self.recalls.len();
        let rate = |k: usize| if n == 0 { Value::Null } else { json!(k as f64 / n as f64) };
        let lat_obj = |xs: &[f64]| {
            json!({
                "p50": quantile(xs, 0.5),
                "p95": quantile(xs, 0.95),
                "p99": quantile(xs, 0.99),
            })
        };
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
            "degraded_reasons": self.degraded_reasons,
            "truncated_recalls": self.count(|r| r.truncated),
            "answer_status": self.answer_status,
            "abstain_reasons": self.abstain_reasons,
            "latency_ms": lat_obj(&lat),
            "contexts": self.contexts,
            "context_pinned_present": self.context_pinned_present,
            "context_brief_present": self.context_brief_present,
            "context_reminders_present": self.context_reminders_present,
            "context_latency_ms": lat_obj(&self.context_ms),
            "captures": self.captures,
            "capture_events_accepted": self.capture_events_accepted,
            "capture_latency_ms": lat_obj(&self.capture_ms),
            "reconciles": self.reconciles,
            "reconcile_actions": {
                "added": self.reconcile_added,
                "superseded": self.reconcile_superseded,
                "conflicts_flagged": self.reconcile_conflicts,
                "procedures_upserted": self.reconcile_procedures,
                "rejected": self.reconcile_rejected,
            },
            "reconcile_latency_ms": lat_obj(&self.reconcile_ms),
            "remember_latency_ms": lat_obj(&self.remember_ms),
            "prompts": self.prompts, "reasks": self.reasks.len(),
            "reask_checked": self.reask_checked, "reask_found": self.reask_found,
            "remembers": self.remembers, "feedback": self.feedback, "errors": self.errors,
            "error_codes": self.error_codes,
            "skipped_lines": self.skipped,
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
        if !self.degraded_reasons.is_empty() {
            let parts: Vec<String> = self.degraded_reasons.iter().map(|(k, v)| format!("{k}={v}")).collect();
            row("Degraded reasons", parts.join(", "));
        }
        if !self.answer_status.is_empty() {
            let parts: Vec<String> = self.answer_status.iter().map(|(k, v)| format!("{k}={v}")).collect();
            row("Recall answer status", parts.join(", "));
        }
        if !self.abstain_reasons.is_empty() {
            let parts: Vec<String> = self.abstain_reasons.iter().map(|(k, v)| format!("{k}={v}")).collect();
            row("Abstain reasons", parts.join(", "));
        }
        let truncated = self.count(|r| r.truncated);
        if truncated > 0 {
            row("Truncated recalls", truncated.to_string());
        }
        if self.contexts > 0 {
            row(
                "Contexts (brief / pinned / reminders; p50 / p95)",
                format!(
                    "{} ({} / {} / {}; {} / {})",
                    self.contexts,
                    self.context_brief_present,
                    self.context_pinned_present,
                    self.context_reminders_present,
                    ms(quantile(&self.context_ms, 0.5)),
                    ms(quantile(&self.context_ms, 0.95)),
                ),
            );
        }
        if self.captures > 0 {
            row(
                "Captures / accepted events (p50 / p95)",
                format!(
                    "{} / {} ({} / {})",
                    self.captures,
                    self.capture_events_accepted,
                    ms(quantile(&self.capture_ms, 0.5)),
                    ms(quantile(&self.capture_ms, 0.95)),
                ),
            );
        }
        if self.reconciles > 0 {
            row(
                "Reconciles (p50 / p95)",
                format!(
                    "{} ({} / {})",
                    self.reconciles,
                    ms(quantile(&self.reconcile_ms, 0.5)),
                    ms(quantile(&self.reconcile_ms, 0.95)),
                ),
            );
            row(
                "Curator actions (add / sup / conflict / proc / rej)",
                format!(
                    "{} / {} / {} / {} / {}",
                    self.reconcile_added,
                    self.reconcile_superseded,
                    self.reconcile_conflicts,
                    self.reconcile_procedures,
                    self.reconcile_rejected,
                ),
            );
        }
        if !self.remember_ms.is_empty() {
            row(
                "Remember latency p50 / p95",
                format!(
                    "{} / {}",
                    ms(quantile(&self.remember_ms, 0.5)),
                    ms(quantile(&self.remember_ms, 0.95)),
                ),
            );
        }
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
        if !self.error_codes.is_empty() {
            let parts: Vec<String> = self.error_codes.iter().map(|(k, v)| format!("{k}={v}")).collect();
            row("Error codes", parts.join(", "));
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
