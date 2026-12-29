//! Is a fact that somebody told about themselves ("I take the bus") found by their name, and kept apart from
//! what the others said about themselves?
//!
//! `data/speakers/{dev,held}.txt` holds what several people told one agent, in conversations that say who
//! speaks, with questions by name. Many ask for something that only somebody else has told (`=> -`): nothing
//! answers those. In some banks things change: `=` stays current, `x` is outdated at the end. `dev` may be
//! used to choose between versions, `held` is for judging the finished one.
//!
//! `AGENT_MEMORY_MODEL_DIR=.. AGENT_MEMORY_VERIFIER_DIR=.. AGENT_MEMORY_CURATOR_DIR=.. [SHOW=1] [SPLIT=dev|held]
//! cargo test --release -p agent-memory-testkit --test speakers -- --ignored --nocapture`
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::pipeline::{distill, run_pending};
use agent_memory_core::ports::{Clock, SeqIds, VirtualClock};
use agent_memory_core::storage::{MemRid, Memory};
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_store_memory::MemoryBackend;
use serde_json::{json, Value};

const T0: i64 = 1_760_000_000_000;
const BANK: &str = "bank";

#[derive(Default)]
struct Bank<'a> {
    name: &'a str,
    /// Turns of `(speaker, text)`.
    conversations: Vec<Vec<(&'a str, &'a str)>>,
    /// A question and words of the memory that answers it.
    questions: Vec<(&'a str, Option<&'a str>)>,
    current: Vec<&'a str>,
    outdated: Vec<&'a str>,
}

fn banks(data: &str) -> Vec<Bank<'_>> {
    let mut out: Vec<Bank> = Vec::new();
    let mut open = false;
    for line in data.lines() {
        if let Some(name) = line.strip_prefix("# ") {
            out.push(Bank {
                name,
                ..Default::default()
            });
            open = false;
            continue;
        }
        let bank = out.last_mut().expect("a bank has a name");
        if line.is_empty() {
            open = false;
        } else if let Some(q) = line.strip_prefix("? ") {
            let (question, answer) = q.split_once(" => ").expect("question => words");
            bank.questions.push((question, Some(answer).filter(|a| *a != "-")));
        } else if let Some(words) = line.strip_prefix("= ") {
            bank.current.push(words);
        } else if let Some(words) = line.strip_prefix("x ") {
            bank.outdated.push(words);
        } else {
            let turn = line.split_once(": ").expect("speaker: text");
            if !open {
                bank.conversations.push(vec![]);
            }
            open = true;
            bank.conversations.last_mut().unwrap().push(turn);
        }
    }
    out
}

fn call(engine: &Engine, caller: &Caller, method: &str, session: Option<&str>, input: Value) -> Value {
    let meta = match (method, session) {
        ("AgentCreate", _) => json!({}),
        (_, Some(s)) => json!({"agent": BANK, "session": {"id": s}}),
        _ => json!({"agent": BANK}),
    };
    let request = json!({"meta": meta, "input": input}).to_string();
    let out = engine.handle_json(caller, method, &request).to_amp_json().to_value();
    assert!(out["error"].is_null(), "{method}: {out}");
    out["data"].clone()
}

fn rows(engine: &Engine) -> Vec<Memory> {
    let store = engine.store(BANK).unwrap().unwrap();
    let txn = store.read().unwrap();
    txn.memories(&(1..500).map(MemRid).collect::<Vec<_>>()).unwrap()
}

/// Tells the agent everything, one conversation an hour, as an agent's own connection does.
fn tell(engine: &Engine, clock: &VirtualClock, bank: &Bank) {
    let agent = BANK.to_string();
    let hook = Caller::agent(BANK, "dev");
    for (i, turns) in bank.conversations.iter().enumerate() {
        let messages: Vec<Value> = turns
            .iter()
            .map(|(who, text)| match *who {
                "agent" => json!({"role": "assistant", "text": text}),
                name => json!({"role": "user", "text": text, "author": {"name": name, "kind": "person"}}),
            })
            .collect();
        let session = format!("s{i}");
        call(
            engine,
            &hook,
            "Capture",
            Some(&session),
            json!({"events": [{"episode": {"messages": messages}}]}),
        );
        distill::distill_pending(engine, &agent).unwrap();
        run_pending(engine, &agent, true).unwrap();
        clock.advance(3_600_000).unwrap();
    }
}

#[test]
#[ignore = "requires AGENT_MEMORY_MODEL_DIR, AGENT_MEMORY_VERIFIER_DIR and AGENT_MEMORY_CURATOR_DIR"]
fn a_fact_is_found_by_the_name_of_who_told_it() {
    let split = std::env::var("SPLIT").unwrap_or_else(|_| "dev".into());
    let data = match split.as_str() {
        "held" => include_str!("data/speakers/held.txt"),
        _ => include_str!("data/speakers/dev.txt"),
    };
    let show = std::env::var_os("SHOW").is_some();
    let embedder = agent_memory_testkit::load_embedder().unwrap().expect("AGENT_MEMORY_MODEL_DIR");
    let verifier = agent_memory_testkit::load_verifier().unwrap().expect("AGENT_MEMORY_VERIFIER_DIR");
    let curator = agent_memory_testkit::load_curator().unwrap().expect("AGENT_MEMORY_CURATOR_DIR");
    let (mut current, mut kept, mut outdated, mut closed, mut conflicts) = (0, 0, 0, 0, 0);
    // Without and with the answer check: first, found, said to be known, known; answered, not known.
    let mut score = [[0; 6]; 2];
    for bank in banks(data) {
        let clock = Arc::new(VirtualClock::new(T0));
        let mut cfg = EngineConfig {
            extract_jobs: true,
            ..Default::default()
        };
        cfg.recall.deadline_ms = 5_000;
        let backend = Arc::new(MemoryBackend::new());
        let open = |verify: bool| {
            let mut cfg = cfg.clone();
            cfg.recall.verify_on_read = verify;
            Engine::open(cfg, backend.clone(), clock.clone(), Arc::new(SeqIds::new(5 + u64::from(verify))))
                .with_embedder(embedder.clone())
                .with_verifier(verifier.clone())
                .with_curator(curator.clone())
        };
        let engine = open(true);
        let admin = Caller::admin("adm");
        call(
            &engine,
            &admin,
            "AgentCreate",
            None,
            json!({"agent_id": BANK, "display_name": "Helper"}),
        );
        tell(&engine, &clock, &bank);

        let now = clock.now_ms();
        let live: Vec<Memory> = rows(&engine)
            .into_iter()
            .filter(|m| m.valid_at(now) && m.retired_at.is_none())
            .collect();
        let holds = |words: &&&str| live.iter().any(|m| m.text.contains(**words));
        current += bank.current.len();
        kept += bank.current.iter().filter(holds).count();
        outdated += bank.outdated.len();
        closed += bank.outdated.len() - bank.outdated.iter().filter(holds).count();
        {
            let store = engine.store(BANK).unwrap().unwrap();
            let txn = store.read().unwrap();
            let rids: Vec<MemRid> = live.iter().map(|m| m.rid).collect();
            use agent_memory_core::storage::{Direction, LinkType};
            for l in txn.links(&rids, Direction::Out, Some(&[LinkType::Contradicts]), 64).unwrap() {
                let text = |r| live.iter().find(|m| m.rid == r).map(|m| m.text.as_str());
                if let (true, Some(a), Some(b)) = (l.from < l.to, text(l.from), text(l.to)) {
                    conflicts += 1;
                    if show {
                        println!("   conflict: {a} | {b}");
                    }
                }
            }
        }
        if show {
            println!(
                "# {}: {} memories of {} conversations",
                bank.name,
                live.len(),
                bank.conversations.len()
            );
            for words in bank.current.iter().filter(|w| !holds(w)) {
                println!("   lost: {words}");
            }
            for words in bank.outdated.iter().filter(holds) {
                println!("   still current: {words}");
            }
        }
        for (verify, s) in [(false, 0), (true, 1)] {
            let unchecked;
            let engine = if verify {
                &engine
            } else {
                unchecked = open(false);
                &unchecked
            };
            for (question, answer) in &bank.questions {
                let out = call(engine, &admin, "Recall", None, json!({"query": question}));
                let memories = out["memories"].as_array().cloned().unwrap_or_default();
                let texts: Vec<&str> = memories.iter().filter_map(|m| m["text"].as_str()).collect();
                let status = out["answer_status"].as_str().unwrap_or("unchecked").to_string();
                let s = &mut score[s];
                let ok = match answer {
                    Some(words) => {
                        let place = texts.iter().position(|t| t.contains(words));
                        let known = !["abstain", "unchecked"].contains(&status.as_str());
                        s[0] += usize::from(place == Some(0));
                        s[1] += usize::from(place.is_some());
                        s[2] += usize::from(place == Some(0) && status == "answerable");
                        s[3] += 1;
                        place == Some(0) && (known || !verify)
                    }
                    None => {
                        s[4] += usize::from(status != "abstain");
                        s[5] += 1;
                        status == "abstain" || !verify
                    }
                };
                if show && !ok {
                    println!("   check {verify}, {status}: {question} => {answer:?} | {:?}", texts.first());
                }
            }
        }
    }
    println!("{split}: still true and current {kept}/{current}, outdated and closed {closed}/{outdated}, conflicts {conflicts}");
    for (s, name) in score.iter().zip(["check off", "check on "]) {
        println!(
            "{split} {name}: first {}/{} found {} first and answerable {} | not known, but answered {}/{}",
            s[0], s[3], s[1], s[2], s[4], s[5]
        );
    }
}
