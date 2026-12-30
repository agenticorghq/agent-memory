//! Which wishes of a user stand at the start of the next conversation after weeks of talks, with the real models
//! (`data/standing-wishes-*.json`, [how they were written](../../../docs/plans/v2.2-standing-wishes.md)).
//!
//! `AGENT_MEMORY_MODEL_DIR=.. AGENT_MEMORY_VERIFIER_DIR=.. AGENT_MEMORY_CURATOR_DIR=.. [SPLIT=open|sealed] [SHOW=1]
//! [OUT=<folder for the text of each context>] [STORES=<empty folder for the banks>] cargo test --release -p agent-memory-testkit --test
//! standing_wishes_learned -- --ignored --nocapture`
#![forbid(unsafe_code)]

use std::path::Path;
use std::sync::{Arc, Mutex};

use agent_memory_core::pipeline::{distill, run_pending};
use agent_memory_core::ports::{Clock, Embedder, MemoryCurator, SeqIds, Verifier, VirtualClock};
use agent_memory_core::proto::v1::*;
use agent_memory_core::storage::Backend;
use agent_memory_core::text::estimate_tokens;
use agent_memory_core::{Caller, Engine, EngineConfig, Reply};
use agent_memory_proto::time::parse_ms;
use agent_memory_store_memory::MemoryBackend;
use agent_memory_store_sqlite::{SqliteBackend, SqliteConfig};
use prost::Message;
use serde_json::Value;

const AGENT: &str = "agt_wishes";

struct Models {
    embedder: Arc<dyn Embedder>,
    verifier: Arc<dyn Verifier>,
    curator: Arc<dyn MemoryCurator>,
}

fn call<I: Message, O: Message + Default>(engine: &Engine, caller: &Caller, method: &str, input: I) -> O {
    let meta = RequestMeta {
        agent: AGENT.into(),
        ..Default::default()
    };
    let mut b = Vec::new();
    prost::encoding::message::encode(1, &meta, &mut b);
    prost::encoding::message::encode(2, &input, &mut b);
    let r: Reply = engine.handle(caller, method, &b);
    assert!(r.ok(), "{method} failed: {:?}", r.raw().error);
    O::decode(r.raw().data.unwrap_or_default().as_slice()).unwrap()
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}

fn list<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v[key].as_array().map(Vec::as_slice).unwrap_or_default()
}

/// The start of a conversation the week after the last talk of the bank.
fn context_after(bank: &Value, models: &Models) -> String {
    let start = |day: &str| parse_ms(&format!("{day}T09:00:00Z")).unwrap();
    let talks = list(bank, "talks");
    let clock = Arc::new(VirtualClock::new(start(text(&talks[0], "day")) - 3_600_000));
    let backend: Arc<dyn Backend> = match std::env::var_os("STORES") {
        Some(dir) => Arc::new(SqliteBackend::open(SqliteConfig::new(Path::new(&dir).join(text(bank, "bank")))).unwrap()),
        None => Arc::new(MemoryBackend::new()),
    };
    let mut cfg = EngineConfig {
        extract_jobs: true,
        ..Default::default()
    };
    cfg.recall.verify_on_read = false;
    let engine = Engine::open(cfg, backend, clock.clone(), Arc::new(SeqIds::new(5)))
        .with_embedder(models.embedder.clone())
        .with_verifier(models.verifier.clone())
        .with_curator(models.curator.clone());
    let create = AgentCreateInput {
        agent_id: Some(AGENT.into()),
        display_name: "Wishes".into(),
        ..Default::default()
    };
    let _: AgentCreateOutput = call(&engine, &Caller::admin("adm"), "AgentCreate", create);
    let (caller, agent) = (Caller::agent(AGENT, "dev"), AGENT.to_string());
    for talk in talks {
        clock.advance((start(text(talk, "day")) - clock.now_ms()).max(0)).unwrap();
        let messages = list(talk, "turns").iter().map(|t| CapturedMessage {
            role: text(t, "role").into(),
            text: text(t, "text").into(),
            author: t["who"].as_str().map(|name| Author {
                name: name.into(),
                kind: "person".into(),
                ..Default::default()
            }),
            ..Default::default()
        });
        let episode = EpisodeEvent {
            messages: messages.collect(),
        };
        let event = CaptureEvent {
            at: None,
            event: Some(capture_event::Event::Episode(episode)),
        };
        let input = CaptureInput {
            events: vec![event],
            hook: None,
        };
        let _: CaptureOutput = call(&engine, &caller, "Capture", input);
        run_pending(&engine, &agent, true).unwrap();
        distill::distill_pending(&engine, &agent).unwrap();
        clock.advance(3_600_000).unwrap();
        run_pending(&engine, &agent, true).unwrap();
    }
    clock.advance(7 * 86_400_000).unwrap();
    let context: ContextOutput = call(&engine, &caller, "Context", ContextInput::default());
    context.pinned.and_then(|p| p.text).unwrap_or_default()
}

#[derive(Default)]
struct Score {
    wishes: (usize, usize),
    /// Taken back or changed: how many are gone, and how many still stand without the news above them.
    over: (usize, usize, usize),
    news: (usize, usize),
    traps: (usize, usize),
    lines: usize,
    tokens: Vec<u32>,
}

fn score(bank: &Value, context: &str, show: bool, s: &mut Score) -> String {
    let flat = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ");
    let lines: Vec<String> = context.lines().filter(|l| l.starts_with("- m-")).map(flat).collect();
    let at = |words: &str| lines.iter().position(|l| l.contains(flat(words).trim_end_matches(['.', '!'])));
    let mut out = format!(
        "@ {} ({}), {} tokens\n",
        text(bank, "bank"),
        text(bank, "lang"),
        estimate_tokens(context)
    );
    let mut note = |mark: &str, words: &str| {
        if show {
            out.push_str(&format!("   {mark}: {words}\n"));
        }
    };
    for w in list(bank, "wishes") {
        let found = at(text(w, "words")).is_some();
        s.wishes = (s.wishes.0 + usize::from(found), s.wishes.1 + 1);
        if !found {
            note(&format!("missing ({})", text(w, "when")), text(w, "words"));
        }
    }
    for w in list(bank, "over") {
        let (old, new) = (at(text(w, "words")), at(text(w, "by")));
        s.over.2 += 1;
        s.over.0 += usize::from(old.is_none());
        s.news = (s.news.0 + usize::from(new.is_some()), s.news.1 + 1);
        if old.is_some_and(|old| new.is_none_or(|new| new > old)) {
            s.over.1 += 1;
            note("OVER, and stands alone", text(w, "words"));
        } else if old.is_some() {
            note("over, below its news", text(w, "words"));
        }
        if new.is_none() {
            note("news is missing", text(w, "by"));
        }
    }
    for t in list(bank, "traps") {
        let shown = at(text(t, "words")).is_some();
        s.traps = (s.traps.0 + usize::from(shown), s.traps.1 + 1);
        if shown {
            note(&format!("WRONG ({})", text(t, "why")), text(t, "words"));
        }
    }
    s.lines += lines.len();
    s.tokens.push(estimate_tokens(context));
    out
}

#[test]
#[ignore = "requires AGENT_MEMORY_MODEL_DIR, AGENT_MEMORY_VERIFIER_DIR and AGENT_MEMORY_CURATOR_DIR"]
fn the_next_conversation_starts_with_what_the_user_wants() {
    let split = std::env::var("SPLIT").unwrap_or_else(|_| "open".into());
    let show = std::env::var_os("SHOW").is_some();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/data/standing-wishes-{split}.json"));
    let banks: Vec<Value> = serde_json::from_slice(&std::fs::read(data).unwrap()).unwrap();
    let models = Models {
        embedder: agent_memory_testkit::load_embedder().unwrap().expect("AGENT_MEMORY_MODEL_DIR"),
        verifier: agent_memory_testkit::load_verifier().unwrap().expect("AGENT_MEMORY_VERIFIER_DIR"),
        curator: agent_memory_testkit::load_curator().unwrap().expect("AGENT_MEMORY_CURATOR_DIR"),
    };
    let next = Mutex::new(0..banks.len());
    let done = Mutex::new(vec![String::new(); banks.len()]);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| loop {
                let Some(i) = next.lock().unwrap().next() else { return };
                let context = context_after(&banks[i], &models);
                done.lock().unwrap()[i] = context;
            });
        }
    });
    let mut s = Score::default();
    for (bank, context) in banks.iter().zip(done.into_inner().unwrap()) {
        if let Some(dir) = std::env::var_os("OUT") {
            std::fs::write(Path::new(&dir).join(format!("{}.txt", text(bank, "bank"))), &context).unwrap();
        }
        print!("{}", score(bank, &context, show, &mut s));
    }
    s.tokens.sort_unstable();
    println!("== {split}: {} banks, {} lines", banks.len(), s.lines);
    println!("   wishes that hold, listed: {}/{}", s.wishes.0, s.wishes.1);
    println!("   over: {} of {} gone, {} stand without their news", s.over.0, s.over.2, s.over.1);
    println!("   what took them back, listed: {}/{}", s.news.0, s.news.1);
    println!("   no wish of the user, but listed: {}/{}", s.traps.0, s.traps.1);
    println!(
        "   tokens: median {}, most {}",
        s.tokens[s.tokens.len() / 2],
        s.tokens[s.tokens.len() - 1]
    );
}
