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
    let mut all = false;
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
        _ => fail(USAGE, 2),
    };
    let chosen: Vec<&data::Question> = questions.iter().filter(|q| ids.contains(&&q.id)).collect();
    let sessions = if all {
        episodes::unique_sessions(&chosen)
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
    let extractor: Arc<dyn Extractor> = if provider == "replay" {
        live
    } else {
        Arc::new(RecordedExtractor::record(&cache, live))
    };
    let (run, _engine) = episodes::extract_sessions(&sessions, extractor, threads).unwrap_or_else(|e| fail(&e, 1));
    let mut summary = episodes::summary(&run);
    summary["half"] = half.into();
    summary["provider"] = provider.into();
    summary["session_ids"] = sessions.iter().map(|s| s.id.clone()).collect::<Vec<_>>().into();
    if let Some(p) = report {
        episodes::write_json(&p, &summary).unwrap_or_else(|e| fail(&e, 1));
    }
    println!("{}", serde_json::to_string_pretty(&summary).unwrap_or_default());
    if let Some(e) = run.reports.iter().find_map(|r| r.error.as_ref()) {
        eprintln!("extract-sessions: first failure: {e}");
    }
}
