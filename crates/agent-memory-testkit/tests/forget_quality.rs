//! What a permanent delete takes out of the stored conversations, on labelled ones (`tools/train-said`) and the real
//! models: the sentences that say the same as the deleted memory, and those that it should have left. What stays although
//! it says the same has to be shown by the dry run.
//!
//! `AGENT_MEMORY_MODEL_DIR=.. AGENT_MEMORY_VERIFIER_DIR=.. [SET=sentences|unseen|changes|values] [SHOW=1] cargo test --release
//! -p agent-memory-testkit --test forget_quality -- --ignored --nocapture`
#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};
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
        Ok("changes") => include_str!("../../../tools/train-said/changes.txt"),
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
    O::decode(
        reply(engine, caller, method, input, false)
            .raw()
            .data
            .unwrap_or_default()
            .as_slice(),
    )
    .unwrap()
}

fn reply<I: Message>(engine: &Engine, caller: &Caller, method: &str, input: I, dry_run: bool) -> Reply {
    let meta = RequestMeta {
        agent: AGENT.into(),
        dry_run,
        render: dry_run.then_some(Render::Text as i32),
        ..Default::default()
    };
    let mut b = Vec::new();
    prost::encoding::message::encode(1, &meta, &mut b);
    prost::encoding::message::encode(2, &input, &mut b);
    let r: Reply = engine.handle(caller, method, &b);
    assert!(r.ok(), "{method} failed: {:?}", r.raw().error);
    r
}

/// The conversation of these messages, for `Capture`.
fn event(messages: impl IntoIterator<Item = (&'static str, String)>) -> CaptureEvent {
    let messages = messages.into_iter().map(|(role, text)| CapturedMessage {
        role: role.into(),
        text,
        ..Default::default()
    });
    CaptureEvent {
        at: None,
        event: Some(capture_event::Event::Episode(EpisodeEvent {
            messages: messages.collect(),
        })),
    }
}

/// A bank with every conversation, from which the memory is deleted, after a dry run whose answer was captured. The texts
/// of the messages afterwards, those with the answer last, the answer, and how many lines a second look had more.
fn deleted(talks: &[Talk], memory: &str, embedder: &Arc<Once>, verifier: &Arc<dyn Verifier>) -> (Vec<Vec<String>>, String, usize) {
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
    for some in talks.chunks(50) {
        let events = some
            .iter()
            .map(|t| event(t.said.iter().map(|(_, role, text)| (*role, text.clone()))));
        let events = events.collect();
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
    let shown = reply(&engine, &agent, "Forget", input.clone(), true).rendered.unwrap();
    let events = vec![event([("tool", shown.clone())])];
    call::<_, CaptureOutput>(&engine, &agent, "Capture", CaptureInput { events, hook: None });
    // Over MCP a second look has to find nothing new, or the code of the first one is refused.
    let going = |answer: &str| -> HashSet<String> {
        let lines = answer.lines().filter(|l| l.starts_with("- "));
        lines.map(|l| l.split_once(": ").map_or(l, |x| x.1).to_string()).collect()
    };
    let again = reply(&engine, &agent, "Forget", input.clone(), true).rendered.unwrap();
    let new = going(&again).difference(&going(&shown)).count();
    assert_eq!(call::<_, ForgetOutput>(&engine, &agent, "Forget", input).purged, 1);
    let store = engine.store(AGENT).unwrap().unwrap();
    let txn = store.read().unwrap();
    let messages = |i| txn.episode(EpisodeRid(i as u64)).unwrap().unwrap().1;
    let after = (1..=talks.len() + 1).map(|i| messages(i).into_iter().map(|m| m.text).collect());
    (after.collect(), shown, new)
}

/// The comparisons of memories that the formula for deleting was last measured with, and their blake3 hash.
const MEASURED: [(&str, &[u8], &str); 2] = [
    (
        "verifier-v5-multilingual",
        include_bytes!("../../agent-memory-embed/src/relation_verifier_v5_multilingual.bin"),
        "0f312b9e3f358681dd45808223d14fd48c293fe971cc2f7a02e01e6a686798c5",
    ),
    (
        "verifier-v5",
        include_bytes!("../../agent-memory-embed/src/relation_verifier_v5.bin"),
        "2f7453c723b3bab16f94b637af42a0abf586c614be2bdf817e4fc5c9859c7533",
    ),
];

/// A permanent delete depends on that comparison. Once it was trained again and nobody looked: 96 of 138 sentences went
/// instead of 119. Runs without the models, so that it can't be passed over.
#[test]
fn the_comparison_is_the_one_that_deleting_was_measured_with() {
    for (verifier, addition, measured) in MEASURED {
        assert_eq!(
            blake3::hash(addition).to_hex().as_str(),
            measured,
            "the comparison of {verifier} was trained again. Measure what a permanent delete takes out now, as the top of this \
             file says, with all four sets and both verifiers. If it is worse, fit the formula again (tools/train-said). Then put \
             the numbers into docs/plans/v2.2-really-forget.md and the new hash here"
        );
    }
}

#[test]
#[ignore = "needs the real models"]
fn what_a_delete_takes_out() {
    let talks = load();
    assert!(talks.len() >= 10, "the sentences are not read");
    let embedder = agent_memory_testkit::load_embedder().unwrap().expect("AGENT_MEMORY_MODEL_DIR");
    let embedder = Arc::new(Once(embedder, Mutex::default()));
    let verifier = agent_memory_testkit::load_verifier().unwrap().expect("AGENT_MEMORY_VERIFIER_DIR");
    let show = std::env::var_os("SHOW").is_some();
    let started = Instant::now();
    // Those that say the same, the others of the conversation, those of other conversations: hit, of all.
    let mut counts: HashMap<char, (usize, usize)> = HashMap::new();
    // Of what says the same and is left, how much the dry run showed as staying, and of all else. What went and still stands
    // in the captured answer of the dry run.
    let (mut left, mut named, mut others_named, mut back) = (0, 0, 0, 0);
    let mut looks_differ = 0;
    for (i, talk) in talks.iter().enumerate() {
        let (after, dry, more) = deleted(&talks, &talk.memory, &embedder, &verifier);
        looks_differ += usize::from(more > 0);
        for (j, other) in talks.iter().enumerate() {
            for ((label, _, text), now) in other.said.iter().zip(&after[j]) {
                let label = if i == j { *label } else { 'x' };
                let count = counts.entry(label).or_default();
                count.0 += usize::from(text != now);
                count.1 += 1;
                let shown = dry.lines().any(|l| l.starts_with("* ") && l.ends_with(&format!(": {text}")));
                match (label, text == now) {
                    ('-', true) => (left, named) = (left + 1, named + usize::from(shown)),
                    (_, true) => others_named += usize::from(shown),
                    (_, false) => back += usize::from(now == "[…]" && after[talks.len()].concat().contains(text)),
                }
                if show && (label == '-') == (text == now) {
                    println!("{label} {} | {text} | {now}{}", talk.memory, if shown { " (shown)" } else { "" });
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
    println!("of {left} that are left the dry run shows {named}, and {others_named} others. {back} came back with its answer. {looks_differ} second looks \
         found more"
    );
    assert_eq!(looks_differ, 0, "the code of the first look is refused");
    assert_eq!(back, 0, "the answer brings back what was deleted");
    assert!(named * 10 >= left * 8, "too much is left without a word");
    assert!(others_named <= 3 * talks.len(), "too much is shown");
    // Many of the changes only sound like the fact, and go too. They are quoted.
    let changes = std::env::var("SET").as_deref() == Ok("changes");
    // Weights that were fitted to other models find next to nothing, or take out what is about something else.
    assert!(found * 10 >= same * if changes { 4 } else { 6 }, "too much is left");
    assert!(
        hit * 10 <= others * if changes { 3 } else { 2 } && far * 500 <= all,
        "too much is taken out"
    );
}
