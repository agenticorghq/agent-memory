//! `agent-memory-bench event-dates --cache <dir> --out <file> [--limit-examples <n>]`: what the apply-time
//! event dating (I3 F1) does to the recorded extraction outputs, read straight from the cache files
//! (no engine, no model). For every event memory the model left on the session's own day (no
//! `valid_from`, or one on the reference time's UTC day) it asks `dates::event_date` for the day the
//! text names, and reports the counts and, one per line to `--out`, the changed events (text, reference
//! time, the day it resolves to). The output holds dataset text: keep it outside the repository.

use std::collections::BTreeMap;
use std::path::PathBuf;

use agent_memory_core::proto::time::{format_day, parse_ms};
use agent_memory_core::read::recall::dates;

use crate::{fail, USAGE};

const DAY: i64 = 86_400_000;

pub fn run(mut it: std::slice::Iter<'_, String>) {
    let (mut cache, mut out) = (PathBuf::new(), PathBuf::new());
    while let Some(a) = it.next() {
        let mut val = || it.next().cloned().unwrap_or_else(|| fail(USAGE, 2));
        match a.as_str() {
            "--cache" => cache = val().into(),
            "--out" => out = val().into(),
            _ => fail(USAGE, 2),
        }
    }
    if cache.as_os_str().is_empty() || out.as_os_str().is_empty() {
        fail(USAGE, 2);
    }
    let mut files: Vec<PathBuf> = std::fs::read_dir(&cache)
        .unwrap_or_else(|e| fail(&format!("{}: {e}", cache.display()), 1))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    let (mut events, mut model_dated, mut session_day, mut resolved) = (0u64, 0u64, 0u64, 0u64);
    let mut by_shape: BTreeMap<String, u64> = BTreeMap::new();
    let mut lines = String::new();
    for f in &files {
        let Ok(text) = std::fs::read_to_string(f) else { continue };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        let Some(at) = v["reference_time"].as_str().and_then(|t| parse_ms(t).ok()) else {
            continue;
        };
        for m in v["payload"]["memories"].as_array().into_iter().flatten() {
            if m["kind"] != "event" {
                continue;
            }
            events += 1;
            let from = m["valid_from"].as_str().and_then(|t| parse_ms(t).ok());
            if from.is_some_and(|t| t.div_euclid(DAY) != at.div_euclid(DAY)) {
                model_dated += 1;
                continue;
            }
            session_day += 1;
            let text = m["text"].as_str().unwrap_or_default();
            let shape = shape_of(text);
            if let Some(t) = dates::event_date(text, at) {
                if t.div_euclid(DAY) != at.div_euclid(DAY) {
                    resolved += 1;
                    *by_shape.entry(format!("resolved: {shape}")).or_default() += 1;
                    lines.push_str(&format!(
                        "{}\n",
                        serde_json::json!({"text": text, "reference": format_day(at), "valid_from_model": from.map(format_day), "resolved": format_day(t), "shape": shape})
                    ));
                    continue;
                }
            }
            *by_shape.entry(format!("left: {shape}")).or_default() += 1;
        }
    }
    std::fs::write(&out, lines).unwrap_or_else(|e| fail(&format!("{}: {e}", out.display()), 1));
    let pct = |a: u64, b: u64| {
        if b == 0 {
            0.0
        } else {
            (a as f64 / b as f64 * 1000.0).round() / 10.0
        }
    };
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "cache_files": files.len(), "events": events, "model_dated_other_day": model_dated, "model_dated_pct": pct(model_dated, events),
            "left_on_session_day": session_day, "left_on_session_day_pct": pct(session_day, events),
            "resolved_by_text": resolved, "resolved_pct_of_events": pct(resolved, events), "dated_after_pct": pct(model_dated + resolved, events),
            "by_shape": by_shape,
        }))
        .unwrap_or_default()
    );
}

/// A coarse shape of the date expression a text carries, for the report.
fn shape_of(text: &str) -> &'static str {
    let t = text.to_lowercase();
    let b = t.as_bytes();
    let iso = (0..b.len().saturating_sub(9)).any(|i| {
        b[i..i + 10]
            .iter()
            .enumerate()
            .all(|(k, c)| if k == 4 || k == 7 { *c == b'-' } else { c.is_ascii_digit() })
    });
    if iso {
        "iso date"
    } else if t.contains("yesterday") {
        "yesterday"
    } else if t.contains(" ago") {
        "n units ago"
    } else if t.contains("last ") {
        "last <weekday or unit>"
    } else if t.contains("recently") || t.contains("today") || t.contains("this week") || t.contains("earlier") {
        "recently / today"
    } else if [
        "january",
        "february",
        "march",
        "april",
        "june",
        "july",
        "august",
        "september",
        "october",
        "november",
        "december",
    ]
    .iter()
    .any(|m| t.contains(m))
    {
        "month name"
    } else {
        "none"
    }
}
