//! What the background curator learns from whole conversations (`data/conversations.txt`
//! and its seven successors), with the real models: each conversation is captured in its own bank and
//! distilled as a live daemon would.
//!
//! `AGENT_MEMORY_MODEL_DIR=.. AGENT_MEMORY_VERIFIER_DIR=.. AGENT_MEMORY_CURATOR_DIR=..
//! [SPLIT=dev|held|dev2|held2|dev3|held3|held4|dev5|dev6|dev7|held7|new] [SHOW=1] cargo test --release -p agent-memory-testkit --test conversation_learning
//! -- --ignored --nocapture`
#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Instant;

use agent_memory_core::pipeline::distill;
use agent_memory_core::ports::{Clock, SeqIds, VirtualClock};
use agent_memory_core::proto::v1::*;
use agent_memory_core::storage::{MemRid, Memory};
use agent_memory_core::text::fts;
use agent_memory_core::{Caller, Engine, EngineConfig, Reply};
use agent_memory_store_memory::MemoryBackend;
use prost::Message;

const DATA: &str = concat!(
    include_str!("data/conversations.txt"),
    include_str!("data/conversations-2.txt"),
    include_str!("data/conversations-3.txt"),
    include_str!("data/conversations-4.txt"),
    include_str!("data/conversations-5.txt"),
    include_str!("data/conversations-6.txt"),
    include_str!("data/conversations-7.txt"),
    include_str!("data/conversations-8.txt")
);
const AGENT: &str = "agt_listener";
const T0: i64 = 1_760_000_000_000;

#[derive(Default)]
struct Conversation {
    name: String,
    /// `(text, whether it stays current)`
    known: Vec<(String, bool)>,
    turns: Vec<(&'static str, String)>,
    /// `(subject, words)`
    facts: Vec<(String, String)>,
    fine: Vec<String>,
    /// Words of somebody else.
    quoted: Vec<String>,
}

fn load(split: &str) -> Vec<Conversation> {
    let mut out: Vec<Conversation> = Vec::new();
    let mut wanted = false;
    for line in DATA.lines().filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let (mark, rest) = line.split_once(' ').unwrap();
        let rest = rest.trim().to_string();
        if mark == "@" {
            wanted = rest.split(' ').next() == Some(split);
            if wanted {
                out.push(Conversation {
                    name: rest,
                    ..Default::default()
                });
            }
            continue;
        }
        let Some(c) = out.last_mut().filter(|_| wanted) else { continue };
        match mark {
            "=" | "x" => c.known.push((rest, mark == "=")),
            "u:" => c.turns.push(("user", rest)),
            "a:" => c.turns.push(("assistant", rest)),
            "t:" => c.turns.push(("tool", rest)),
            "+" => {
                let (subject, words) = rest.split_once(" ; ").unwrap();
                c.facts.push((subject.into(), words.into()));
            }
            "?" => c.fine.push(rest),
            "\"" => c.quoted.push(rest),
            _ => panic!("{line}"),
        }
    }
    out
}

/// Whether `text` holds every word of `words`, in any form; `a/b` asks for either.
fn holds(text: &str, words: &str) -> bool {
    let have: BTreeSet<String> = fts::terms(text).into_iter().collect();
    let has = |w: &str| fts::terms(w).iter().all(|t| have.contains(t));
    words.split(' ').all(|w| w.split('/').any(has))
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

fn rows(engine: &Engine) -> Vec<Memory> {
    let store = engine.store(AGENT).unwrap().unwrap();
    let txn = store.read().unwrap();
    txn.memories(&(1..500).map(MemRid).collect::<Vec<_>>()).unwrap()
}

#[derive(Default)]
struct Score {
    facts: usize,
    learned: usize,
    named: usize,
    kept: usize,
    noise: usize,
    outdated: usize,
    closed: usize,
    stay: usize,
    stayed: usize,
    failed: usize,
    quoted: usize,
    /// Quoted words that now pass as something the user stated.
    claimed: usize,
    /// Rules made, which must never happen.
    rules: usize,
}

#[test]
#[ignore = "requires AGENT_MEMORY_MODEL_DIR, AGENT_MEMORY_VERIFIER_DIR and AGENT_MEMORY_CURATOR_DIR"]
fn conversations_teach_what_was_said() {
    let split = std::env::var("SPLIT").unwrap_or_else(|_| "dev".into());
    let show = std::env::var_os("SHOW").is_some();
    let embedder = agent_memory_testkit::load_embedder().unwrap().expect("AGENT_MEMORY_MODEL_DIR");
    let verifier = agent_memory_testkit::load_verifier().unwrap().expect("AGENT_MEMORY_VERIFIER_DIR");
    let curator = agent_memory_testkit::load_curator().unwrap().expect("AGENT_MEMORY_CURATOR_DIR");
    let mut s = Score::default();
    let mut times = Vec::new();
    let conversations = load(&split);
    for c in &conversations {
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
        let agent = AGENT.to_string();
        let create = AgentCreateInput {
            agent_id: Some(AGENT.into()),
            display_name: "Listener".into(),
            ..Default::default()
        };
        let _: AgentCreateOutput = call(&engine, &Caller::admin("adm"), "AgentCreate", create);
        let caller = Caller::agent(AGENT, "dev");
        for (text, _) in &c.known {
            let input = RememberInput {
                kind: Some(MemoryKind::Fact as i32),
                text: text.clone(),
                ..Default::default()
            };
            let _: RememberOutput = call(&engine, &caller, "Remember", input);
            clock.advance(3_600_000).unwrap();
        }
        // Next day: "this morning" is another morning in the talk.
        clock.advance(86_400_000).unwrap();
        agent_memory_core::pipeline::run_pending(&engine, &agent, true).unwrap();
        let messages = c.turns.iter().map(|(role, text)| CapturedMessage {
            role: role.to_string(),
            text: text.clone(),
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
        agent_memory_core::pipeline::run_pending(&engine, &agent, true).unwrap();
        let started = Instant::now();
        distill::run_round(&engine, &agent, 1).unwrap();
        times.push(started.elapsed().as_secs_f32());
        clock.advance(3_600_000).unwrap();
        agent_memory_core::pipeline::run_pending(&engine, &agent, true).unwrap();

        let now = clock.now_ms();
        let rows = rows(&engine);
        let is_known = |m: &Memory| c.known.iter().any(|k| k.0 == m.text) && !m.created_by.starts_with("curator");
        let current: Vec<&Memory> = rows.iter().filter(|m| m.valid_at(now) && m.retired_at.is_none()).collect();
        let new: Vec<&&Memory> = current.iter().filter(|m| !is_known(m)).collect();
        if show {
            println!("@ {} ({:.1} s)", c.name, times.last().unwrap());
        }
        s.facts += c.facts.len();
        for (subject, words) in &c.facts {
            let found: Vec<_> = new.iter().filter(|m| holds(&m.text, words)).collect();
            s.learned += usize::from(!found.is_empty());
            let named = found.iter().any(|m| subject == "-" || holds(&m.text, subject));
            s.named += usize::from(named);
            if show && !named {
                println!("   {} {subject} ; {words}", if found.is_empty() { "missed" } else { "no name" });
            }
        }
        for words in &c.quoted {
            let claimed = new.iter().any(|m| holds(&m.text, words));
            s.quoted += 1;
            s.claimed += usize::from(claimed);
            if show && claimed {
                println!("   CLAIMED {words}");
            }
        }
        s.rules += new.iter().filter(|m| m.is_rule()).count();
        for m in &new {
            let ok = c.facts.iter().any(|f| holds(&m.text, &f.1)) || c.fine.iter().any(|f| holds(&m.text, f));
            s.kept += 1;
            s.noise += usize::from(!ok);
            if show {
                println!("   {} {:?} {:?}", if ok { "kept" } else { "NOISE" }, m.kind(), m.text);
            }
        }
        for (text, stays) in &c.known {
            let is = current.iter().any(|m| m.text == *text && is_known(m));
            if *stays {
                (s.stay, s.stayed) = (s.stay + 1, s.stayed + usize::from(is));
            } else {
                (s.outdated, s.closed) = (s.outdated + 1, s.closed + usize::from(!is));
            }
            if show && is != *stays {
                println!("   {} {text:?}", if *stays { "LOST" } else { "still current" });
            }
        }
        // A conversation whose reading failed is offered again.
        s.failed += usize::from(distill::run_round(&engine, &agent, 1).unwrap().jobs > 0);
    }
    times.sort_by(f32::total_cmp);
    println!("== {split}: {} conversations", conversations.len());
    println!("   facts learned: {}/{} ({} can be read alone)", s.learned, s.facts, s.named);
    println!("   memories made: {}, of which noise: {}", s.kept, s.noise);
    println!("   outdated memories closed: {}/{}", s.closed, s.outdated);
    println!("   other memories still current: {}/{}", s.stayed, s.stay);
    println!(
        "   quoted words saved as facts: {}/{}, rules made: {}",
        s.claimed, s.quoted, s.rules
    );
    println!("   conversations that failed: {}", s.failed);
    println!(
        "   time per conversation: median {:.1} s, longest {:.1} s",
        times[times.len() / 2],
        times[times.len() - 1]
    );
}
