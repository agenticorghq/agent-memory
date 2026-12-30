//! What a permanent delete takes out of the stored conversations, on labelled ones (`tools/train-said`) and the real
//! models: the sentences that say the same as the deleted memory, and those that it should have left.
//!
//! `AGENT_MEMORY_MODEL_DIR=.. AGENT_MEMORY_VERIFIER_DIR=.. [SET=sentences|unseen|values] [SHOW=1] cargo test --release
//! -p agent-memory-testkit --test forget_quality -- --ignored --nocapture`
#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::result::Result;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use agent_memory_core::ports::{EmbedError, Embedder, EmbedderState, EmbeddingSpaceSpec, Purpose, SeqIds, Verifier, VirtualClock};
use agent_memory_core::proto::v1::*;
use agent_memory_core::storage::EpisodeRid;
use agent_memory_core::{Caller, Engine, EngineConfig, Reply};
use agent_memory_store_memory::MemoryBackend;
use prost::Message;

const AGENT: &str = "agt_forget";

struct Talk {
    memory: String,
    /// The label, the role and the text.
    said: Vec<(char, &'static str, String)>,
}

/// The same sentence with another value, and the same about another thing: only the first goes.
fn values() -> Vec<Talk> {
    let mut talks: Vec<Talk> = vec![];
    for line in include_str!("data/consolidation-5.txt").lines() {
        let stays = |text: &str| ('+', "user", text.to_string());
        if let Some((memory, other)) = line.strip_prefix("> ").and_then(|l| l.split_once(" | ")) {
            talks.push(Talk {
                memory: memory.into(),
                said: vec![('-', "user", memory.into()), stays(other)],
            });
        } else if let (Some(text), Some(talk)) = (line.strip_prefix("- "), talks.last_mut()) {
            talk.said.push(stays(text));
        }
    }
    talks
}

fn load() -> Vec<Talk> {
    let text = match std::env::var("SET").as_deref() {
        Ok("values") => return values(),
        Ok("unseen") => include_str!("../../../tools/train-said/unseen.txt"),
        _ => include_str!("../../../tools/train-said/sentences.txt"),
    };
    let mut talks: Vec<Talk> = vec![];
    for line in text.lines().filter(|l| !l.starts_with('#')) {
        match line.split_once(": ") {
            Some(("M", memory)) => talks.push(Talk {
                memory: memory.into(),
                said: vec![],
            }),
            Some((mark, text)) => {
                let role = if mark.ends_with('a') { "assistant" } else { "user" };
                let said = (mark.chars().next().unwrap(), role, text.to_string());
                talks.last_mut().unwrap().said.push(said);
            }
            None => {}
        }
    }
    talks
}

/// Embeds each text once: every memory is deleted from a bank of its own that holds all the conversations.
struct Once(Arc<dyn Embedder>, Mutex<HashMap<String, Vec<f32>>>);

impl Embedder for Once {
    fn space(&self) -> &EmbeddingSpaceSpec {
        self.0.space()
    }
    fn max_batch(&self) -> usize {
        self.0.max_batch()
    }
    fn state(&self) -> EmbedderState {
        self.0.state()
    }
    fn embed(&self, purpose: Purpose, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
        let mut known = self.1.lock().unwrap();
        for t in texts {
            if !known.contains_key(*t) {
                known.insert(t.to_string(), self.0.embed(purpose, &[t])?.remove(0));
            }
        }
        Ok(texts.iter().map(|t| known[*t].clone()).collect())
    }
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

/// A bank with every conversation, from which the memory is deleted. The texts of the messages afterwards.
fn deleted(talks: &[Talk], memory: &str, embedder: &Arc<Once>, verifier: &Arc<dyn Verifier>) -> Vec<Vec<String>> {
    let engine = Engine::open(
        EngineConfig::default(),
        Arc::new(MemoryBackend::new()),
        Arc::new(VirtualClock::new(1_760_000_000_000)),
        Arc::new(SeqIds::new(1)),
    )
    .with_embedder(embedder.clone())
    .with_verifier(verifier.clone());
    let create = AgentCreateInput {
        agent_id: Some(AGENT.into()),
        display_name: "Forget".into(),
        ..Default::default()
    };
    call::<_, AgentCreateOutput>(&engine, &Caller::admin("adm"), "AgentCreate", create);
    let agent = Caller::agent(AGENT, "dev");
    let event = |t: &Talk| CaptureEvent {
        at: None,
        event: Some(capture_event::Event::Episode(EpisodeEvent {
            messages: (t.said.iter())
                .map(|(_, role, text)| CapturedMessage {
                    role: role.to_string(),
                    text: text.clone(),
                    ..Default::default()
                })
                .collect(),
        })),
    };
    for some in talks.chunks(50) {
        let events = some.iter().map(event).collect();
        call::<_, CaptureOutput>(&engine, &agent, "Capture", CaptureInput { events, hook: None });
    }
    let input = RememberInput {
        text: memory.into(),
        ..Default::default()
    };
    let saved: RememberOutput = call(&engine, &agent, "Remember", input);
    let input = ForgetInput {
        target: Some(forget_input::Target::Refs(RefList {
            refs: vec![saved.written[0].r#ref.clone()],
        })),
        purge: true,
        ..Default::default()
    };
    assert_eq!(call::<_, ForgetOutput>(&engine, &agent, "Forget", input).purged, 1);
    let store = engine.store(AGENT).unwrap().unwrap();
    let txn = store.read().unwrap();
    let messages = |i| txn.episode(EpisodeRid(i as u64)).unwrap().unwrap().1;
    (1..=talks.len())
        .map(|i| messages(i).into_iter().map(|m| m.text).collect())
        .collect()
}

#[test]
#[ignore = "needs the real models"]
fn what_a_delete_takes_out() {
    let talks = load();
    let embedder = agent_memory_testkit::load_embedder().unwrap().expect("AGENT_MEMORY_MODEL_DIR");
    let embedder = Arc::new(Once(embedder, Mutex::default()));
    let verifier = agent_memory_testkit::load_verifier().unwrap().expect("AGENT_MEMORY_VERIFIER_DIR");
    let show = std::env::var_os("SHOW").is_some();
    let started = Instant::now();
    // Those that say the same, the others of the conversation, those of other conversations: hit, of all.
    let mut counts: HashMap<char, (usize, usize)> = HashMap::new();
    for (i, talk) in talks.iter().enumerate() {
        let after = deleted(&talks, &talk.memory, &embedder, &verifier);
        for (j, other) in talks.iter().enumerate() {
            for ((label, _, text), now) in other.said.iter().zip(&after[j]) {
                let label = if i == j { *label } else { 'x' };
                let count = counts.entry(label).or_default();
                count.0 += usize::from(text != now);
                count.1 += 1;
                if show && (label == '-') == (text == now) {
                    println!("{label} {} | {text} | {now}", talk.memory);
                }
            }
        }
    }
    let count = |l| counts.get(&l).copied().unwrap_or_default();
    let ((found, same), (hit, others), (far, all)) = (count('-'), count('+'), count('x'));
    println!(
        "{} memories in {:.0?}: found {found} of {same}, others of the conversation hit {hit} of {others}, \
         of other conversations {far} of {all}",
        talks.len(),
        started.elapsed()
    );
    // Weights that were fitted to other models find next to nothing, or take out what is about something else.
    assert!(found * 10 >= same * 7, "too much is left");
    assert!(hit * 10 <= others * 2 && far * 500 <= all, "too much is taken out");
}
