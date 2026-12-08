//! The two step kinds that read memories by label and compare their state: `expect_tier` (the
//! tier of each label's memory, B3) and `expect_appraisal` (salience, valence, surprise with
//! tolerances, labels exact; B2). They read the store directly, never through `get`: a `get` opens
//! the memory (a use event, model §6.1) and would change the very thing being measured.

use agent_memory_core::storage::Memory;
use serde_json::Value;

use crate::matchers::Labels;

/// Step kinds answered by reading the labelled memories.
pub fn is_label_read(t: &str) -> bool {
    matches!(t, "expect_tier" | "expect_appraisal")
}

/// `[value, tolerance]` or a bare value (tolerance 0.05).
fn approx(want: &Value) -> Option<(f64, f64)> {
    match want {
        Value::Number(n) => Some((n.as_f64()?, 0.05)),
        Value::Array(a) if a.len() == 2 => Some((a[0].as_f64()?, a[1].as_f64()?)),
        _ => None,
    }
}

fn emotion(n: i32) -> &'static str {
    if n <= 1 {
        "neutral"
    } else {
        agent_memory_core::model::emotion_word(n)
    }
}

/// The failures of a label-read step; `read` fetches the memory behind a ref.
pub fn check(step: &Value, t: &str, labels: &Labels, read: &dyn Fn(&str) -> Option<Memory>) -> Vec<String> {
    let mut fails = Vec::new();
    let Some(wants) = step.get("labels").and_then(Value::as_object) else {
        return fails;
    };
    for (label, want) in wants {
        let Some(r) = labels.get(label) else {
            fails.push(format!("label {label} is not bound"));
            continue;
        };
        let Some(m) = read(r) else {
            fails.push(format!("{label} ({r}) is not in the store"));
            continue;
        };
        if t == "expect_tier" {
            let have = m.tier.word();
            if Some(have) != want.as_str() {
                fails.push(format!("{label}: tier {have}, expected {want}"));
            }
            continue;
        }
        let a = m.appraisal;
        for (key, field, have) in [
            ("S", "salience", f64::from(a.salience)),
            ("v", "valence", f64::from(a.valence)),
            ("s", "surprise", f64::from(a.surprise)),
        ] {
            if let Some(w) = want.get(key) {
                match approx(w) {
                    Some((x, tol)) if (have - x).abs() <= tol => {}
                    Some((x, tol)) => fails.push(format!("{label}: {field} {have:.3}, expected {x} ± {tol}")),
                    None => fails.push(format!("{label}: bad expectation for {key}")),
                }
            }
        }
        let have = f64::from(a.salience);
        for (key, lo) in [("S_ge", true), ("S_le", false)] {
            if let Some(x) = want.get(key).and_then(Value::as_f64) {
                if (lo && have < x) || (!lo && have > x) {
                    fails.push(format!("{label}: salience {have:.3} fails {key} {x}"));
                }
            }
        }
        for (key, have) in [("emotion", emotion(a.emotion)), ("emotion2", emotion(a.emotion2))] {
            if let Some(w) = want.get(key).and_then(Value::as_str) {
                if have != w {
                    fails.push(format!("{label}: {key} {have}, expected {w}"));
                }
            }
        }
    }
    fails
}
