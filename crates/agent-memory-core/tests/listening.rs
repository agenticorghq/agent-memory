//! What a curator that reads conversations sentence by sentence teaches the bank: the words that
//! were said, resting on the turns they were said in, and an older memory they correct is closed.
#![forbid(unsafe_code)]

use std::result::Result;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use agent_memory_core::pipeline::{distill, run_pending};
use agent_memory_core::ports::*;
use agent_memory_core::proto::v1::*;
use agent_memory_core::storage::{EpisodeRid, MemRid, Memory};
use agent_memory_core::{Caller, Engine, EngineConfig, Reply};
use agent_memory_store_memory::MemoryBackend;
use prost::Message;

const AGENT: &str = "agt_listening";
const HOUR: i64 = 3_600_000;
const OLD: &str = "The backups run on Mondays.";
const NEW: &str = "The backups run on Fridays now.";

/// Every text is as close to every other.
struct Flat(EmbeddingSpaceSpec);

impl Embedder for Flat {
    fn space(&self) -> &EmbeddingSpaceSpec {
        &self.0
    }
    fn max_batch(&self) -> usize {
        32
    }
    fn state(&self) -> EmbedderState {
        EmbedderState::Ready
    }
    fn embed(&self, _: Purpose, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
        Ok(texts.iter().map(|_| vec![0.125; 64]).collect())
    }
}

/// Keeps what is said about backups, and a sentence that begins with "It" needs the one before.
struct Reader {
    choice: Choice,
    asked: AtomicUsize,
}

impl MemoryCurator for Reader {
    fn reconcile(&self, _: &str, _: &[ExistingMemoryView]) -> Result<Vec<CuratorAction>, String> {
        panic!("a curator that reads is not asked to write");
    }
    fn read(&self, said: &[Said]) -> Result<Option<Vec<Reading>>, String> {
        let one = |s: &Said| Reading {
            keep: s.text.contains("ackups") || s.text.starts_with("It "),
            leans: s.text.starts_with("It "),
        };
        Ok(Some(said.iter().map(one).collect()))
    }
    fn choose(&self, _: &str, _: &[ExistingMemoryView], _: std::time::Instant) -> Result<Option<Choice>, String> {
        self.asked.fetch_add(1, Ordering::Relaxed);
        Ok(Some(self.choice))
    }
}

/// Thinks no two memories can both hold, without saying which one does.
struct Doubter;

impl Verifier for Doubter {
    fn ready(&self) -> bool {
        true
    }
    fn verify(&self, pairs: &[(&str, &str)]) -> Result<Vec<VerifierScores>, EmbedError> {
        let doubt = VerifierScores {
            contradict: 0.6,
            absent: 0.4,
            ..Default::default()
        };
        Ok(vec![doubt; pairs.len()])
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

struct Bank {
    engine: Engine,
    clock: Arc<VirtualClock>,
    curator: Arc<Reader>,
}

impl Bank {
    fn new(choice: Choice) -> Bank {
        let curator = Arc::new(Reader {
            choice,
            asked: AtomicUsize::new(0),
        });
        let clock = Arc::new(VirtualClock::new(1_760_000_000_000));
        let cfg = EngineConfig {
            extract_jobs: true,
            ..Default::default()
        };
        let space = EmbeddingSpaceSpec {
            model: "mock-flat".into(),
            weights_hash: "0011223344556677".into(),
            dims: 64,
            pooling: "mean".into(),
            query_prefix: "".into(),
            doc_prefix: "".into(),
            max_tokens: 128,
            code_center: vec![0.0; 64],
        };
        let engine = Engine::open(cfg, Arc::new(MemoryBackend::new()), clock.clone(), Arc::new(SeqIds::new(3)))
            .with_embedder(Arc::new(Flat(space)))
            .with_verifier(Arc::new(Doubter))
            .with_curator(curator.clone());
        let create = AgentCreateInput {
            agent_id: Some(AGENT.into()),
            display_name: "Listening".into(),
            ..Default::default()
        };
        let _: AgentCreateOutput = call(&engine, &Caller::admin("adm"), "AgentCreate", create);
        Bank { engine, clock, curator }
    }

    fn settle(&self) {
        self.clock.advance(HOUR).unwrap();
        run_pending(&self.engine, &AGENT.to_string(), true).unwrap();
    }

    fn remember(&self, text: &str) {
        let input = RememberInput {
            text: text.into(),
            ..Default::default()
        };
        let _: RememberOutput = call(&self.engine, &Caller::agent(AGENT, "dev"), "Remember", input);
        self.settle();
    }

    fn hear(&self, turns: &[(&str, &str)]) {
        let messages = turns.iter().map(|(role, text)| CapturedMessage {
            role: role.to_string(),
            text: text.to_string(),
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
        let _: CaptureOutput = call(&self.engine, &Caller::agent(AGENT, "dev"), "Capture", input);
        self.settle();
        distill::distill_pending(&self.engine, &AGENT.to_string()).unwrap();
        self.settle();
    }

    fn current(&self) -> Vec<Memory> {
        let store = self.engine.store(AGENT).unwrap().unwrap();
        let rows = store.read().unwrap().memories(&(1..20).map(MemRid).collect::<Vec<_>>()).unwrap();
        rows.into_iter().filter(|m| m.valid_at(self.clock.now_ms())).collect()
    }

    fn texts(&self) -> Vec<String> {
        self.current().into_iter().map(|m| m.text).collect()
    }
}

#[test]
fn a_memory_is_what_was_said_and_rests_on_the_turns_it_was_said_in() {
    let bank = Bank::new(Choice::Nothing);
    bank.hear(&[
        ("user", "Good morning! The backups go to the cold bucket."),
        ("assistant", "Noted."),
        ("user", "It keeps them for a year. Shall we have lunch?"),
    ]);
    let made = bank.current();
    assert_eq!(made.len(), 1, "{:?}", bank.texts());
    assert_eq!(made[0].text, "The backups go to the cold bucket. It keeps them for a year.");
    let store = bank.engine.store(AGENT).unwrap().unwrap();
    let evidence = store.read().unwrap().evidence_of(&[made[0].rid]).unwrap();
    let turns: Vec<_> = evidence.iter().map(|e| (e.episode, e.seq)).collect();
    assert_eq!(turns, [(EpisodeRid(1), 0), (EpisodeRid(1), 2)]);
}

#[test]
fn what_was_just_said_closes_an_outdated_memory_when_both_models_agree() {
    let bank = Bank::new(Choice::Supersede);
    bank.remember(OLD);
    bank.hear(&[("user", NEW)]);
    assert_eq!(bank.texts(), [NEW]);
}

#[test]
fn an_older_memory_stays_when_the_curator_does_not_choose_to_replace_it() {
    for choice in [Choice::FlagConflict, Choice::Add, Choice::Nothing] {
        let bank = Bank::new(choice);
        bank.remember(OLD);
        bank.hear(&[("user", NEW)]);
        assert_eq!(bank.texts(), [OLD, NEW], "{choice:?}");
    }
}

#[test]
fn only_a_conversation_gets_the_second_opinion() {
    let bank = Bank::new(Choice::Supersede);
    bank.remember(OLD);
    bank.remember(NEW);
    assert_eq!(bank.texts(), [OLD, NEW]);
    assert_eq!(bank.curator.asked.load(Ordering::Relaxed), 0);
}

#[test]
fn a_very_long_turn_is_read_as_far_as_the_limit_and_never_cut_in_a_sentence() {
    let bank = Bank::new(Choice::Nothing);
    let long: String = (1000..2000).map(|n| format!("Backups of host {n} are weekly. ")).collect();
    bank.hear(&[("user", &long)]);
    let made = bank.texts();
    assert!(!made.is_empty());
    assert!(
        made.iter()
            .all(|t| t.starts_with("Backups of host ") && t.ends_with(" are weekly.")),
        "{made:?}"
    );
    let store = bank.engine.store(AGENT).unwrap().unwrap();
    let all = store.read().unwrap().memories(&(1..1000).map(MemRid).collect::<Vec<_>>()).unwrap();
    assert!(all.len() < 200, "{}", all.len());
}
