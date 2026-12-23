//! Does Recall answer what memory knows, and stay quiet about what it does not?
//!
//! `data/answerability/{en,es,pt}.txt` holds memories, each with questions that it answers and
//! questions about the same thing that it does not. About half of the questions have no question
//! mark. Every language is one bank, so every question also competes with the other memories.
//! Vectors, the verifier and the engine are the real ones.
//!
//! `data/across/{dev,sealed}.txt` asks each question in three languages, so that a question in another
//! language than the memory can be compared with the same one in the memory's language. `dev` may be
//! read and used to choose between versions. `sealed` is for judging a finished one, so its misses
//! are never shown.
//!
//! `AGENT_MEMORY_MODEL_DIR=.. AGENT_MEMORY_VERIFIER_DIR=.. [SHOW=1] [SPLIT=dev|sealed] cargo test --release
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

/// An engine with the real models, and its clock.
fn open_engine(verify: bool) -> (Engine, Arc<VirtualClock>) {
    let mut cfg = EngineConfig::default();
    cfg.recall.verify_on_read = verify;
    let clock = Arc::new(VirtualClock::new(1_760_000_000_000));
    let engine = Engine::open(cfg, Arc::new(MemoryBackend::new()), clock.clone(), Arc::new(SeqIds::new(5)))
        .with_embedder(agent_memory_testkit::load_embedder().unwrap().expect("AGENT_MEMORY_MODEL_DIR"))
        .with_verifier(agent_memory_testkit::load_verifier().unwrap().expect("AGENT_MEMORY_VERIFIER_DIR"));
    println!("verification on read: {verify}");
    (engine, clock)
}

/// Makes the agent, with one memory for each person and text.
fn remember<'a>(engine: &Engine, clock: &VirtualClock, agent: &str, facts: impl Iterator<Item = (&'a str, &'a str)>) {
    let admin = Caller::admin("adm");
    let new = json!({"agent_id": agent, "display_name": agent});
    call(engine, &admin, agent, "AgentCreate", new);
    for (person, text) in facts {
        clock.advance(3_600_000).unwrap();
        let fact = json!({"kind": "fact", "text": text, "about": [person]});
        call(engine, &admin, agent, "Remember", fact);
    }
    agent_memory_core::pipeline::run_pending(engine, &agent.to_string(), true).unwrap();
}

#[derive(Default)]
struct Tally {
    declined: u32,
    other: u32,
    answerable: u32,
    wrong: u32,
    open: u32,
}

impl Tally {
    /// Asks the question, which `text` answers if `known`. Returns what went wrong.
    fn ask(&mut self, engine: &Engine, agent: &str, q: &str, text: &str, known: bool) -> Option<&'static str> {
        let out = call(engine, &Caller::admin("adm"), agent, "Recall", json!({"query": q}));
        let quiet = out["answer_status"] == "abstain";
        let found = out["memories"].as_array().is_some_and(|ms| ms.iter().any(|m| m["text"] == text));
        *(if known { &mut self.answerable } else { &mut self.open }) += 1;
        let (miss, count) = match (known, quiet) {
            (true, true) => ("declined", &mut self.declined),
            (true, false) if !found => ("other memory", &mut self.other),
            (false, false) => ("answered", &mut self.wrong),
            _ => return None,
        };
        *count += 1;
        Some(miss)
    }
}

impl std::fmt::Display for Tally {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Tally {
            declined,
            other,
            answerable,
            wrong,
            open,
        } = self;
        write!(
            f,
            "answered without knowing {wrong}/{open}; known but declined {declined}/{answerable}, other memory given {other}"
        )
    }
}

fn score(verify: bool) {
    let (engine, clock) = open_engine(verify);
    for (lang, data) in SETS {
        let (agent, items, mut tally) = (format!("agt_{lang}"), items(data), Tally::default());
        remember(&engine, &clock, &agent, items.iter().map(|i| (i.person, i.text)));
        for i in &items {
            for (q, known) in i.answered.iter().map(|q| (q, true)).chain(i.open.iter().map(|q| (q, false))) {
                if let (Some(miss), true) = (tally.ask(&engine, &agent, q, i.text, known), std::env::var_os("SHOW").is_some()) {
                    println!("    {miss}: {q}  <- {}", i.text);
                }
            }
        }
        println!("  {lang}: {tally}");
    }
}

#[test]
#[ignore = "requires AGENT_MEMORY_MODEL_DIR and AGENT_MEMORY_VERIFIER_DIR"]
fn recall_answers_what_memory_knows() {
    for verify in [true, false] {
        score(verify);
    }
}

const LANGS: [&str; 3] = ["en", "es", "pt"];

/// A memory, and its questions in the order of [`LANGS`] with whether it answers them.
struct Across<'a> {
    person: &'a str,
    lang: &'a str,
    text: &'a str,
    questions: Vec<(bool, Vec<&'a str>)>,
}

/// `# person`, then `language | memory`, then `+` (answered) or `-` (not answered) with a question in three languages.
fn across(data: &str) -> Vec<Across<'_>> {
    let (mut out, mut person) = (Vec::<Across>::new(), "");
    for line in data.lines() {
        if let Some(name) = line.strip_prefix("# ") {
            person = name;
        } else if let Some(questions) = line.strip_prefix("+ ").or(line.strip_prefix("- ")) {
            let asked: Vec<&str> = questions.split(" | ").collect();
            assert_eq!(asked.len(), LANGS.len(), "{line}");
            out.last_mut().unwrap().questions.push((line.starts_with('+'), asked));
        } else {
            let (lang, text) = line.split_once(" | ").unwrap();
            out.push(Across {
                person,
                lang,
                text,
                questions: Vec::new(),
            });
        }
    }
    out
}

fn score_across(verify: bool, sealed: bool) {
    let data = if sealed {
        include_str!("data/across/sealed.txt")
    } else {
        include_str!("data/across/dev.txt")
    };
    let (engine, clock) = open_engine(verify);
    let items = across(data);
    for stored in LANGS {
        let (agent, own) = (format!("agt_{stored}"), || items.iter().filter(|i| i.lang == stored));
        remember(&engine, &clock, &agent, own().map(|i| (i.person, i.text)));
        for (l, asked) in LANGS.iter().enumerate() {
            let mut tally = Tally::default();
            for i in own() {
                for (known, questions) in &i.questions {
                    let miss = tally.ask(&engine, &agent, questions[l], i.text, *known);
                    if let (Some(miss), true) = (miss, !sealed && std::env::var_os("SHOW").is_some()) {
                        println!("    {miss}: {}  <- {}", questions[l], i.text);
                    }
                }
            }
            println!("  memory {stored}, question {asked}: {tally}");
        }
    }
}

#[test]
#[ignore = "requires AGENT_MEMORY_MODEL_DIR and AGENT_MEMORY_VERIFIER_DIR"]
fn recall_answers_across_languages() {
    let sealed = std::env::var("SPLIT").is_ok_and(|s| s == "sealed");
    for verify in [true, false] {
        score_across(verify, sealed);
    }
}
