//! Compare two persona/1 reports without rescoring or printing their memory text.
//! Only the first iteration counts. A changed fixture, profile or answer key
//! makes the reports incomparable even when both aggregate scores are high.
#![forbid(unsafe_code)]
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

type Key<'a> = (u64, u64, &'a str);
type Cases<'a> = BTreeMap<Key<'a>, (&'a str, &'a Value)>;
type Check<T> = Result<T, String>;

fn number(v: &Value, name: &str) -> Check<u64> {
    v[name].as_u64().ok_or_else(|| format!("missing or invalid {name}"))
}

fn string<'a>(v: &'a Value, name: &str) -> Check<&'a str> {
    v[name]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("missing or invalid {name}"))
}

fn index(report: &Value) -> Check<Cases<'_>> {
    if report["schema"] != "agent-memory/persona/1" {
        return Err("unsupported persona schema".into());
    }
    let mut cases = Cases::new();
    let mut seen = BTreeSet::new();
    let sizes = report["sizes"].as_array().ok_or("missing sizes")?;
    let personas = number(report, "personas")?;
    for run in report["runs"].as_array().ok_or("missing runs")? {
        if number(run, "iteration")? != 0 {
            continue;
        }
        let (size, persona) = (number(run, "size")?, number(run, "persona")?);
        if !sizes.contains(&run["size"]) || persona >= personas || !seen.insert((size, persona)) {
            return Err("unknown or duplicate run".into());
        }
        let fixture = string(run, "fixture_blake3")?;
        for c in run["cases"].as_array().filter(|v| !v.is_empty()).ok_or("missing cases")? {
            let key = (size, persona, string(c, "id")?);
            if cases.insert(key, (fixture, c)).is_some() {
                return Err("duplicate checkpoint".into());
            }
            for field in ["execution", "method", "category", "kind"] {
                string(c, field)?;
            }
            if !c["passed"].is_boolean() || !c["expected"].is_object() {
                return Err("missing outcome or expectations".into());
            }
        }
    }
    let total = &report["first_iteration"];
    let count = |field: &str, value: Value| cases.values().filter(|(_, c)| c[field] == value).count() as u64;
    if cases.is_empty()
        || (sizes.len() as u64).checked_mul(personas) != Some(seen.len() as u64)
        || number(total, "cases")? != cases.len() as u64
        || number(total, "passed")? != count("passed", json!(true))
        || number(total, "completed")? != count("execution", json!("completed"))
    {
        return Err("incomplete or inconsistent first iteration".into());
    }
    Ok(cases)
}

// An abstention can still inject a rendered fact. Mandatory rules alone
// are allowed. Match the names of the evidence sections in the Recall pack.
fn negative_exposure(c: &Value) -> Check<bool> {
    if c["method"] != "Recall" || c["kind"] != "absent" || c["execution"] != "completed" {
        return Ok(false);
    }
    let mut exposed = c["injection"].as_bool().ok_or("missing injection flag")?;
    for pair in c["surfaces"].as_array().ok_or("missing response surfaces")? {
        if pair[0] != "rendered" {
            continue;
        }
        let mut lines = pair[1].as_str().ok_or("missing rendered response")?.lines().peekable();
        while let Some(header) = lines.next() {
            if matches!(
                header,
                "FACTS"
                    | "EVENTS"
                    | "EVIDENCE"
                    | "PREFERENCES"
                    | "LESSONS"
                    | "STALE"
                    | "SUSPECT"
                    | "UNTRUSTED"
                    | "RELATIONSHIP"
                    | "CONFLICTS"
            ) && lines.peek().is_some_and(|s| s.starts_with("- "))
            {
                exposed = true;
            }
        }
    }
    Ok(exposed)
}

fn compare(a: &Value, b: &Value) -> Check<Value> {
    for field in [
        "backend",
        "server",
        "split",
        "mode",
        "vectors",
        "model",
        "reranker",
        "seed",
        "sizes",
        "personas",
        "cutoff",
        "fresh_store_per_iteration",
    ] {
        if a.get(field).is_none() || b.get(field) != a.get(field) {
            return Err(format!("missing or different profile field {field}"));
        }
    }
    let left = index(a)?;
    let right = index(b)?;
    if left.keys().ne(right.keys()) {
        return Err("unmatched checkpoints".into());
    }
    let mut gains = vec![];
    let mut losses = vec![];
    let mut exposure = [0usize; 2];
    let mut common = 0;
    let mut tokens = [0u64; 2];
    for (key, (fixture, x)) in left {
        let (other, y) = right[&key];
        if fixture != other || ["method", "category", "kind", "expected"].iter().any(|k| x[*k] != y[*k]) {
            return Err(format!("changed fixture or expectations in persona {}", key.1));
        }
        if x["passed"] != y["passed"] {
            if y["passed"] == true {
                gains.push(key)
            } else {
                losses.push(key)
            }
        }
        let shared = x["method"] == "Recall" && x["kind"] == "answerable" && x["passed"] == true && y["passed"] == true;
        common += usize::from(shared);
        for (i, c) in [x, y].iter().enumerate() {
            exposure[i] += usize::from(negative_exposure(c)?);
            if shared {
                tokens[i] = tokens[i].checked_add(number(c, "tokens")?).ok_or("token overflow")?
            }
        }
    }
    Ok(json!({
        "engine_git_sha":[a["engine_git_sha"],b["engine_git_sha"]],
        "cases":right.len(),
        "passed":[a["first_iteration"]["passed"],b["first_iteration"]["passed"]],
        "completed":[a["first_iteration"]["completed"],b["first_iteration"]["completed"]],
        "gains":gains, "losses":losses,
        "exposed_negative_recall":exposure,
        "shared_positive_recall":common, "shared_positive_tokens":tokens
    }))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [old, new] = args.as_slice() else {
        return Err("usage: persona_pair BEFORE.json AFTER.json".into());
    };
    let read = |file: &std::ffi::OsStr| -> Result<Value, Box<dyn std::error::Error>> { Ok(serde_json::from_slice(&std::fs::read(file)?)?) };
    println!("{}", serde_json::to_string_pretty(&compare(&read(old)?, &read(new)?)?)?);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn report() -> Value {
        let c = json!({"execution":"completed","passed":false,"id":"probe","expected":{},"category":"test",
            "method":"Recall","kind":"absent","injection":false, "surfaces":[["rendered","RULES\n- keep\nFACTS\n- private"]]});
        json!({"schema":"agent-memory/persona/1","backend":"sqlite","server":true,"split":"fit","mode":"settled",
            "vectors":false,"model":null,"reranker":false,"seed":3,"sizes":[0],"personas":1,"cutoff":10,
            "fresh_store_per_iteration":true,"first_iteration":{"passed":0,"cases":1,"completed":1},
            "runs":[{"size":0,"persona":0,"fixture_blake3":"same","iteration":0,"cases":[c]}]})
    }

    #[test]
    fn checks_text_and_pairs_outcomes_without_copying_evidence() {
        let a = report();
        let mut b = a.clone();
        b["first_iteration"]["passed"] = json!(1);
        let c = &mut b["runs"][0]["cases"][0];
        c["passed"] = json!(true);
        c["surfaces"] = json!([["rendered", "RULES\n- keep"]]);
        let result = compare(&a, &b).unwrap();
        assert_eq!(result["exposed_negative_recall"], json!([1, 0]));
        assert_eq!(result["gains"], json!([[0, 0, "probe"]]));
        assert_eq!(result["gains"], compare(&b, &a).unwrap()["losses"]);
        assert!(!result.to_string().contains("private"));
    }

    #[test]
    fn refuse_mismatched_expectations_or_duplicate_runs() {
        let a = report();
        for path in ["/runs/0/cases/0/expected", "/runs/0/fixture_blake3", "/mode", "/runs/0/cases/0/id"] {
            let mut b = a.clone();
            *b.pointer_mut(path).unwrap() = if path.ends_with("expected") {
                json!({"answer":"changed"})
            } else {
                json!("changed")
            };
            assert!(compare(&a, &b).is_err());
        }
        let mut b = a.clone();
        b["runs"].as_array_mut().unwrap().push(a["runs"][0].clone());
        assert!(compare(&a, &b).is_err());
    }
}
