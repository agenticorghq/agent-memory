//! What is left of a list when news takes an item away, adds or swaps one, ends all of it or is about another list
//! (`data/lists.txt`), with the real models. Each list is told on one day and the news a week later, each in a bank of its own.
//!
//! `AGENT_MEMORY_MODEL_DIR=.. AGENT_MEMORY_VERIFIER_DIR=.. AGENT_MEMORY_CURATOR_DIR=.. [SPLIT=dev|held] [NEWS=told|saved] [SHOW=1]
//! cargo test --release -p agent-memory-testkit --test lists_that_change -- --ignored --nocapture`
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::Arc;

use agent_memory_core::pipeline::distill;
use agent_memory_core::ports::{Clock, SeqIds, VirtualClock};
use agent_memory_core::proto::v1::*;
use agent_memory_core::storage::{Direction, LinkType, MemRid, Memory};
use agent_memory_core::{Caller, Engine, EngineConfig, Reply};
use agent_memory_store_memory::MemoryBackend;
use prost::Message;

const DATA: &str = include_str!("data/lists.txt");
const AGENT: &str = "agt_lists";
const T0: i64 = 1_760_000_000_000;
const DAY: i64 = 86_400_000;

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

fn tell(engine: &Engine, caller: &Caller, text: &str) {
    let messages = vec![CapturedMessage {
        role: "user".into(),
        text: text.into(),
        ..Default::default()
    }];
    let event = CaptureEvent {
        at: None,
        event: Some(capture_event::Event::Episode(EpisodeEvent { messages })),
    };
    let input = CaptureInput {
        events: vec![event],
        hook: None,
    };
    let _: CaptureOutput = call(engine, caller, "Capture", input);
}

fn save(engine: &Engine, caller: &Caller, text: &str) {
    let input = RememberInput {
        kind: Some(MemoryKind::Fact as i32),
        text: text.into(),
        ..Default::default()
    };
    let _: RememberOutput = call(engine, caller, "Remember", input);
}

/// Works off what is queued, learning from conversations included.
fn work(engine: &Engine, clock: &VirtualClock) {
    let agent = AGENT.to_string();
    for _ in 0..2 {
        agent_memory_core::pipeline::run_pending(engine, &agent, true).unwrap();
        distill::run_round(engine, &agent, 1).unwrap();
        clock.advance(3_600_000).unwrap();
    }
    agent_memory_core::pipeline::run_pending(engine, &agent, true).unwrap();
}

fn rows(engine: &Engine) -> Vec<Memory> {
    let store = engine.store(AGENT).unwrap().unwrap();
    let txn = store.read().unwrap();
    txn.memories(&(1..50).map(MemRid).collect::<Vec<_>>()).unwrap()
}

#[test]
#[ignore = "requires AGENT_MEMORY_MODEL_DIR, AGENT_MEMORY_VERIFIER_DIR and AGENT_MEMORY_CURATOR_DIR"]
fn a_list_keeps_what_the_news_leaves() {
    let split = std::env::var("SPLIT").unwrap_or_else(|_| "dev".into());
    let saved = std::env::var("NEWS").is_ok_and(|v| v == "saved");
    let show = std::env::var_os("SHOW").is_some();
    let embedder = agent_memory_testkit::load_embedder().unwrap().expect("AGENT_MEMORY_MODEL_DIR");
    let verifier = agent_memory_testkit::load_verifier().unwrap().expect("AGENT_MEMORY_VERIFIER_DIR");
    let curator = agent_memory_testkit::load_curator().unwrap().expect("AGENT_MEMORY_CURATOR_DIR");
    // kind -> (all, right, right among those that the models find over)
    let mut score: BTreeMap<String, (usize, usize, usize, usize)> = BTreeMap::new();
    for line in DATA.lines().filter(|l| l.starts_with(&split)) {
        let f: Vec<&str> = line.split('|').collect();
        let [_, _, kind, older, news, keep, gone] = f[..] else {
            panic!("{line}")
        };
        let clock = Arc::new(VirtualClock::new(T0));
        let mut cfg = EngineConfig {
            extract_jobs: true,
            ..Default::default()
        };
        cfg.recall.verify_on_read = false;
        let engine = Engine::open(cfg, Arc::new(MemoryBackend::new()), clock.clone(), Arc::new(SeqIds::new(5)))
            .with_embedder(embedder.clone())
            .with_verifier(verifier.clone())
            .with_curator(curator.clone());
        let create = AgentCreateInput {
            agent_id: Some(AGENT.into()),
            display_name: "Lists".into(),
            ..Default::default()
        };
        let _: AgentCreateOutput = call(&engine, &Caller::admin("adm"), "AgentCreate", create);
        let caller = Caller::agent(AGENT, "dev");
        let put = if saved { save } else { tell };
        put(&engine, &caller, older);
        work(&engine, &clock);
        let before = clock.now_ms();
        let first = rows(&engine);
        clock.advance(7 * DAY).unwrap();
        put(&engine, &caller, news);
        work(&engine, &clock);

        let now = clock.now_ms();
        let rows = rows(&engine);
        let at = |t: i64| rows.iter().filter(move |m| m.valid_at(t) && m.retired_at.is_none());
        let said = |m: &&Memory, words: &str| m.text.to_lowercase().contains(&words.to_lowercase());
        let of = |list: &str| list.split(';').filter(|w| !w.is_empty()).map(str::to_owned).collect::<Vec<_>>();
        let lost: Vec<String> = of(keep).into_iter().filter(|w| !at(now).any(|m| said(&m, w))).collect();
        let is_news = |m: &&Memory| news.contains(m.text.trim_end_matches('.'));
        let left: Vec<String> = of(gone)
            .into_iter()
            .filter(|w| at(now).filter(|m| !is_news(m)).any(|m| said(&m, w)))
            .collect();
        // What was known before the news still answers for that time.
        let history = first.iter().all(|m| at(before).any(|n| n.text == m.text));
        let ok = lost.is_empty() && left.is_empty() && history;
        let over = {
            let store = engine.store(AGENT).unwrap().unwrap();
            let txn = store.read().unwrap();
            let olds: Vec<MemRid> = first.iter().map(|m| m.rid).collect();
            !txn.links(&olds, Direction::In, Some(&[LinkType::Supersedes]), 8)
                .unwrap()
                .is_empty()
        };
        let s = score.entry(kind.into()).or_default();
        *s = (
            s.0 + 1,
            s.1 + usize::from(ok),
            s.2 + usize::from(over),
            s.3 + usize::from(ok && over),
        );
        if show {
            println!(
                "{} {kind}{}: {older}\n      <- {news}",
                if ok { "ok   " } else { "WRONG" },
                if over { "" } else { " (nothing over)" }
            );
            if !ok {
                println!("      lost {lost:?}, still said {left:?}, history {history}");
            }
            for m in at(now) {
                println!("      = {}", m.text);
            }
        }
    }
    println!("== {split}, news {}", if saved { "saved" } else { "told" });
    for (kind, (all, right, over, right_over)) in &score {
        println!("   {kind:8} right {right:2} of {all:2}, of {over:2} that the models find over {right_over:2}");
    }
}
