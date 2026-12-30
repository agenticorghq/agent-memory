//! A fact told again in the same words holds again from that day on, if it had changed in between. If it had not, it is kept once.
//! The models are stand-ins.
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::ports::{
    CuratorAction, EmbedError, ExistingMemoryView, MemoryCurator, Relation, SeqIds, Verifier, VerifierScores, VirtualClock,
};
use agent_memory_core::proto::v1::*;
use agent_memory_core::storage::{Direction, LinkType, MemRid, Memory};
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_store_memory::MemoryBackend;
use prost::Message;

const AGENT: &str = "agt_again";
const T0: i64 = 1_760_000_000_000;
const HOUR: i64 = 3_600_000;
const OLD: &str = "The gate code is 4471.";
const NEW: &str = "The gate code is 9036.";
const OLD_REWORDED: &str = "The gate code: 4471.";
const SQUEAK: &str = "The gate squeaks a little.";

#[derive(PartialEq)]
enum Models {
    None,
    Verifier,
    Both,
    /// The verifier takes the later code for the new one, and the curator is sure that nothing is over.
    Objects,
}

/// Takes two different codes for a conflict or a replacement, the same code for the same, and everything else for unrelated.
struct Reader {
    replaces: bool,
}

impl Verifier for Reader {
    fn ready(&self) -> bool {
        true
    }

    fn verify(&self, pairs: &[(&str, &str)]) -> std::result::Result<Vec<VerifierScores>, EmbedError> {
        Ok(vec![VerifierScores::default(); pairs.len()])
    }

    fn relate(&self, pairs: &[(&str, &str)]) -> std::result::Result<Option<Vec<Relation>>, EmbedError> {
        let code = |text: &str| text.starts_with("The gate code");
        let value = |text: &str| text.chars().filter(char::is_ascii_digit).collect::<String>();
        let read = |(a, b): &(&str, &str)| match (code(a) && code(b), value(a) == value(b)) {
            (true, false) if self.replaces => Relation {
                replaces: 0.97,
                ..Default::default()
            },
            (true, false) => Relation {
                conflicts: 0.97,
                ..Default::default()
            },
            (true, true) => Relation {
                same: 0.97,
                ..Default::default()
            },
            _ => Relation::default(),
        };
        Ok(Some(pairs.iter().map(read).collect()))
    }
}

/// Finds every older code over by this much.
struct Listener(f32);

impl MemoryCurator for Listener {
    fn reconcile(&self, _: &str, _: &[ExistingMemoryView]) -> std::result::Result<Vec<CuratorAction>, String> {
        Ok(vec![])
    }

    fn writes(&self) -> bool {
        false
    }

    fn outdated(&self, _: &str, older: &[&str]) -> std::result::Result<Option<Vec<f32>>, String> {
        Ok(Some(older.iter().map(|_| self.0).collect()))
    }
}

struct Bank {
    engine: Engine,
    clock: Arc<VirtualClock>,
}

impl Bank {
    fn new(models: Models) -> Self {
        let clock = Arc::new(VirtualClock::new(T0));
        let mut engine = Engine::open(
            EngineConfig {
                check_saved_facts: models == Models::Objects,
                ..Default::default()
            },
            Arc::new(MemoryBackend::new()),
            clock.clone(),
            Arc::new(SeqIds::new(3)),
        );
        if models != Models::None {
            engine = engine.with_verifier(Arc::new(Reader {
                replaces: models == Models::Objects,
            }));
        }
        match models {
            Models::Both => engine = engine.with_curator(Arc::new(Listener(0.8))),
            Models::Objects => engine = engine.with_curator(Arc::new(Listener(0.0))),
            Models::None | Models::Verifier => (),
        }
        let bank = Self { engine, clock };
        let create = AgentCreateInput {
            agent_id: Some(AGENT.into()),
            display_name: "Again".into(),
            ..Default::default()
        };
        bank.call::<_, AgentCreateOutput>(&Caller::admin("adm"), "AgentCreate", create);
        bank
    }

    fn call<I: Message, O: Message + Default>(&self, caller: &Caller, method: &str, input: I) -> O {
        let meta = RequestMeta {
            agent: AGENT.into(),
            render: Some(Render::Text as i32),
            ..Default::default()
        };
        let mut request = Vec::new();
        prost::encoding::message::encode(1, &meta, &mut request);
        prost::encoding::message::encode(2, &input, &mut request);
        let reply = self.engine.handle(caller, method, &request);
        assert!(reply.ok(), "{method}: {:?}", reply.raw().error);
        O::decode(reply.raw().data.unwrap_or_default().as_slice()).unwrap()
    }

    fn text(&self, method: &str, input: RecallInput) -> String {
        let out: RecallOutput = self.call(&Caller::agent(AGENT, "tok"), method, input);
        out.text
    }

    fn work(&self) {
        agent_memory_core::pipeline::run_pending(&self.engine, &AGENT.to_string(), true).unwrap();
    }

    fn write(&self, text: &str) -> String {
        let input = RememberInput {
            text: text.into(),
            kind: Some(MemoryKind::Fact as i32),
            ..Default::default()
        };
        let out: RememberOutput = self.call(&Caller::agent(AGENT, "tok"), "Remember", input);
        out.written.first().expect("saved memory").r#ref.clone()
    }

    fn save(&self, text: &str) -> String {
        self.clock.advance(HOUR).unwrap();
        let saved = self.write(text);
        self.work();
        saved
    }

    fn rows(&self) -> Vec<Memory> {
        let store = self.engine.store(AGENT).unwrap().unwrap();
        let txn = store.read().unwrap();
        txn.memories(&(1..50).map(MemRid).collect::<Vec<_>>()).unwrap()
    }

    /// What is current at `at`, in the order written.
    fn current(&self, at: i64) -> Vec<String> {
        let now = |m: &Memory| m.valid_at(at) && m.retired_at.is_none();
        self.rows().into_iter().filter(now).map(|m| m.text).collect()
    }

    fn now(&self) -> i64 {
        use agent_memory_core::ports::Clock;
        self.clock.now_ms()
    }
}

#[test]
fn what_is_told_again_after_a_change_holds_again() {
    let bank = Bank::new(Models::Both);
    bank.save(OLD);
    let first = bank.now();
    bank.save(NEW);
    let second = bank.now();
    let again = bank.save(OLD);

    assert_eq!(bank.current(first), [OLD]);
    assert_eq!(bank.current(second), [NEW]);
    assert_eq!(bank.current(bank.now()), [OLD]);
    let rows = bank.rows();
    let row = rows.iter().find(|m| m.r#ref == again).unwrap();
    assert!(row.valid_at(bank.now()) && row.valid_from > second, "{row:?}");
}

#[test]
fn what_was_disputed_in_between_is_told_again_with_its_new_day() {
    let bank = Bank::new(Models::Verifier);
    bank.save(OLD);
    bank.save(NEW);
    let before = bank.now();
    let again = bank.save(OLD);

    // Nobody knows that it was over in between, so both stand then, and both do now.
    assert_eq!(bank.current(before), [OLD, NEW]);
    assert_eq!(bank.current(bank.now()), [NEW, OLD]);
    let rows = bank.rows();
    let row = rows.iter().find(|m| m.r#ref == again).unwrap();
    assert!(row.valid_at(bank.now()) && row.valid_from > before, "{row:?}");
}

#[test]
fn what_is_told_again_although_the_curator_objected_to_the_change_has_its_new_day() {
    let bank = Bank::new(Models::Objects);
    [OLD, NEW, OLD].iter().for_each(|text| _ = bank.save(text));
    assert_eq!(bank.current(bank.now()), [OLD, NEW, OLD]);
}

#[test]
fn what_is_told_again_in_other_words_holds_again() {
    for models in [Models::Verifier, Models::Both] {
        let known = models == Models::Both;
        let bank = Bank::new(models);
        bank.save(OLD);
        bank.save(NEW);
        let second = bank.now();
        bank.save(OLD_REWORDED);

        let (then, now): (&[&str], &[&str]) = match known {
            true => (&[NEW], &[OLD_REWORDED]),
            false => (&[OLD, NEW], &[NEW, OLD_REWORDED]),
        };
        assert_eq!(bank.current(second), then);
        assert_eq!(bank.current(bank.now()), now);
    }
}

#[test]
fn a_recall_says_when_it_was_last_told() {
    let bank = Bank::new(Models::None);
    bank.save(OLD);
    bank.save(OLD);
    let recall = |bank: &Bank| {
        let input = RecallInput {
            query: Some("What is the gate code?".into()),
            ..Default::default()
        };
        bank.text("Recall", input)
    };
    // Twice on one day is told once.
    assert!(recall(&bank).contains("Oct 9: The gate code is 4471.\n"), "{}", recall(&bank));
    bank.clock.advance(30 * 24 * HOUR).unwrap();
    bank.save(OLD);
    assert!(
        recall(&bank).contains("Oct 9: The gate code is 4471. (again Nov 8)\n"),
        "{}",
        recall(&bank)
    );
    // Not when asked how it was before that.
    let then = RecallInput {
        query: Some("What is the gate code?".into()),
        as_of: Some(prost_types::Timestamp {
            seconds: (bank.now() - 10 * 24 * HOUR) / 1000,
            nanos: 0,
        }),
        ..Default::default()
    };
    let then = bank.text("Recall", then);
    assert!(then.contains("The gate code is 4471.\n"), "{then}");
}

#[test]
fn a_repeat_without_a_change_is_kept_once() {
    for models in [Models::None, Models::Verifier, Models::Both] {
        let bank = Bank::new(models);
        let first = bank.save(OLD);
        bank.save(SQUEAK);
        bank.save(OLD);

        assert_eq!(bank.current(bank.now()), [OLD, SQUEAK]);
        let rows = bank.rows();
        let kept = rows.iter().find(|m| m.r#ref == first).unwrap();
        assert!(kept.valid_at(bank.now()) && kept.retired_at.is_none(), "{kept:?}");
        // The repeat stays readable, with its own day.
        let store = bank.engine.store(AGENT).unwrap().unwrap();
        let txn = store.read().unwrap();
        let repeats = txn.links(&[kept.rid], Direction::In, Some(&[LinkType::SameEvent]), 8).unwrap();
        let repeat = txn.memories(&[repeats[0].from]).unwrap().remove(0);
        assert!(repeat.valid_from > kept.valid_from, "{repeat:?}");
    }
}

#[test]
fn a_dispute_from_before_does_not_count() {
    let bank = Bank::new(Models::Verifier);
    bank.save(NEW);
    let first = bank.save(OLD);
    bank.save(OLD);

    assert_eq!(bank.current(bank.now()), [NEW, OLD]);
    let rows = bank.rows();
    let kept = rows.iter().find(|m| m.r#ref == first).unwrap();
    assert!(kept.valid_at(bank.now()), "{kept:?}");
}
