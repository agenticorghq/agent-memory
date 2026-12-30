//! Two memories answer one question. Which one holds, or do both?
//!
//! `data/which-holds/{dev,held}.txt` has small banks for this: real changes, facts that add to each other, newer
//! memories that are less exact, meant in jest, about somebody else or about earlier, and disputes. This writes
//! what a recall says about each, for agents that answer from it. `dev` is for choosing the words of the last line,
//! `held` for judging them once.
//!
//! `AGENT_MEMORY_MODEL_DIR=.. AGENT_MEMORY_VERIFIER_DIR=.. AGENT_MEMORY_DEEP_VERIFIER_DIR=.. OUT=<file> [SPLIT=held]
//! cargo test --release -p agent-memory-testkit --test which_holds -- --ignored --nocapture`
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::Arc;

use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_store_memory::MemoryBackend;
use serde_json::{json, Value};

const NOW: i64 = 1_760_000_000_000; // 2025-10-09
const DAY: i64 = 86_400_000;

struct Case<'a> {
    kind: &'a str,
    name: &'a str,
    /// Days ago, kind, text. The oldest first.
    told: Vec<(i64, &'a str, &'a str)>,
    question: &'a str,
    right: &'a str,
}

fn cases(data: &str) -> Vec<Case<'_>> {
    let mut out = Vec::new();
    let mut now: Option<Case> = None;
    for line in data.lines() {
        if let Some(head) = line.strip_prefix("# ") {
            let (kind, name) = head.split_once(": ").expect("kind: name");
            now = Some(Case {
                kind,
                name,
                told: vec![],
                question: "",
                right: "",
            });
        } else if let Some(asked) = line.strip_prefix("? ") {
            let mut case = now.take().expect("a case has a name");
            (case.question, case.right) = asked.split_once(" => ").expect("question => what is right");
            out.push(case);
        } else {
            let [age, kind, _, text] = line.splitn(4, " | ").collect::<Vec<_>>()[..] else {
                panic!("four parts expected: {line}")
            };
            let days = age.strip_suffix('d').and_then(|n| n.parse().ok()).expect("days");
            now.as_mut().expect("a case has a name").told.push((days, kind, text));
        }
    }
    out
}

fn call(engine: &Engine, method: &str, input: Value) -> Value {
    let meta = if method == "AgentCreate" {
        json!({})
    } else {
        json!({"agent": "bank", "render": "text"})
    };
    let request = json!({"meta": meta, "input": input}).to_string();
    let out = engine.handle_json(&Caller::admin("adm"), method, &request).to_amp_json().to_value();
    assert!(out["error"].is_null(), "{method}: {out}");
    out["data"].clone()
}

#[test]
fn the_banks_can_be_read() {
    for data in [include_str!("data/which-holds/dev.txt"), include_str!("data/which-holds/held.txt")] {
        for case in cases(data) {
            assert!(case.told.len() > 1 && !case.right.is_empty(), "{}", case.name);
            assert!(case.told.windows(2).all(|w| w[0].0 > w[1].0), "{}: the oldest first", case.name);
        }
    }
}

#[test]
#[ignore = "needs the real models, and agents that read what it writes"]
fn what_a_recall_says() {
    let data = match std::env::var("SPLIT").as_deref() {
        Ok("held") => include_str!("data/which-holds/held.txt"),
        _ => include_str!("data/which-holds/dev.txt"),
    };
    let embedder = agent_memory_testkit::load_embedder().unwrap().expect("AGENT_MEMORY_MODEL_DIR");
    let verifier = agent_memory_testkit::load_verifier().unwrap().expect("AGENT_MEMORY_VERIFIER_DIR");
    let mut lines: BTreeMap<(&str, String), usize> = BTreeMap::new();
    let mut written = String::new();
    for case in cases(data) {
        let mut cfg = EngineConfig::default();
        cfg.recall.verify_on_read = true;
        cfg.recall.deadline_ms = 5_000;
        let mut left = case.told[0].0 + 1;
        let clock = Arc::new(VirtualClock::new(NOW - left * DAY));
        let engine = Engine::open(cfg, Arc::new(MemoryBackend::new()), clock.clone(), Arc::new(SeqIds::new(5)))
            .with_embedder(embedder.clone())
            .with_verifier(verifier.clone());
        call(&engine, "AgentCreate", json!({"agent_id": "bank", "display_name": "bank"}));
        let mut refs = Vec::new();
        for (days, kind, text) in &case.told {
            clock.advance((left - days) * DAY).unwrap();
            left = *days;
            let saved = call(&engine, "Remember", json!({"kind": kind, "text": text}));
            refs.push(saved["written"][0]["ref"].clone());
            agent_memory_core::pipeline::run_pending(&engine, &"bank".to_string(), true).unwrap();
        }
        clock.advance(left * DAY).unwrap();
        let out = call(&engine, "Recall", json!({"query": case.question}));
        let text = out["text"].as_str().unwrap_or_default();
        let said: String = text
            .lines()
            .last()
            .unwrap_or_default()
            .chars()
            .take_while(|c| c.is_uppercase() || *c == ' ')
            .collect();
        *lines.entry((case.kind, said.trim().to_string())).or_default() += 1;
        let row = json!({
            "kind": case.kind, "name": case.name, "question": case.question, "right": case.right, "text": text, "refs": refs,
            "told": case.told.iter().map(|t| json!([t.0, t.2])).collect::<Vec<_>>(),
        });
        written += &format!("{row}\n");
    }
    for ((kind, said), n) in lines {
        println!("{kind:8} {n:3} {said}");
    }
    if let Ok(file) = std::env::var("OUT") {
        std::fs::write(file, written).unwrap();
    }
}
