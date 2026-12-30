//! A fact told again in other words is kept once: the newer memory is retired into the older one, which counts
//! it as told again. What happened twice, and what two people said, stays two memories.
#![forbid(unsafe_code)]

use std::sync::Arc;
use std::time::Duration;

use agent_memory_core::model::enums::{RetiredReason, Status};
use agent_memory_core::pipeline::run_pending;
use agent_memory_core::ports::{Clock, EmbedError, Relation, SeqIds, Verifier, VerifierScores, VirtualClock};
use agent_memory_core::proto::v1::MentionRole;
use agent_memory_core::storage::*;
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_store_memory::MemoryBackend;
use serde_json::{json, Value};

const AGENT: &str = "agt";
const DAY: i64 = 86_400_000;
const T0: i64 = 1_760_054_400_000; // 2025-10-10

/// How well each memory answers a question about what is to be done: what has to be done does.
fn to_do(pairs: &[(&str, &str)]) -> Vec<VerifierScores> {
    let score = |(_, text): &(&str, &str)| VerifierScores {
        support: if text.contains("have to") { 0.8 } else { 0.1 },
        ..Default::default()
    };
    pairs.iter().map(score).collect()
}

/// Finds the same relation between every two memories.
struct Always(Relation);

impl Verifier for Always {
    fn ready(&self) -> bool {
        true
    }
    fn verify(&self, pairs: &[(&str, &str)]) -> Result<Vec<VerifierScores>, EmbedError> {
        Ok(to_do(pairs))
    }
    fn relate(&self, pairs: &[(&str, &str)]) -> Result<Option<Vec<Relation>>, EmbedError> {
        Ok(Some(vec![self.0; pairs.len()]))
    }
}

struct Bank {
    engine: Engine,
    clock: Arc<VirtualClock>,
}

impl Bank {
    /// A bank whose verifier takes every two memories for the same, this sure.
    fn new(sure: f32) -> Bank {
        Bank::relating(Relation {
            same: sure,
            ..Default::default()
        })
    }

    /// A bank whose verifier takes every two memories for a conflict, as it may do with a repeated sentence.
    fn disagreeing() -> Bank {
        Bank::relating(Relation {
            conflicts: 0.98,
            ..Default::default()
        })
    }

    fn relating(relation: Relation) -> Bank {
        Bank::with(Always(relation))
    }

    fn with(verifier: impl Verifier + 'static) -> Bank {
        let clock = Arc::new(VirtualClock::new(T0));
        let mut cfg = EngineConfig::default();
        cfg.recall.verify_on_read = false;
        let engine =
            Engine::open(cfg, Arc::new(MemoryBackend::new()), clock.clone(), Arc::new(SeqIds::new(7))).with_verifier(Arc::new(verifier));
        let bank = Bank { engine, clock };
        bank.call(
            &Caller::admin("adm"),
            "AgentCreate",
            json!({"meta": {}, "input": {"agent_id": AGENT, "display_name": "A"}}),
        );
        bank
    }

    fn call(&self, caller: &Caller, method: &str, request: Value) -> Value {
        let reply = self
            .engine
            .handle_json(caller, method, &request.to_string())
            .to_amp_json()
            .to_value();
        assert!(reply["error"].is_null(), "{method}: {reply}");
        reply
    }

    /// Saves a memory a day after the one before. `change` may alter it before it is compared.
    fn save(&self, kind: &str, text: &str, change: impl FnOnce(&mut dyn WriteTxn, MemRid)) {
        self.save_as("dev", kind, text, change);
    }

    /// The same, written down by `writer`.
    fn save_as(&self, writer: &str, kind: &str, text: &str, change: impl FnOnce(&mut dyn WriteTxn, MemRid)) {
        self.queue(writer, kind, text);
        let store = self.engine.store(AGENT).unwrap().unwrap();
        let newest = self.rows().last().unwrap().rid;
        let mut txn = store.write(WriteOpts::default()).unwrap();
        change(txn.as_mut(), newest);
        txn.commit().unwrap();
        self.run();
    }

    /// Saves a memory without comparing it yet.
    fn queue(&self, writer: &str, kind: &str, text: &str) {
        self.clock.advance(DAY).unwrap();
        self.call(
            &Caller::agent(AGENT, writer),
            "Remember",
            json!({"meta": {"agent": AGENT}, "input": {"kind": kind, "text": text}}),
        );
    }

    fn run(&self) {
        run_pending(&self.engine, &AGENT.to_string(), true).unwrap();
    }

    fn fact(&self, text: &str) {
        self.save("fact", text, |_, _| {});
    }

    fn person(&self, name: &str) -> NodeRid {
        let identity = format!("chat:{}", name.to_lowercase());
        self.call(
            &Caller::admin("adm"),
            "EntityLink",
            json!({"meta": {"agent": AGENT}, "input": {"identity": identity, "name": name, "kind": "person"}}),
        );
        let store = self.engine.store(AGENT).unwrap().unwrap();
        let node = store.read().unwrap().node_by_identity(&identity).unwrap();
        node.unwrap().rid
    }

    /// Saves a fact that `name` said.
    fn said(&self, name: &str, text: &str) {
        let node = self.person(name);
        self.save("fact", text, |txn, memory| {
            let role = MentionRole::Author as i32;
            txn.put_mentions(&[MentionWrite {
                node,
                memory,
                role,
                at: T0,
            }])
            .unwrap();
        });
    }

    fn rows(&self) -> Vec<Memory> {
        let store = self.engine.store(AGENT).unwrap().unwrap();
        let mut rows = store.read().unwrap().memories(&(1..20).map(MemRid).collect::<Vec<_>>()).unwrap();
        rows.sort_by_key(|m| m.rid);
        rows
    }

    fn current(&self) -> Vec<String> {
        let active = |m: &Memory| m.status == Status::Active;
        self.rows().into_iter().filter(active).map(|m| m.text).collect()
    }

    fn links(&self, from: MemRid, kind: LinkType) -> Vec<MemRid> {
        let store = self.engine.store(AGENT).unwrap().unwrap();
        let txn = store.read().unwrap();
        let links = txn.links(&[from], Direction::Out, Some(&[kind]), 10).unwrap();
        links.into_iter().map(|l| l.to).collect()
    }
}

const PEANUTS: &str = "Adaeze is allergic to peanuts.";
const AGAIN: &str = "Before I forget it: Adaeze is allergic to peanuts.";

#[test]
fn a_fact_told_again_is_kept_once_and_counts_as_told_again() {
    let bank = Bank::new(0.97);
    bank.fact(PEANUTS);
    bank.clock.advance(400 * DAY).unwrap();
    bank.fact(AGAIN);
    let told = bank.clock.now_ms();
    assert_eq!(bank.current(), [PEANUTS]);

    // The newer one is still readable, and leads to the older one.
    let rows = bank.rows();
    let (older, newer) = (&rows[0], &rows[1]);
    assert_eq!((newer.status, newer.retired_reason), (Status::Retired, Some(RetiredReason::Merged)));
    assert_eq!(newer.text, AGAIN);
    assert_eq!(bank.links(newer.rid, LinkType::SameEvent), [older.rid]);
    // The same words from the same source are no second witness.
    assert!(bank.links(newer.rid, LinkType::Supports).is_empty());

    // The older one is as fresh as the last time it was told.
    let store = bank.engine.store(AGENT).unwrap().unwrap();
    let activations = store.read().unwrap().activations(&[older.rid]).unwrap();
    let uses = &activations[0].1.events;
    assert!(uses.iter().any(|&(at, _)| at == told), "{uses:?}");
}

/// Also when only one of the two has the mark, and in the same words.
#[test]
fn a_wish_told_again_replaces_the_older_one_and_says_the_same() {
    const WISH: &str = "Always answer in Spanish.";
    const MARK: &str = "standing-wish";
    for again in ["Always reply in Spanish, please.", WISH] {
        for marks in [[true, false], [false, true], [true, true]] {
            let bank = Bank::new(0.97);
            for (text, mark) in [WISH, again].into_iter().zip(marks) {
                bank.save("preference", text, |txn, rid| {
                    let tags = mark.then(|| vec![MARK.into()]);
                    txn.update_memories(&[MemoryChange {
                        rid,
                        tags,
                        ..Default::default()
                    }])
                    .unwrap();
                });
            }
            let case = format!("{again} {marks:?}");
            let rows = bank.rows();
            let (older, newer) = (&rows[0], &rows[1]);
            assert_eq!((newer.status, newer.valid_to), (Status::Active, None), "{case}");
            assert_eq!(newer.tags, [MARK], "{case}");
            assert_eq!((older.status, older.valid_to), (Status::Active, Some(newer.valid_from)), "{case}");
            assert_eq!(bank.links(newer.rid, LinkType::Supersedes), [older.rid], "{case}");
            assert_eq!(bank.links(older.rid, LinkType::SameEvent), [newer.rid], "{case}");
            assert!(bank.links(newer.rid, LinkType::Supports).is_empty(), "{case}");
        }
    }
}

#[test]
fn a_verifier_that_is_not_sure_links_them_only() {
    let bank = Bank::new(0.8);
    bank.fact(PEANUTS);
    bank.fact(AGAIN);
    assert_eq!(bank.current(), [PEANUTS, AGAIN]);
    let rows = bank.rows();
    assert_eq!(bank.links(rows[1].rid, LinkType::Supports), [rows[0].rid]);
}

#[test]
fn what_happened_twice_stays_twice() {
    // Also with a verifier that takes them for the same, and filed as facts.
    for [older, newer] in [
        ["I had a coffee on Monday.", "I had a coffee on Tuesday."],
        ["I had a coffee on Monday.", "I had a coffee."],
        ["I spent 8 euros on lunch.", "I spent 8 euros on lunch today."],
        ["I walked the dog.", "I walked the dog again."],
    ] {
        let bank = Bank::new(0.97);
        bank.fact(older);
        bank.fact(newer);
        assert_eq!(bank.current(), [older, newer]);
    }
    let bank = Bank::new(0.97);
    bank.save("event", "I had a coffee.", |_, _| {});
    bank.save("event", "By the way: I had a coffee.", |_, _| {});
    assert_eq!(bank.current().len(), 2);
    // A lesson is not retired into a fact that says the same.
    let bank = Bank::new(0.97);
    bank.fact(PEANUTS);
    bank.save("lesson", AGAIN, |_, _| {});
    assert_eq!(bank.current().len(), 2);
}

#[test]
fn what_two_people_said_stays_two_facts() {
    let bank = Bank::new(0.97);
    bank.said("Marta", "I prefer tea.");
    bank.said("Luis", "By the way: I prefer tea.");
    assert_eq!(bank.current().len(), 2);
    // Nor does what one said join what nobody is known to have said.
    for again in ["I prefer tea.", "By the way: I prefer tea."] {
        let bank = Bank::new(0.97);
        bank.fact("I prefer tea.");
        bank.said("Marta", again);
        assert_eq!(bank.current().len(), 2, "{again}");
    }
}

/// Conflicts and part updates that a third memory is linked to in one direction only.
#[test]
fn what_another_memory_disputes_or_partly_ends_is_not_retired() {
    for (kind, of) in [(LinkType::Contradicts, 0), (LinkType::Supersedes, 0), (LinkType::Supersedes, 2)] {
        let bank = Bank::new(0.97);
        bank.fact(PEANUTS);
        bank.fact("Jonas lives in Graz.");
        bank.save("fact", AGAIN, |txn, newest| {
            let link = Link {
                from: MemRid(2),
                kind,
                // The older one, or the one just saved.
                to: if of == 0 { MemRid(1) } else { newest },
                weight: 1.0,
                created_at: T0,
            };
            txn.put_links(&[link]).unwrap();
        });
        assert_eq!(bank.current().len(), 3, "{kind:?} of {of}");
    }
}

#[test]
fn the_same_sentence_written_down_by_another_is_kept_once_without_asking() {
    let bank = Bank::disagreeing();
    bank.fact("The printer uses port 9100.");
    bank.save_as("learner", "fact", "the printer uses  port 9100.", |_, _| {});
    assert_eq!(bank.current(), ["The printer uses port 9100."]);
    let rows = bank.rows();
    assert_eq!(bank.links(rows[1].rid, LinkType::SameEvent), [rows[0].rid]);
    assert!(bank.links(rows[1].rid, LinkType::Contradicts).is_empty());
}

#[test]
fn the_same_sentence_from_two_people_is_still_compared() {
    let bank = Bank::disagreeing();
    bank.said("Marta", "I prefer tea.");
    bank.said("Luis", "I prefer tea.");
    assert_eq!(bank.current().len(), 2);
    let rows = bank.rows();
    assert_eq!(bank.links(rows[1].rid, LinkType::Contradicts), [rows[0].rid]);
}

/// A newer "api" memory ends what an older one says of the api; rewordings of it say the same.
struct Versions;

impl Verifier for Versions {
    fn ready(&self) -> bool {
        true
    }
    fn verify(&self, pairs: &[(&str, &str)]) -> Result<Vec<VerifierScores>, EmbedError> {
        Ok(to_do(pairs))
    }
    fn relate(&self, pairs: &[(&str, &str)]) -> Result<Option<Vec<Relation>>, EmbedError> {
        let relate = |(newer, older): &(&str, &str)| {
            let (part, whole) = (!newer.contains("database"), older.contains("database"));
            // Two that both do, or both do not, speak of the database say the same.
            Relation {
                same: if part != whole { 0.95 } else { 0.0 },
                replaces: if part && whole { 1.0 } else { 0.0 },
                ..Default::default()
            }
        };
        Ok(Some(pairs.iter().map(relate).collect()))
    }
}

const BOTH: &str = "The api runs version 1. The database runs version 2.";

#[test]
fn what_ends_a_part_of_another_is_not_merged_away() {
    let bank = Bank::with(Versions);
    bank.fact("The api runs version 3.");
    bank.fact(BOTH);
    bank.fact("By the way: the api runs version 3.");
    assert_eq!(bank.current().len(), 3);
    let rows = bank.rows();
    let mut ended = bank.links(rows[2].rid, LinkType::Supersedes);
    ended.sort();
    assert_eq!(ended, [rows[0].rid, rows[1].rid]);
    // It held until version 1 was told, and again from its new day.
    assert_eq!(rows[0].valid_to, Some(rows[1].valid_from));
}

#[test]
fn what_is_told_again_after_a_part_of_it_ended_stays() {
    let bank = Bank::with(Versions);
    bank.fact(BOTH);
    bank.fact("The api runs version 3.");
    bank.fact(&format!("By the way: {BOTH}"));
    assert_eq!(bank.current().len(), 3);
}

/// Takes a sentence with a lead-in for the same as without it, and any other newer one for news that
/// ends the older one. It is this sure of each.
struct News {
    same: f32,
    replaces: f32,
}

impl Verifier for News {
    fn ready(&self) -> bool {
        true
    }
    fn verify(&self, pairs: &[(&str, &str)]) -> Result<Vec<VerifierScores>, EmbedError> {
        Ok(to_do(pairs))
    }
    fn relate(&self, pairs: &[(&str, &str)]) -> Result<Option<Vec<Relation>>, EmbedError> {
        let bare = |text: &str| text.trim_start_matches("By the way: ").to_lowercase();
        let relate = |(newer, older): &(&str, &str)| {
            let same = bare(newer) == bare(older);
            Relation {
                same: if same { self.same } else { 0.0 },
                replaces: if same { 0.0 } else { self.replaces },
                ..Default::default()
            }
        };
        Ok(Some(pairs.iter().map(relate).collect()))
    }
}

/// The news told again in other words stays current, or what it was told again from does: what it ends
/// is ended either way, whether each memory is compared as it comes or all of them later.
#[test]
fn news_told_again_still_ends_what_it_ends() {
    const NEWS: &str = "The api runs version 3.";
    let again = format!("By the way: {NEWS}");
    for older in ["The api runs version 1.", BOTH] {
        for (same, replaces) in [(0.99, 0.96), (0.95, 1.0)] {
            for queued in [false, true] {
                let bank = Bank::with(News { same, replaces });
                for text in [NEWS, older, &again] {
                    bank.queue("dev", "fact", text);
                    if !queued {
                        bank.run();
                    }
                }
                bank.run();
                let case = format!("{older} same {same} replaces {replaces} queued {queued}");
                let rows = bank.rows();
                assert_eq!((rows[2].status, rows[2].valid_to), (Status::Active, None), "{case}");
                let ended = rows[1].valid_to.is_some() || bank.links(rows[2].rid, LinkType::Supersedes).contains(&rows[1].rid);
                assert!(ended, "{case}");
            }
        }
    }
}
/// The same sentence from another writer says the same outright, which must not keep it from ending
/// what it ends.
#[test]
fn a_repeated_sentence_still_ends_what_it_ends() {
    const NEWS: &str = "The api runs version 3.";
    let bank = Bank::with(News {
        same: 0.95,
        replaces: 0.96,
    });
    bank.fact(BOTH);
    bank.fact(NEWS);
    bank.save_as("learner", "fact", NEWS, |_, _| {});
    let rows = bank.rows();
    assert_eq!(rows[2].status, Status::Active);
    assert_eq!(bank.links(rows[2].rid, LinkType::Supersedes), [rows[0].rid]);
}

/// Takes every newer memory for the same as the older one, and the other way round as sure as `back`.
/// The pair `older` starts the question asked the other way round.
struct SecondLook {
    older: &'static str,
    back: f32,
    busy: bool,
}

impl Verifier for SecondLook {
    fn ready(&self) -> bool {
        true
    }
    fn verify(&self, pairs: &[(&str, &str)]) -> Result<Vec<VerifierScores>, EmbedError> {
        Ok(to_do(pairs))
    }
    fn verify_within(&self, pairs: &[(&str, &str)], _: Duration) -> Result<Option<Vec<VerifierScores>>, EmbedError> {
        Ok((!self.busy).then(|| to_do(pairs)))
    }
    fn relate(&self, pairs: &[(&str, &str)]) -> Result<Option<Vec<Relation>>, EmbedError> {
        let relate = |(first, _): &(&str, &str)| Relation {
            same: if *first == self.older { self.back } else { 0.95 },
            ..Default::default()
        };
        Ok(Some(pairs.iter().map(relate).collect()))
    }
}

/// Saves `older`, then `newer`, and returns what is current. Two that stay are linked all the same.
fn told(older: &'static str, newer: &str, back: f32, busy: bool) -> usize {
    let bank = Bank::with(SecondLook { older, back, busy });
    bank.fact(older);
    bank.fact(newer);
    let rows = bank.rows();
    let current = bank.current().len();
    if current == 2 {
        assert_eq!(bank.links(rows[1].rid, LinkType::Supports), [rows[0].rid]);
    }
    current
}

#[test]
fn what_says_the_same_in_one_direction_only_stays() {
    let older = "The boat is moored in the north harbor.";
    let newer = "By the way: the boat is moored in the north harbor, at the far end.";
    assert_eq!(told(older, newer, 0.95, false), 1);
    assert_eq!(told(older, newer, 0.8, false), 2);
}

#[test]
fn something_to_do_is_not_merged_into_the_fact_it_names() {
    let older = "The draft of the menu is called Harbor.";
    assert_eq!(
        told(older, "I have to shorten the draft of the menu called Harbor.", 0.95, false),
        2
    );
    let older = "I have to call the baker.";
    assert_eq!(told(older, "By the way: I have to call the baker.", 0.95, false), 1);
}

#[test]
fn a_busy_verifier_merges_nothing_in_other_words() {
    let older = "The boat is moored in the north harbor.";
    assert_eq!(told(older, "By the way: the boat is moored in the north harbor.", 0.95, true), 2);
}
