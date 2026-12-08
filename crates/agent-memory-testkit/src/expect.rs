//! The `expect` vocabulary of fixtures/README.md, applied to a response envelope
//! (`{ok, data, meta, error}` in AMP-JSON). `error` itself is checked by the runner.

use std::collections::HashMap;

use serde_json::Value;

use crate::matchers::{mismatch, Labels};
use crate::metrics::StepMetrics;
use crate::schema::json_eq;

/// What an evaluation needs besides the envelope.
pub struct EvalCtx<'a> {
    pub t: &'a str,
    pub labels: &'a Labels,
    /// Earlier envelopes by step id (`same_response_as`, etags).
    pub responses: &'a HashMap<String, Value>,
    /// K of Recall@K and NDCG@K.
    pub k: usize,
    /// Whether the step is an `as_of` query (history recall) and the mode settles.
    pub as_of: bool,
    pub settle: bool,
}

fn refs<'a>(v: Option<&'a Value>, key: &str) -> Vec<&'a str> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|x| x.get(key).and_then(Value::as_str)).collect())
        .unwrap_or_default()
}

fn label_ref<'a>(labels: &'a Labels, l: &str) -> Result<&'a str, String> {
    labels.get(l).map(String::as_str).ok_or_else(|| format!("label {l} is not bound"))
}

fn str_list(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default()
}

/// Checks every expectation key but `error`; returns the failures and the step's metrics.
pub fn evaluate(exp: &Value, env: &Value, cx: &EvalCtx) -> (Vec<String>, StepMetrics) {
    let mut fails = Vec::new();
    let mut metrics = StepMetrics::default();
    let Some(exp) = exp.as_object() else { return (fails, metrics) };
    if cx.t == "about" {
        resolution(exp, env, &mut metrics);
    }
    let data = env.get("data").unwrap_or(&Value::Null);
    let meta = env.get("meta").unwrap_or(&Value::Null);
    let error = env.get("error").unwrap_or(&Value::Null);
    let memories = refs(data.get("memories"), "ref");
    let mut check = |r: Result<(), String>| {
        if let Err(e) = r {
            fails.push(e);
        }
    };
    for (key, want) in exp {
        let r: Result<(), String> = match key.as_str() {
            "error" => Ok(()),
            "field" => {
                if error.get("field") == Some(want) {
                    Ok(())
                } else {
                    Err(format!(
                        "error.field: expected {want}, got {}",
                        error.get("field").unwrap_or(&Value::Null)
                    ))
                }
            }
            "candidates" => candidates(want, error),
            "warnings" | "warnings_absent" => {
                let have = str_list(meta.get("warnings").unwrap_or(&Value::Null));
                let present = key == "warnings";
                match str_list(want).into_iter().find(|w| have.contains(w) != present) {
                    Some(w) => Err(format!("meta.warnings: {w} {}", if present { "missing" } else { "present" })),
                    None => Ok(()),
                }
            }
            "data" => mismatch(want, data, cx.labels, "data").map_or(Ok(()), Err),
            "meta" => mismatch(want, meta, cx.labels, "meta").map_or(Ok(()), Err),
            "same_response_as" => match want.as_str().and_then(|id| cx.responses.get(id)) {
                Some(earlier) => {
                    let same = json_eq(earlier.get("data").unwrap_or(&Value::Null), data)
                        && json_eq(earlier.get("error").unwrap_or(&Value::Null), error);
                    if same {
                        Ok(())
                    } else {
                        Err(format!("response differs from step {want}"))
                    }
                }
                None => Err(format!("no earlier response {want}")),
            },
            "active" => active(want, exp.get("min_recall"), data, cx, &mut metrics),
            "min_recall" => Ok(()),
            "superseded" | "absent" | "items_absent" | "rules_absent" | "edges_absent" => {
                let list = match key.as_str() {
                    "rules_absent" => delivered_rules(data, cx.t),
                    "edges_absent" => refs(data.get("edges"), "ref"),
                    _ => memories.clone(),
                };
                let mut found = 0;
                let mut res = Ok(());
                for l in str_list(want) {
                    match label_ref(cx.labels, &l) {
                        Ok(r) if list.contains(&r) => {
                            found += 1;
                            res = Err(format!("{key}: {l} was returned"));
                        }
                        Ok(_) => {}
                        Err(e) => res = Err(e),
                    }
                }
                if key == "superseded" && cx.settle && !cx.as_of {
                    let top: Vec<&str> = memories.iter().take(cx.k).copied().collect();
                    metrics.clr = Some(found as f64 / top.len().max(1) as f64);
                }
                res
            }
            "items" | "rules" | "edges" => {
                if key == "rules" && cx.t == "check" {
                    check_rules(want, data, cx.labels, &mut metrics)
                } else {
                    let list = match key.as_str() {
                        "rules" => delivered_rules(data, cx.t),
                        "edges" => refs(data.get("edges"), "ref"),
                        _ => memories.clone(),
                    };
                    let want = str_list(want);
                    let hit = want
                        .iter()
                        .filter(|l| label_ref(cx.labels, l).is_ok_and(|r| list.contains(&r)))
                        .count();
                    if key == "rules" {
                        metrics.rule_recall = Some(hit as f64 / want.len().max(1) as f64);
                    }
                    if hit == want.len() {
                        Ok(())
                    } else {
                        Err(format!("{key}: {} of {} expected present", hit, want.len()))
                    }
                }
            }
            "order" => order(want, &memories, cx.labels),
            "total" => {
                if data.get("total").is_some_and(|t| json_eq(t, want)) {
                    Ok(())
                } else {
                    Err(format!("total: expected {want}, got {}", data.get("total").unwrap_or(&Value::Null)))
                }
            }
            "groups" => {
                let have: serde_json::Map<String, Value> = data
                    .get("groups")
                    .and_then(Value::as_array)
                    .map(|g| {
                        g.iter()
                            .filter_map(|x| Some((x.get("key")?.as_str()?.to_string(), x.get("count")?.clone())))
                            .collect()
                    })
                    .unwrap_or_default();
                if json_eq(&Value::Object(have.clone()), want) {
                    Ok(())
                } else {
                    Err(format!("groups: expected {want}, got {}", Value::Object(have)))
                }
            }
            "memories" => memories_subset(want, data, cx.labels),
            "conflicts" => conflicts(want, data, cx.labels),
            "verdict" | "truncated" | "resolved_by" => {
                if data.get(key) == Some(want) {
                    Ok(())
                } else {
                    Err(format!("{key}: expected {want}, got {}", data.get(key).unwrap_or(&Value::Null)))
                }
            }
            "unresolved" => {
                let mut a = str_list(data.get("unresolved").unwrap_or(&Value::Null));
                let mut b = str_list(want);
                a.sort();
                b.sort();
                metrics.unresolved_honest = Some(a == b);
                if a == b {
                    Ok(())
                } else {
                    Err(format!("unresolved: expected {b:?}, got {a:?}"))
                }
            }
            "etag_same_as" | "etag_differs_from" => {
                // The pinned etag of `context`, or the self-model's etag of `identity show` (S9).
                let etag = |e: &Value| {
                    let d = e.get("data")?;
                    d.get("pinned").and_then(|p| p.get("etag")).or_else(|| d.get("etag")).cloned()
                };
                let mine = etag(env);
                let theirs = want.as_str().and_then(|id| cx.responses.get(id)).and_then(etag);
                let same = mine.is_some() && mine == theirs;
                if same == (key == "etag_same_as") {
                    Ok(())
                } else {
                    Err(format!("{key} {want}: etags {mine:?} / {theirs:?}"))
                }
            }
            "entity" => mismatch(want, data.get("entity").unwrap_or(&Value::Null), cx.labels, "data.entity").map_or(Ok(()), Err),
            "sections" => sections(want, data, cx.labels),
            "nodes" | "nodes_absent" => nodes(key == "nodes", want, data),
            other => Err(format!("unknown expectation key {other}")),
        };
        check(r);
    }
    (fails, metrics)
}

fn order(want: &Value, memories: &[&str], labels: &Labels) -> Result<(), String> {
    let want: Vec<&str> = str_list(want).iter().map(|l| label_ref(labels, l)).collect::<Result<Vec<_>, _>>()?;
    if memories == want.as_slice() {
        Ok(())
    } else {
        Err(format!("order: expected {want:?}, got {memories:?}"))
    }
}

fn delivered_rules<'a>(data: &'a Value, t: &str) -> Vec<&'a str> {
    match t {
        "context" => refs(data.get("pinned").and_then(|p| p.get("rules")), "ref"),
        "check" => refs(data.get("conflicts"), "rule"),
        _ => refs(data.get("rules"), "ref"),
    }
}

fn candidates(want: &Value, error: &Value) -> Result<(), String> {
    let have = error.get("candidates").and_then(Value::as_array).cloned().unwrap_or_default();
    match want {
        Value::Number(n) if n.as_u64() == Some(have.len() as u64) => Ok(()),
        Value::Array(names) => {
            let mut a: Vec<String> = have
                .iter()
                .filter_map(|c| c.get("name").and_then(Value::as_str))
                .map(str::to_string)
                .collect();
            let mut b = str_list(&Value::Array(names.clone()));
            a.sort();
            b.sort();
            if a == b {
                Ok(())
            } else {
                Err(format!("candidates: expected {b:?}, got {a:?}"))
            }
        }
        _ => Err(format!("candidates: expected {want}, got {} candidates", have.len())),
    }
}

/// Recall@K and NDCG@K of a response's `data.memories` against an `active` expectation (labels or
/// `triple:` keys, graded).
pub fn rank_of(want: &Value, data: &Value, labels: &Labels, k: usize) -> Option<(f64, f64)> {
    let graded: Vec<(String, u8)> = want
        .as_object()
        .map(|o| o.iter().map(|(k, g)| (k.clone(), g.as_u64().unwrap_or(3) as u8)).collect())
        .unwrap_or_default();
    if graded.is_empty() {
        return None;
    }
    let list: Vec<&Value> = data
        .get("memories")
        .and_then(Value::as_array)
        .map(|a| a.iter().take(k).collect())
        .unwrap_or_default();
    let hit = |key: &str, mem: &Value| -> bool {
        if let Some(t) = key.strip_prefix("triple:") {
            let p: Vec<&str> = t.split('|').collect();
            let tr = mem.get("triple");
            return p.len() == 3
                && tr.is_some_and(|tr| {
                    tr.get("subject").and_then(Value::as_str) == Some(p[0])
                        && tr.get("predicate").and_then(Value::as_str) == Some(p[1])
                        && tr.get("object").and_then(Value::as_str) == Some(p[2])
                });
        }
        labels
            .get(key)
            .is_some_and(|r| mem.get("ref").and_then(Value::as_str) == Some(r.as_str()))
    };
    // The returned list as keys: each memory named by the first graded key it satisfies.
    let returned: Vec<String> = list
        .iter()
        .map(|m| {
            graded
                .iter()
                .find(|(key, _)| hit(key, m))
                .map(|(key, _)| key.clone())
                .unwrap_or_else(|| format!("#{}", m.get("ref").and_then(Value::as_str).unwrap_or("")))
        })
        .collect();
    Some(crate::metrics::rank_metrics(&graded, &returned, k))
}

fn active(want: &Value, min_recall: Option<&Value>, data: &Value, cx: &EvalCtx, m: &mut StepMetrics) -> Result<(), String> {
    let Some((recall, ndcg)) = rank_of(want, data, cx.labels, cx.k) else {
        return Ok(());
    };
    m.recall = Some(recall);
    m.ndcg = Some(ndcg);
    if cx.as_of {
        m.history_recall = Some(recall);
    }
    match min_recall.and_then(Value::as_f64) {
        Some(min) if recall + 1e-9 < min => Err(format!("recall@{} {recall:.3} below {min}", cx.k)),
        _ => Ok(()),
    }
}

/// `about` resolution (evaluation §3 "Entity resolution"): the expected entity's name, or the
/// expected `not_found` / `ambiguous`, against what the call resolved.
pub fn resolution(exp: &serde_json::Map<String, Value>, env: &Value, m: &mut StepMetrics) {
    let want_name = exp.get("entity").and_then(|e| e.get("name")).and_then(Value::as_str);
    let want_err = exp.get("error").and_then(Value::as_str);
    let got_name = env
        .get("data")
        .and_then(|d| d.get("entity"))
        .and_then(|e| e.get("name"))
        .and_then(Value::as_str);
    let got_err = env.get("error").and_then(|e| e.get("code")).and_then(Value::as_str);
    match (want_name, want_err) {
        (Some(w), _) => {
            m.resolution = Some(match got_name {
                Some(g) if g == w => (1, 0, 0),
                Some(_) => (0, 1, 1),
                None => (0, 0, 1),
            })
        }
        (None, Some("not_found")) => m.resolution = Some(if got_name.is_some() { (0, 1, 0) } else { (0, 0, 0) }),
        (None, Some("ambiguous")) => {
            m.ambiguity = Some(got_err == Some("ambiguous"));
            m.resolution = Some(if got_name.is_some() { (0, 1, 0) } else { (0, 0, 0) });
        }
        _ => {}
    }
}

fn check_rules(want: &Value, data: &Value, labels: &Labels, m: &mut StepMetrics) -> Result<(), String> {
    let found: Vec<&str> = refs(data.get("conflicts"), "rule");
    let expected: Vec<String> = str_list(want).iter().filter_map(|l| labels.get(l).cloned()).collect();
    let tp = found.iter().filter(|f| expected.iter().any(|e| e == *f)).count();
    m.conflict_precision = Some(if found.is_empty() {
        if expected.is_empty() {
            1.0
        } else {
            0.0
        }
    } else {
        tp as f64 / found.len() as f64
    });
    m.conflict_recall = Some(if expected.is_empty() {
        1.0
    } else {
        tp as f64 / expected.len() as f64
    });
    let mut a: Vec<&str> = found.clone();
    let mut b: Vec<&str> = expected.iter().map(String::as_str).collect();
    a.sort();
    a.dedup();
    b.sort();
    if a == b {
        Ok(())
    } else {
        Err(format!("check rules: expected {b:?}, got {a:?}"))
    }
}

fn memories_subset(want: &Value, data: &Value, labels: &Labels) -> Result<(), String> {
    let list = data.get("memories").and_then(Value::as_array).cloned().unwrap_or_default();
    for (l, sub) in want.as_object().into_iter().flatten() {
        let r = label_ref(labels, l)?;
        let m = list
            .iter()
            .find(|m| m.get("ref").and_then(Value::as_str) == Some(r))
            .ok_or_else(|| format!("memories: {l} not returned"))?;
        if let Some(why) = mismatch(sub, m, labels, &format!("memories.{l}")) {
            return Err(why);
        }
    }
    Ok(())
}

fn conflicts(want: &Value, data: &Value, labels: &Labels) -> Result<(), String> {
    let have = data.get("conflicts").and_then(Value::as_array).cloned().unwrap_or_default();
    for c in want.as_array().into_iter().flatten() {
        let mut c = c.clone();
        if let Some(l) = c.get("rule").and_then(Value::as_str) {
            c["rule"] = Value::String(label_ref(labels, l)?.to_string());
        }
        if !have.iter().any(|h| mismatch(&c, h, labels, "c").is_none()) {
            return Err(format!("conflicts: no conflict matches {c}"));
        }
    }
    Ok(())
}

fn sections(want: &Value, data: &Value, labels: &Labels) -> Result<(), String> {
    for (name, spec) in want.as_object().into_iter().flatten() {
        let items = data
            .get(name)
            .and_then(|s| s.get("items"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let has = |l: &str| -> Result<Option<Value>, String> {
            let r = label_ref(labels, l)?;
            Ok(items.iter().find(|i| i.get("ref").and_then(Value::as_str) == Some(r)).cloned())
        };
        for l in str_list(spec.get("includes").unwrap_or(&Value::Null)) {
            if has(&l)?.is_none() {
                return Err(format!("sections.{name}: {l} missing"));
            }
        }
        for l in str_list(spec.get("excludes").unwrap_or(&Value::Null)) {
            if has(&l)?.is_some() {
                return Err(format!("sections.{name}: {l} present"));
            }
        }
        for (l, dir) in spec.get("direction").and_then(Value::as_object).into_iter().flatten() {
            let item = has(l)?.ok_or_else(|| format!("sections.{name}: {l} missing"))?;
            if item.get("direction") != Some(dir) {
                return Err(format!("sections.{name}: {l} direction {:?}", item.get("direction")));
            }
        }
    }
    Ok(())
}

fn nodes(present: bool, want: &Value, data: &Value) -> Result<(), String> {
    let have: Vec<(String, u64)> = data
        .get("nodes")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|n| {
                    Some((
                        n.get("node")?.get("name")?.as_str()?.to_string(),
                        n.get("depth").and_then(Value::as_u64).unwrap_or(0),
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    if present {
        for (name, depth) in want.as_object().into_iter().flatten() {
            if !have.iter().any(|(n, d)| n == name && Some(*d) == depth.as_u64()) {
                return Err(format!("nodes: {name} at depth {depth} missing"));
            }
        }
    } else {
        for name in str_list(want) {
            if have.iter().any(|(n, _)| *n == name) {
                return Err(format!("nodes_absent: {name} present"));
            }
        }
    }
    Ok(())
}
