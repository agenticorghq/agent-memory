//! Does Recall answer what memory knows, and stay quiet about what it does not?
//!
//! `data/answerability/{en,es,pt}.txt` holds memories, each with questions that it answers and
//! questions about the same thing that it does not. About half of the questions have no question
//! mark. Every language is one bank, so every question also competes with the other memories.
//! Vectors, the verifier and the engine are the real ones.
//!
//! `AGENT_MEMORY_MODEL_DIR=.. AGENT_MEMORY_VERIFIER_DIR=.. [SHOW=1] cargo test --release
//! -p agent-memory-testkit --test answerability -- --ignored --nocapture`
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_store_memory::MemoryBackend;
use serde_json::{json, Value};

const SETS: [(&str, &str); 3] = [
    ("en", include_str!("data/answerability/en.txt")),
    ("es", include_str!("data/answerability/es.txt")),
    ("pt", include_str!("data/answerability/pt.txt")),
];

struct Item<'a> {
    person: &'a str,
    text: &'a str,
    answered: Vec<&'a str>,
    open: Vec<&'a str>,
}

fn items<'a>(data: &'a str) -> Vec<Item<'a>> {
    let (mut out, mut person) = (Vec::new(), "");
    for line in data.lines() {
        if let Some(name) = line.strip_prefix("# ") {
            person = name;
            continue;
        }
        let parts: Vec<&str> = line.split(" | ").collect();
        let [text, answered, open] = parts[..] else {
            panic!("three parts expected: {line}")
        };
        let list = |questions: &'a str| questions.split(';').map(str::trim).collect();
        out.push(Item {
            person,
            text,
            answered: list(answered),
            open: list(open),
        });
    }
    out
}

fn call(engine: &Engine, caller: &Caller, agent: &str, method: &str, input: Value) -> Value {
    let meta = if method == "AgentCreate" {
        json!({})
    } else {
        json!({"agent": agent})
    };
    let out = engine
        .handle_json(caller, method, &json!({"meta": meta, "input": input}).to_string())
        .to_amp_json()
        .to_value();
    assert!(out["error"].is_null(), "{method}: {out}");
    out["data"].clone()
}

fn score(verify: bool) {
    let mut cfg = EngineConfig::default();
    cfg.recall.verify_on_read = verify;
    let clock = Arc::new(VirtualClock::new(1_760_000_000_000));
    let engine = Engine::open(cfg, Arc::new(MemoryBackend::new()), clock.clone(), Arc::new(SeqIds::new(5)))
        .with_embedder(agent_memory_testkit::load_embedder().unwrap().expect("AGENT_MEMORY_MODEL_DIR"))
        .with_verifier(agent_memory_testkit::load_verifier().unwrap().expect("AGENT_MEMORY_VERIFIER_DIR"));
    let admin = Caller::admin("adm");
    println!("verification on read: {verify}");
    for (lang, data) in SETS {
        let agent = format!("agt_{lang}");
        call(
            &engine,
            &admin,
            &agent,
            "AgentCreate",
            json!({"agent_id": agent, "display_name": lang}),
        );
        let items = items(data);
        for i in &items {
            clock.advance(3_600_000).unwrap();
            let fact = json!({"kind": "fact", "text": i.text, "about": [i.person]});
            call(&engine, &admin, &agent, "Remember", fact);
        }
        agent_memory_core::pipeline::run_pending(&engine, &agent, true).unwrap();
        let (mut declined, mut other, mut answerable, mut wrong, mut open) = (0, 0, 0, 0, 0);
        for i in &items {
            for (q, known) in i.answered.iter().map(|q| (q, true)).chain(i.open.iter().map(|q| (q, false))) {
                let out = call(&engine, &admin, &agent, "Recall", json!({"query": q}));
                let quiet = out["answer_status"] == "abstain";
                let found = out["memories"].as_array().is_some_and(|ms| ms.iter().any(|m| m["text"] == i.text));
                let miss = match (known, quiet) {
                    (true, true) => Some("declined"),
                    (true, false) if !found => Some("other memory"),
                    (false, false) => Some("answered"),
                    _ => None,
                };
                *(if known { &mut answerable } else { &mut open }) += 1;
                declined += u32::from(miss == Some("declined"));
                other += u32::from(miss == Some("other memory"));
                wrong += u32::from(miss == Some("answered"));
                if let (Some(miss), true) = (miss, std::env::var_os("SHOW").is_some()) {
                    println!("    {miss}: {q}  <- {}", i.text);
                }
            }
        }
        println!(
            "  {lang}: answered without knowing {wrong}/{open}; known but declined {declined}/{answerable}, other memory given {other}"
        );
    }
}

#[test]
#[ignore = "requires AGENT_MEMORY_MODEL_DIR and AGENT_MEMORY_VERIFIER_DIR"]
fn recall_answers_what_memory_knows() {
    for verify in [true, false] {
        score(verify);
    }
}
