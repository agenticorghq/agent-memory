//! `agent-memory-bench extract-sessions`: extracts LongMemEval sessions with a live or recorded
//! extractor into a cache directory (one JSON per job) and reports the validator's verdict and
//! the tokens used. Keys come from the environment (`OPENAI_API_KEY`, `ANTHROPIC_API_KEY`) and
//! are never printed.

use std::path::PathBuf;
use std::sync::Arc;

use agent_memory_extract::{AnthropicExtractor, Extractor, OpenAiExtractor, RecordedExtractor};
use agent_memory_testkit::longmemeval::{data, episodes, split_by_type, SPLIT_SEED};

use crate::{fail, USAGE};

pub fn run(mut it: std::slice::Iter<'_, String>) {
    let (mut data_dir, mut cache, mut provider, mut model) = (PathBuf::new(), PathBuf::new(), String::new(), None);
    let (mut half, mut evidence, mut other, mut threads, mut report) = ("fit".to_string(), 14usize, 6usize, 4usize, None::<PathBuf>);
    let (mut budget, mut chunk) = (20.0f64, 300usize);
    let (mut all, mut profile) = (false, agent_memory_extract::prompt::Profile::Agent);
    let mut date_events = true;
    while let Some(a) = it.next() {
        let mut val = || it.next().cloned().unwrap_or_else(|| fail(USAGE, 2));
        let num = |v: String| v.parse::<usize>().unwrap_or_else(|_| fail(USAGE, 2));
        match a.as_str() {
            "--data" => data_dir = val().into(),
            "--cache" => cache = val().into(),
            "--provider" => provider = val(),
            "--model" => model = Some(val()),
            "--half" => half = val(),
            "--evidence" => evidence = num(val()),
            "--other" => other = num(val()),
            "--threads" => threads = num(val()),
            "--report" => report = Some(val().into()),
            // Every unique session of the chosen half (the full extraction; Phase B).
            "--all" => all = true,
            "--budget-usd" => budget = val().parse().unwrap_or_else(|_| fail(USAGE, 2)),
            "--chunk" => chunk = num(val()),
            "--no-date-events" => date_events = false,
            "--prompt" => profile = agent_memory_extract::prompt::Profile::parse(&val()).unwrap_or_else(|| fail(USAGE, 2)),
            _ => fail(USAGE, 2),
        }
    }
    if data_dir.as_os_str().is_empty() || cache.as_os_str().is_empty() || provider.is_empty() {
        fail(USAGE, 2);
    }
    let (questions, _) = data::load(&data_dir).unwrap_or_else(|e| fail(&e, 1));
    let scored: Vec<(String, String)> = questions
        .iter()
        .filter(|q| q.scored())
        .map(|q| (q.id.clone(), q.qtype.clone()))
        .collect();
    let (fit, confirm) = split_by_type(&scored, SPLIT_SEED);
    let ids: Vec<&String> = match half.as_str() {
        "fit" => fit.iter().collect(),
        "confirm" => confirm.iter().collect(),
        "all" => scored.iter().map(|s| &s.0).collect(),
        "every" => questions.iter().map(|q| &q.id).collect(),
        _ => fail(USAGE, 2),
    };
    let chosen: Vec<&data::Question> = questions.iter().filter(|q| ids.contains(&&q.id)).collect();
    let sessions = if all {
        episodes::unique_by_id(&chosen)
    } else {
        episodes::pick_sessions(&chosen, evidence, other)
    };
    eprintln!(
        "extract-sessions: {} sessions from the {half} half ({} questions)",
        sessions.len(),
        chosen.len()
    );
    let live: Arc<dyn Extractor> = match provider.as_str() {
        "openai" => Arc::new(OpenAiExtractor::from_env(model.as_deref()).unwrap_or_else(|e| fail(&e.message, 1))),
        "anthropic" => Arc::new(AnthropicExtractor::from_env(model.as_deref()).unwrap_or_else(|e| fail(&e.message, 1))),
        "replay" => Arc::new(RecordedExtractor::replay(&cache)),
        _ => fail(USAGE, 2),
    };
    let recorder = if provider == "replay" {
        None
    } else {
        Some(Arc::new(RecordedExtractor::record(&cache, live.clone())))
    };
    let extractor: Arc<dyn Extractor> = match &recorder {
        Some(r) => r.clone(),
        None => live,
    };
    let price = match (provider.as_str(), model.as_deref().unwrap_or("")) {
        ("openai", "" | "gpt-4o-mini") => (0.15, 0.60),
        ("anthropic", "" | "claude-haiku-5-5") => (0.10, 0.50),
        _ => (0.0, 0.0),
    };
    if all {
        full(
            &sessions,
            extractor,
            recorder,
            threads,
            profile,
            date_events,
            chunk,
            budget,
            price,
            report,
        );
        return;
    }
    let (run, _engine) = episodes::extract_sessions(&sessions, extractor, threads, profile, date_events).unwrap_or_else(|e| fail(&e, 1));
    let mut summary = episodes::summary(&run);
    summary["half"] = half.into();
    summary["provider"] = provider.clone().into();
    summary["prompt"] = format!("{profile:?}").to_lowercase().into();
    let t = &run.stats.usage;
    summary["cost_usd_as_if_live"] = ((t.input_tokens as f64 * price.0 + t.output_tokens as f64 * price.1) / 1e6).into();
    if let Some(p) = report {
        episodes::write_json(&p, &summary).unwrap_or_else(|e| fail(&e, 1));
    }
    println!("{}", serde_json::to_string_pretty(&summary).unwrap_or_default());
    if let Some(e) = run.reports.iter().find_map(|r| r.error.as_ref()) {
        eprintln!("extract-sessions: first failure: {e}");
    }
    if run.stats.failed > 0 {
        std::process::exit(1);
    }
}

/// The full extraction: unique sessions in chunks, each retried while jobs fail (cache hits are
/// free, so a retry costs only the misses); the live spend is counted from the recorder and the run
/// stops when the projection exceeds the budget. Resumable: a rerun skips everything cached.
#[allow(clippy::too_many_arguments)]
fn full(
    sessions: &[agent_memory_testkit::longmemeval::data::Session],
    extractor: Arc<dyn Extractor>,
    recorder: Option<Arc<RecordedExtractor>>,
    threads: usize,
    profile: agent_memory_extract::prompt::Profile,
    date_events: bool,
    chunk: usize,
    budget: f64,
    price: (f64, f64),
    report: Option<PathBuf>,
) {
    let t0 = std::time::Instant::now();
    let total = sessions.len();
    let (mut done, mut failed_sessions, mut proposed, mut applied, mut entities) = (0usize, 0u64, 0u64, 0u64, 0u64);
    let mut rejected: std::collections::BTreeMap<String, u64> = Default::default();
    let (mut events, mut ev_dated, mut ev_day, mut mems, mut mems_day) = (0u64, 0u64, 0u64, 0u64, 0u64);
    let spend = |r: &Option<Arc<RecordedExtractor>>| {
        r.as_ref().map_or((0, 0.0, 0, 0), |r| {
            let (calls, u) = r.live();
            (
                calls,
                (u.input_tokens as f64 * price.0 + u.output_tokens as f64 * price.1) / 1e6,
                u.input_tokens,
                u.output_tokens,
            )
        })
    };
    for part in sessions.chunks(chunk.max(1)) {
        let mut last = None;
        for attempt in 0..4 {
            let (run, _e) =
                episodes::extract_sessions(part, extractor.clone(), threads, profile, date_events).unwrap_or_else(|e| fail(&e, 1));
            let failed = run.stats.failed;
            last = Some(run);
            // A read-only replay cannot populate missing recordings.
            // Never sleep after the last live attempt either.
            if failed == 0 || recorder.is_none() || attempt == 3 {
                break;
            }
            eprintln!(
                "extract-sessions: {failed} jobs failed in this chunk (attempt {}), retrying the misses",
                attempt + 1
            );
            std::thread::sleep(std::time::Duration::from_secs(20));
        }
        let run = last.unwrap_or_else(|| fail("empty chunk", 1));
        done += part.len();
        failed_sessions += run.stats.failed;
        applied += run.stats.memories;
        entities += run.stats.entities;
        let g = |k: &str| run.metrics.get(k).and_then(serde_json::Value::as_u64).unwrap_or(0);
        (events, ev_dated, ev_day, mems, mems_day) = (
            events + g("events"),
            ev_dated + g("events_dated"),
            ev_day + g("events_dated_other_day"),
            mems + g("memories"),
            mems_day + g("memories_dated_other_day"),
        );
        proposed += run.reports.iter().map(|r| u64::from(r.proposed)).sum::<u64>();
        for r in &run.reports {
            for (_, why) in &r.rejected {
                *rejected
                    .entry(why.split(':').next().unwrap_or("").chars().take(24).collect())
                    .or_default() += 1;
            }
        }
        let (calls, cost, tin, tout) = spend(&recorder);
        let projected = if calls > 0 {
            cost + cost / calls as f64 * (total - done) as f64
        } else {
            0.0
        };
        eprintln!(
            "extract-sessions: {done}/{total} sessions, {calls} live calls, {tin} in / {tout} out tokens, ${cost:.3} spent, ${projected:.2} projected, {:.0} s, {failed_sessions} failed",
            t0.elapsed().as_secs_f64()
        );
        let summary = serde_json::json!({
            "sessions": total, "done": done, "live_calls": calls, "live_input_tokens": tin, "live_output_tokens": tout,
            "live_cost_usd": cost, "projected_cost_usd": projected, "failed_jobs": failed_sessions, "proposed": proposed,
            "applied": applied, "entities": entities, "rejected_by_rule": rejected, "wall_s": t0.elapsed().as_secs_f64(),
            "budget_usd": budget, "complete": done == total && failed_sessions == 0,
            "events": events, "events_dated_ms": ev_dated, "events_dated_other_day": ev_day, "memories_in_metrics": mems, "memories_dated_other_day": mems_day,
            "events_dated_other_day_pct": if events > 0 { (ev_day as f64 / events as f64 * 1000.0).round() / 10.0 } else { 0.0 },
            "memories_dated_other_day_pct": if mems > 0 { (mems_day as f64 / mems as f64 * 1000.0).round() / 10.0 } else { 0.0 },
        });
        if let Some(p) = &report {
            episodes::write_json(p, &summary).unwrap_or_else(|e| fail(&e, 1));
        }
        if projected > budget || cost > budget {
            eprintln!("extract-sessions: STOP, the projection ${projected:.2} exceeds the budget ${budget:.2}");
            std::process::exit(3);
        }
    }
    if failed_sessions > 0 {
        fail(
            &format!("extract-sessions: {failed_sessions} jobs failed across {done} sessions"),
            1,
        );
    }
    println!("extract-sessions: complete, {done} sessions, ${:.3} spent", spend(&recorder).1);
}
