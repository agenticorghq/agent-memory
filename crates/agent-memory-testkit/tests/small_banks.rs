//! Does the right memory come first in the small bank of a new agent?
//!
//! `data/small-banks/{dev,held}.txt` holds banks of five or six memories, as a new agent has them. Some were
//! saved with names in `about` and some without, some are weeks old and some minutes. Every bank comes
//! with questions that name the memory that answers, and questions that no memory answers. `dev` may be
//! used to choose between versions, `held` is for judging the finished one.
//!
//! `AGENT_MEMORY_MODEL_DIR=.. AGENT_MEMORY_VERIFIER_DIR=.. [SHOW=1] [SPLIT=dev|held] cargo test --release
//! -p agent-memory-testkit --test small_banks -- --ignored --nocapture`
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_store_memory::MemoryBackend;
use serde_json::{json, Value};

const NOW: i64 = 1_760_000_000_000;
const MINUTE: i64 = 60_000;

struct Saved<'a> {
    minutes_ago: i64,
    kind: &'a str,
    about: Vec<&'a str>,
    text: &'a str,
}

struct Bank<'a> {
    name: &'a str,
    memories: Vec<Saved<'a>>,
    /// A question and the memory that answers it.
    questions: Vec<(&'a str, Option<usize>)>,
}

fn banks(data: &str) -> Vec<Bank<'_>> {
    let mut out: Vec<Bank> = Vec::new();
    for line in data.lines() {
        if let Some(name) = line.strip_prefix("# ") {
            out.push(Bank {
                name,
                memories: vec![],
                questions: vec![],
            });
            continue;
        }
        let bank = out.last_mut().expect("a bank has a name");
        if let Some(question) = line.strip_prefix("? ") {
            let (question, answer) = question.split_once(" => ").expect("question => memory");
            bank.questions.push((question, answer.parse::<usize>().ok().map(|n| n - 1)));
            continue;
        }
        let parts: Vec<&str> = line.splitn(4, " | ").collect();
        let [age, kind, about, text] = parts[..] else {
            panic!("four parts expected: {line}")
        };
        let (n, unit) = age.split_at(age.len() - 1);
        let unit = match unit {
            "m" => 1,
            "h" => 60,
            _ => 24 * 60,
        };
        bank.memories.push(Saved {
            minutes_ago: n.parse::<i64>().expect("age") * unit,
            kind,
            about: about.split(", ").map(str::trim).filter(|a| *a != "-").collect(),
            text,
        });
    }
    out
}

fn call(engine: &Engine, session: Option<&str>, method: &str, input: Value) -> Value {
    let meta = match (method, session) {
        ("AgentCreate", _) => json!({}),
        (_, Some(s)) => json!({"agent": "bank", "session": {"id": s}}),
        _ => json!({"agent": "bank"}),
    };
    let request = json!({"meta": meta, "input": input}).to_string();
    let out = engine.handle_json(&Caller::admin("adm"), method, &request).to_amp_json().to_value();
    assert!(out["error"].is_null(), "{method}: {out}");
    out["data"].clone()
}

/// The bank as it is now, each memory saved at its age.
fn fill(bank: &Bank, models: impl FnOnce(Engine) -> Engine, verify: bool) -> Engine {
    let mut cfg = EngineConfig::default();
    cfg.recall.verify_on_read = verify;
    cfg.recall.deadline_ms = 2_000;
    let start = bank.memories.iter().map(|m| m.minutes_ago).max().unwrap_or(0) + 1;
    let clock = Arc::new(VirtualClock::new(NOW - start * MINUTE));
    let backend = Arc::new(MemoryBackend::new());
    let engine = models(Engine::open(cfg, backend, clock.clone(), Arc::new(SeqIds::new(5))));
    call(&engine, None, "AgentCreate", json!({"agent_id": "bank", "display_name": bank.name}));
    let mut left = start;
    for m in &bank.memories {
        clock.advance((left - m.minutes_ago) * MINUTE).unwrap();
        left = m.minutes_ago;
        call(&engine, None, "Remember", json!({"kind": m.kind, "text": m.text, "about": m.about}));
        agent_memory_core::pipeline::run_pending(&engine, &"bank".to_string(), true).unwrap();
    }
    clock.advance(left * MINUTE).unwrap();
    engine
}

/// The place of the wanted memory in the answer, from 1.
fn place(answer: &Value, text: &str) -> Option<usize> {
    let memories = answer["memories"].as_array()?;
    memories.iter().position(|m| m["text"] == text).map(|i| i + 1)
}

#[test]
#[ignore = "needs the real models"]
fn the_right_memory_comes_first() {
    let split = std::env::var("SPLIT").unwrap_or_else(|_| "dev".into());
    let data = match split.as_str() {
        "held" => include_str!("data/small-banks/held.txt"),
        _ => include_str!("data/small-banks/dev.txt"),
    };
    let show = std::env::var("SHOW").is_ok();
    let embedder = agent_memory_testkit::load_embedder().unwrap().expect("AGENT_MEMORY_MODEL_DIR");
    let verifier = agent_memory_testkit::load_verifier().unwrap().expect("AGENT_MEMORY_VERIFIER_DIR");
    for (verify, session) in [(false, None), (false, Some("s1")), (true, None)] {
        let (mut known, mut first, mut found, mut reciprocal, mut open, mut claimed) = (0, 0, 0, 0.0, 0, 0);
        for bank in banks(data) {
            let engine = fill(&bank, |e| e.with_embedder(embedder.clone()).with_verifier(verifier.clone()), verify);
            for (question, answer) in &bank.questions {
                let out = call(&engine, session, "Recall", json!({"query": question}));
                let Some(i) = *answer else {
                    open += 1;
                    let wrong = out["answer_status"] != "abstain";
                    claimed += u32::from(wrong);
                    if show && verify && wrong {
                        println!("   answered: {question}");
                    }
                    continue;
                };
                known += 1;
                let at = place(&out, bank.memories[i].text);
                found += u32::from(at.is_some());
                first += u32::from(at == Some(1));
                reciprocal += at.map_or(0.0, |p| 1.0 / p as f64);
                if show && at != Some(1) {
                    println!("   place {at:?}: {question}");
                }
            }
        }
        println!(
            "{split} checked {verify:<5} one session {:<5} first {first}/{known}  found {found}  MRR {:.3}  no answer known, but answered {claimed}/{open}",
            session.is_some(),
            reciprocal / f64::from(known),
        );
    }
}
