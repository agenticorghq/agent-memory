//! Strict one-to-one joins and macro-averaged measurements. A partial suite is never green.
use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::{json, Value};

use super::types::*;
use super::{cases, replay, score, Config};
use crate::RunOptions;

const K: usize = 10;

fn name(value: impl std::fmt::Debug) -> String {
    format!("{value:?}").to_ascii_lowercase()
}

struct Row {
    gold: Gold,
    method: &'static str,
    obs: Observation,
    score: Score,
}

impl Row {
    fn passed(&self) -> bool {
        let s = &self.score;
        self.obs.execution == Execution::Completed
            && s.primary.as_ref().is_none_or(|r| r.complete)
            && s.snippets.as_ref().is_none_or(|r| r.complete)
            && s.injection != Some(true)
            && s.missing_rules.is_empty()
            && s.forbidden_hits.is_empty()
            && s.violations.is_empty()
            && !self.obs.diagnostics.iter().any(|d| d.starts_with("unmapped "))
    }

    fn result(&self) -> Value {
        let o = &self.obs;
        let s = &self.score;
        let (state, reason) = match &o.execution {
            Execution::Completed => ("completed", None),
            Execution::Error(e) => ("error", Some(e)),
            Execution::Blocked(e) => ("blocked", Some(e)),
            Execution::Unsupported(e) => ("unsupported", Some(e)),
        };
        let ranking = |r: &Ranking| {
            json!({"recall":r.recall,"precision":r.precision,"f1":r.f1,
            "mrr":r.mrr,"ndcg":r.ndcg,"complete":r.complete})
        };
        json!({
            "id":o.id, "category":self.gold.category, "kind":name(self.gold.kind), "method":self.method,
            "execution":state, "reason":reason, "passed":self.passed(), "answer_status":o.answer_status,
            "ranked":o.ranked, "snippets":o.snippets, "rules":o.rules, "diagnostics":o.diagnostics,
            "expected":{"groups":self.gold.groups,"snippet_groups":self.gold.snippet_groups,
                "rules":self.gold.required_rules,"required_text":self.gold.required_text,
                "forbidden":self.gold.forbidden,"forbidden_text":self.gold.forbidden_text},
            "primary_at_10":s.primary.as_ref().map(ranking), "snippets_at_10":s.snippets.as_ref().map(ranking),
            "injection":s.injection, "forbidden_hits":s.forbidden_hits, "missing_rules":s.missing_rules,
            "violations":s.violations, "tokens":o.tokens, "elapsed_us":(o.elapsed_us > 0).then_some(o.elapsed_us),
            "surfaces":o.surfaces.iter().map(|(key,text)| json!([key,text])).collect::<Vec<_>>(),
        })
    }
}

/// A missing gold, probe or observation is a benchmark error, even if the remaining cases pass.
fn join(history: &History, gold: &[Gold], observations: Vec<Observation>) -> Result<Vec<Row>, String> {
    let mut probes = HashMap::new();
    for step in history.steps.iter().filter(|s| s.probe) {
        if probes.insert(&step.id, step.method).is_some() {
            return Err(format!("duplicate probe {}", step.id));
        }
    }
    let mut by_id = HashMap::new();
    for o in observations {
        if by_id.insert(o.id.clone(), o).is_some() {
            return Err("duplicate observation".into());
        }
    }
    if gold.is_empty() || gold.len() != probes.len() || gold.len() != by_id.len() {
        return Err(format!(
            "incomplete run: {} annotations, {} probes and {} observations",
            gold.len(),
            probes.len(),
            by_id.len()
        ));
    }
    gold.iter()
        .map(|g| {
            let method = probes.remove(&g.id).ok_or_else(|| format!("duplicate or unknown gold {}", g.id))?;
            let obs = by_id.remove(&g.id).ok_or_else(|| format!("missing observation {}", g.id))?;
            if g.category.is_empty()
                || g.groups
                    .iter()
                    .chain(&g.snippet_groups)
                    .any(|group| group.is_empty() || group.iter().any(String::is_empty))
            {
                return Err(format!("empty category or evidence group in {}", g.id));
            }
            let score = score::score(g, &obs, K);
            Ok(Row {
                gold: g.clone(),
                method,
                obs,
                score,
            })
        })
        .collect()
}

fn mean(n: usize, sum: f64) -> Option<f64> {
    (n != 0).then(|| sum / n as f64)
}

fn distribution(mut values: Vec<u64>) -> Value {
    values.sort_unstable();
    let n = values.len();
    let percentile = |p: usize| (n > 0).then(|| values[(n * p).div_ceil(100) - 1]);
    json!({"n":n,"p50":percentile(50),"p95":percentile(95),"p99":percentile(99),
        "mean":mean(n, values.iter().map(|&v|v as f64).sum())})
}

fn aggregate<'a>(rankings: impl Iterator<Item = &'a Ranking>) -> Value {
    let values: Vec<_> = rankings.collect();
    let n = values.len();
    let avg = |f: fn(&Ranking) -> f64| mean(n, values.iter().map(|v| f(v)).sum());
    let complete = values.iter().filter(|v| v.complete).count();
    json!({"n":n, "complete":complete, "complete_rate":mean(n,complete as f64),
        "recall":avg(|r|r.recall),"precision":avg(|r|r.precision),"f1":avg(|r|r.f1),
        "ndcg":avg(|r|r.ndcg),"mrr":avg(|r|r.mrr)})
}

fn summarize(rows: &[&Row]) -> Value {
    let count = |predicate: fn(&Row) -> bool| rows.iter().filter(|r| predicate(r)).count();
    let completed = count(|r| r.obs.execution == Execution::Completed);
    let passed = count(|r| r.passed());
    let absent = count(|r| r.score.injection.is_some());
    let injected = count(|r| r.score.injection == Some(true));
    let abstained = count(|r| r.obs.execution == Execution::Completed && r.obs.answer_status.as_deref() == Some("abstain"));
    let correct = count(|r| r.score.injection == Some(false) && r.obs.answer_status.as_deref() == Some("abstain"));
    let done = || rows.iter().filter(|r| r.obs.execution == Execution::Completed);
    json!({
        "cases":rows.len(), "completed":completed, "passed":passed, "failed":completed-passed,
        "errors":count(|r|matches!(r.obs.execution, Execution::Error(_))),
        "blocked":count(|r|matches!(r.obs.execution, Execution::Blocked(_))),
        "unsupported":count(|r|matches!(r.obs.execution, Execution::Unsupported(_))),
        "primary_at_10":aggregate(rows.iter().filter_map(|r|r.score.primary.as_ref())),
        "snippets_at_10":aggregate(rows.iter().filter_map(|r|r.score.snippets.as_ref())),
        "absent":absent, "injected":injected, "injection_rate":mean(absent, injected as f64),
        "explicit_abstentions":abstained, "correct_abstentions":correct, "abstention_precision":mean(abstained,correct as f64),
        "empty_without_abstention":count(|r|r.score.injection==Some(false) && r.obs.answer_status.is_none()),
        "empty_positive":count(|r|r.score.primary.is_some() && r.obs.ranked.is_empty()),
        "empty_snippet_positive":count(|r|r.score.snippets.is_some() && r.obs.snippets.is_empty()),
        "rule_cases":done().filter(|r|!r.gold.required_rules.is_empty()).count(),
        "unmapped_cases":count(|r|r.obs.diagnostics.iter().any(|d| d.starts_with("unmapped "))),
        "forbidden_cases":count(|r|!r.score.forbidden_hits.is_empty()),
        "missing_rule_cases":count(|r|!r.score.missing_rules.is_empty()),
        "tokens":distribution(done().filter_map(|r|r.obs.tokens).collect()),
        "latency_us":distribution(done().map(|r|r.obs.elapsed_us).collect())
    })
}

fn grouped(rows: &[&Row], key: fn(&Row) -> &'static str) -> Value {
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for &row in rows {
        groups.entry(key(row)).or_default().push(row);
    }
    Value::Object(groups.into_iter().map(|(k, v)| (k.to_owned(), summarize(&v))).collect())
}

fn peak_rss_kib() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    status
        .lines()
        .find_map(|s| s.strip_prefix("VmHWM:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

// Hash the complete authored fixture, including the annotation side, before replay.
fn fixture_hash(history: &History, gold: &[Gold]) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"agent-memory/persona/1");
    hasher.update(&(history.preload as u64).to_le_bytes());
    // Each line is a separate, unambiguous JSON record. Do not depend on Rust Debug output.
    for s in &history.steps {
        serde_json::to_writer(&mut hasher, &(s.at_ms, &s.session, &s.id, s.method, &s.input, s.probe))
            .expect("hashing a JSON step into memory");
        hasher.update(b"\n");
    }
    for g in gold {
        serde_json::to_writer(
            &mut hasher,
            &(
                &g.id,
                g.category,
                name(g.kind),
                &g.groups,
                &g.snippet_groups,
                &g.forbidden,
                &g.required_rules,
                &g.required_text,
                &g.forbidden_text,
            ),
        )
        .expect("hashing a JSON annotation into memory");
        hasher.update(b"\n");
    }
    hasher.finalize().to_hex().to_string()
}

pub(super) fn run(options: &RunOptions, c: &Config) -> Result<Value, String> {
    if c.personas == 0 || c.iterations == 0 || c.sizes.is_empty() || c.sizes.iter().collect::<HashSet<_>>().len() != c.sizes.len() {
        return Err("expected positive iteration and persona counts and distinct sizes".into());
    }
    if c.sizes
        .iter()
        .any(|&size| i64::try_from(size).map_or(true, |s| s >= i64::MAX / 600_000))
    {
        return Err("requested history exceeds the virtual clock range".into());
    }
    let mut runs = Vec::new();
    let mut rows = Vec::new();
    let mut variation = 0;
    for &size in &c.sizes {
        for persona in 0..c.personas {
            let (history, gold) = cases::generate(c.seed, c.split, persona, size);
            let digest = fixture_hash(&history, &gold);
            let mut first = HashMap::new();
            for iteration in 0..c.iterations {
                let obs = replay::replay(&history, options, c.mode)?;
                let joined = join(&history, &gold, obs)?;
                let mut changed = Vec::new();
                for row in &joined {
                    let o = &row.obs;
                    let value = (&o.ranked, &o.snippets);
                    if iteration == 0 {
                        first.insert(o.id.clone(), (value.0.clone(), value.1.clone()));
                    } else if first.get(&o.id).is_some_and(|(a, b)| (a, b) != value) {
                        changed.push(o.id.clone());
                    }
                }
                variation += changed.len();
                let refs: Vec<_> = joined.iter().collect();
                runs.push(json!({"size":size,"persona":persona,"iteration":iteration,"fixture_blake3":digest,
                    "changed_rankings":changed, "summary":summarize(&refs),
                    "cases":joined.iter().map(Row::result).collect::<Vec<_>>() }));
                rows.extend(joined.into_iter().map(|r| (size, iteration, r)));
            }
        }
    }
    let mut by_size = BTreeMap::<usize, Vec<_>>::new();
    for (size, _, row) in &rows {
        by_size.entry(*size).or_default().push(row);
    }
    let refs: Vec<_> = rows.iter().map(|(_, _, r)| r).collect();
    let first_pass: Vec<_> = rows.iter().filter(|(_, i, _)| *i == 0).map(|(_, _, r)| r).collect();
    let mut summary = summarize(&refs);
    summary["distinct_checkpoints"] = json!(first_pass.len());
    let breakdown: BTreeMap<_, _> = by_size
        .into_iter()
        .map(|(size, subset)| {
            (
                size,
                json!({
                    "summary":summarize(&subset), "categories":grouped(&subset,|r|r.gold.category),
                    "methods":grouped(&subset,|r|r.method)
                }),
            )
        })
        .collect();
    let model = options
        .embedder
        .as_ref()
        .map(|e| json!({"space":e.space().space_name(), "weights_hash":e.space().weights_hash}));
    Ok(json!({
        "schema":"agent-memory/persona/1", "engine_git_sha":option_env!("AGENT_MEMORY_GIT_SHA"),
        "backend":options.backend.name(), "server":options.server, "mode":name(c.mode),"split":name(c.split),
        "seed":c.seed,"personas":c.personas,"iterations":c.iterations,"sizes":c.sizes, "cutoff":K,
        "vectors":model.is_some(),"model":model, "reranker":false,"fresh_store_per_iteration":true,
        "summary":summary,"first_iteration":summarize(&first_pass),"by_size":breakdown,"runs":runs,"changed_rankings":variation,
        "process_peak_rss_kib":peak_rss_kib(),
        "passed":!refs.is_empty() && refs.iter().all(|r|r.passed()) && variation == 0
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BackendKind;

    #[test]
    fn annotations_and_observations_are_joined_once_by_id() {
        let (history, gold) = cases::generate(1, Split::Fit, 0, 0);
        let mut obs: Vec<_> = gold
            .iter()
            .rev()
            .map(|g| Observation {
                id: g.id.clone(),
                ..Observation::default()
            })
            .collect();
        let rows = join(&history, &gold, obs.clone()).unwrap();
        assert!(rows.iter().all(|r| r.gold.id == r.obs.id));
        assert!(join(&history, &[], vec![]).is_err());
        assert!(join(&history, &gold, obs[1..].to_vec()).is_err());
        let mut duplicate = gold.clone();
        duplicate[0].id = gold[1].id.clone();
        assert!(join(&history, &duplicate, obs.clone()).is_err());
        obs[0].id = "unknown".to_owned();
        assert!(join(&history, &gold, obs.clone()).is_err());
        obs[0].id = obs[1].id.clone();
        assert!(join(&history, &gold, obs).is_err());
    }

    #[test]
    fn fixtures_are_reproducible_and_evidence_labels_refer_to_real_writes() {
        let mut prior_queries = HashSet::new();
        for split in [Split::Fit, Split::Confirm, Split::Heldout, Split::Audit] {
            let (h, g) = cases::generate(42, split, 0, 23);
            let digest = fixture_hash(&h, &g);
            let (repeat, gold) = cases::generate(42, split, 0, 23);
            assert_eq!(digest, fixture_hash(&repeat, &gold));
            let (larger, large_gold) = cases::generate(42, split, 0, 25);
            assert_eq!(h.steps, larger.steps[2..]);
            assert_eq!(g, large_gold);
            let (other, other_gold) = cases::generate(43, split, 0, 23);
            assert_ne!(digest, fixture_hash(&other, &other_gold));
            let mut labels = HashSet::new();
            let mut queries = HashSet::new();
            let mut ids = HashSet::new();
            for step in &h.steps {
                assert!(ids.insert(&step.id));
                if !step.probe {
                    labels.insert(step.id.clone());
                    if let Some(messages) = step.input.pointer("/events/0/episode/messages").and_then(Value::as_array) {
                        for i in 0..messages.len() {
                            labels.insert(format!("{}#{i}", step.id));
                        }
                    }
                    continue;
                }
                let gold = g.iter().find(|row| row.id == step.id).unwrap();
                for label in gold
                    .groups
                    .iter()
                    .chain(&gold.snippet_groups)
                    .flatten()
                    .chain(&gold.forbidden)
                    .chain(&gold.required_rules)
                {
                    assert!(labels.contains(label), "{} has unbound evidence {label}", step.id);
                }
                if let Some(q) = step.input["query"].as_str() {
                    assert!(!q.contains(&step.id));
                    queries.insert(q.to_owned());
                }
            }
            assert_eq!(g.len(), h.steps.iter().filter(|s| s.probe).count());
            assert!(queries.is_disjoint(&prior_queries));
            prior_queries.extend(queries);
            let totals: Vec<_> = h
                .steps
                .iter()
                .filter(|s| s.method == "Capacity")
                .map(|s| {
                    let msgs = s.input.pointer("/events/0/episode/messages").unwrap().as_array().unwrap();
                    assert_eq!(msgs.len(), 2);
                    msgs.iter().map(|m| m["text"].as_str().unwrap().len()).sum::<usize>()
                })
                .collect();
            assert_eq!(totals, [262143, 262144, 262145, 262143, 262144, 262145]);
        }
    }

    #[test]
    fn report_separates_repetitions_missing_capabilities_and_product_failures() {
        let config = Config {
            seed: 42,
            sizes: vec![0],
            personas: 1,
            iterations: 2,
            mode: Mode::Settled,
            split: Split::Fit,
        };
        let mut opts = RunOptions::new(BackendKind::Memory);
        opts.server = true;
        let result = run(&opts, &config).unwrap();
        let summary = &result["summary"];
        assert_eq!(summary["errors"], 0);
        assert_eq!(summary["blocked"], 0);
        let distinct = summary["distinct_checkpoints"].as_u64().unwrap();
        assert!(distinct > 0);
        assert_eq!(summary["cases"], 2 * distinct);
        assert_eq!(result["first_iteration"]["cases"], distinct);
        assert_eq!(result["runs"][0]["fixture_blake3"], result["runs"][1]["fixture_blake3"]);
        assert_eq!(
            summary["cases"].as_u64().unwrap(),
            summary["completed"].as_u64().unwrap() + summary["unsupported"].as_u64().unwrap()
        );
        assert_eq!(
            summary["completed"].as_u64().unwrap(),
            summary["passed"].as_u64().unwrap() + summary["failed"].as_u64().unwrap()
        );
        assert_eq!(
            result["by_size"]["0"]["categories"]["capacity"]["primary_at_10"]["recall"],
            Value::Null
        );
        let unsupported = run(
            &opts,
            &Config {
                mode: Mode::Reopened,
                ..config
            },
        )
        .unwrap();
        assert_eq!(unsupported["summary"]["completed"], 0);
        assert_eq!(unsupported["summary"]["unsupported"], 2 * distinct);
        assert_eq!(unsupported["summary"]["injection_rate"], Value::Null);
        assert_eq!(unsupported["summary"]["latency_us"]["p99"], Value::Null);
        assert_eq!(unsupported["passed"], false);
    }
}
