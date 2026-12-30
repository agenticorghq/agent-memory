//! The day in front of what a recall returns: each memory and excerpt has one, and all have their year or none.
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::proto::time::ms_timestamp;
use agent_memory_core::proto::v1::*;
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_store_memory::MemoryBackend;
use prost::Message;

const AGENT: &str = "agt_days";
const DAY: i64 = 86_400_000;
const T0: i64 = 1_772_355_600_000; // 1 March 2026

struct Bank {
    engine: Engine,
    clock: Arc<VirtualClock>,
}

impl Bank {
    fn new() -> Bank {
        let clock = Arc::new(VirtualClock::new(T0));
        let backend = Arc::new(MemoryBackend::new());
        let engine = Engine::open(EngineConfig::default(), backend, clock.clone(), Arc::new(SeqIds::new(7)));
        let bank = Bank { engine, clock };
        let create = AgentCreateInput {
            agent_id: Some(AGENT.into()),
            display_name: "Days".into(),
            ..Default::default()
        };
        bank.call(&Caller::admin("adm"), "AgentCreate", create);
        bank
    }

    fn call<I: Message>(&self, caller: &Caller, method: &str, input: I) -> Vec<u8> {
        let meta = RequestMeta {
            agent: if method == "AgentCreate" { String::new() } else { AGENT.into() },
            render: Some(Render::Text as i32),
            ..Default::default()
        };
        let mut request = Vec::new();
        prost::encoding::message::encode(1, &meta, &mut request);
        prost::encoding::message::encode(2, &input, &mut request);
        let reply = self.engine.handle(caller, method, &request);
        assert!(reply.ok(), "{method}: {:?}", reply.raw().error);
        reply.raw().data.unwrap_or_default()
    }

    /// Goes to the day `days` after the first one.
    fn on(&self, days: i64) {
        self.clock.set(T0 + days * DAY).unwrap();
    }

    fn remember(&self, text: &str) {
        let input = RememberInput {
            kind: Some(MemoryKind::Fact as i32),
            text: text.into(),
            ..Default::default()
        };
        self.call(&Caller::agent(AGENT, "dev"), "Remember", input);
    }

    fn say(&self, text: &str) {
        let messages = vec![CapturedMessage {
            role: "user".into(),
            text: text.into(),
            ..Default::default()
        }];
        let input = CaptureInput {
            events: vec![CaptureEvent {
                at: None,
                event: Some(capture_event::Event::Episode(EpisodeEvent { messages })),
            }],
            hook: None,
        };
        self.call(&Caller::agent(AGENT, "dev"), "Capture", input);
    }

    /// The lines of a recall without their refs.
    fn recall(&self, query: &str, as_of: Option<i64>) -> Vec<String> {
        agent_memory_core::pipeline::run_pending(&self.engine, &AGENT.to_string(), true).unwrap();
        let input = RecallInput {
            query: Some(query.into()),
            as_of: as_of.map(|days| ms_timestamp(T0 + days * DAY)),
            ..Default::default()
        };
        let data = self.call(&Caller::agent(AGENT, "dev"), "Recall", input);
        let out = RecallOutput::decode(data.as_slice()).unwrap();
        let lines = out.text.lines().filter_map(|l| l.strip_prefix("- ")?.split_once(' '));
        lines.map(|(_, said)| said.to_string()).collect()
    }
}

#[test]
fn a_memory_says_on_which_day_it_was_told() {
    let bank = Bank::new();
    bank.remember("Walked 6,200 steps today.");
    bank.on(2);
    assert_eq!(bank.recall("steps walked today", None), ["Mar 1: Walked 6,200 steps today."]);
    bank.on(400);
    let last_year = ["Mar 1, 2026: Walked 6,200 steps today."];
    assert_eq!(bank.recall("steps walked today", None), last_year);
    // Asked how it was last year: the year stays, since the reader lives in this one.
    assert_eq!(bank.recall("steps walked today", Some(1)), last_year);
}

/// "Apr 5" next to "Mar 1, 2026" was taken for a memory without a date.
#[test]
fn all_days_have_their_year_or_none() {
    let bank = Bank::new();
    bank.remember("Walked 6,200 steps today.");
    bank.on(400);
    bank.remember("Walked 7,000 steps today.");
    let mut both = bank.recall("steps walked today", None);
    both.sort();
    assert_eq!(
        both,
        ["Apr 5, 2027: Walked 7,000 steps today.", "Mar 1, 2026: Walked 6,200 steps today."]
    );
}

#[test]
fn an_excerpt_of_an_earlier_year_gives_the_memories_theirs() {
    let bank = Bank::new();
    bank.say("I walked 6,200 steps today.");
    bank.on(400);
    bank.remember("Walked 7,000 steps today.");
    let mut both = bank.recall("steps walked today", None);
    both.sort();
    assert_eq!(
        both,
        [
            "#0 Mar 1, 2026: \"I walked 6,200 steps today.\"",
            "Apr 5, 2027: Walked 7,000 steps today."
        ]
    );
}

/// A short memory that takes the room which longer ones before it leave has its year too.
#[test]
fn a_memory_far_down_the_list_has_its_year() {
    let bank = Bank::new();
    bank.remember("Kayak rented.");
    bank.on(400);
    for n in 1..=22 {
        bank.remember(&format!(
            "Kayak tour {n}: {}",
            "the kayak tour went along the kayak coast ".repeat(9)
        ));
    }
    let found = bank.recall("What about the kayak tour?", None);
    assert!(found.contains(&"Mar 1, 2026: Kayak rented.".to_string()), "{found:?}");
}
