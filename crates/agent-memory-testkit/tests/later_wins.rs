//! Of two memories that disagree and that nobody else said, the later one is an update if the curator finds it
//! likelier than not that the older one is over. That one stays readable as the past. Every other two that
//! disagree stay, as a conflict. Where the verifier says that the later one replaces the older, the curator can object.
#![forbid(unsafe_code)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use agent_memory_core::pipeline::run_pending;
use agent_memory_core::ports::{
    Clock, CuratorAction, EmbedError, ExistingMemoryView, MemoryCurator, Relation, SeqIds, Verifier, VerifierScores, VirtualClock,
};
use agent_memory_core::proto::v1::MentionRole;
use agent_memory_core::storage::*;
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_store_memory::MemoryBackend;
use serde_json::{json, Value};

const AGENT: &str = "agt";
const DAY: i64 = 86_400_000;
const T0: i64 = 1_760_054_400_000; // 2025-10-10

/// Finds this relation between a memory and an older one.
struct Relates<F>(F);

impl<F: Fn(&str, &str) -> Relation + Send + Sync> Verifier for Relates<F> {
    fn ready(&self) -> bool {
        true
    }
    fn verify(&self, pairs: &[(&str, &str)]) -> Result<Vec<VerifierScores>, EmbedError> {
        // Asked before a merge whether both are something to do: neither is.
        Ok(vec![VerifierScores::default(); pairs.len()])
    }
    fn relate(&self, pairs: &[(&str, &str)]) -> Result<Option<Vec<Relation>>, EmbedError> {
        Ok(Some(pairs.iter().map(|(newer, older)| self.0(newer, older)).collect()))
    }
}

/// Percent of a curator that answers something else.
const CANNOT_TELL: usize = 999;

/// Finds it this likely, in percent, that any older memory is over.
struct Over {
    odds: Arc<AtomicUsize>,
    asked: Arc<AtomicUsize>,
}

impl MemoryCurator for Over {
    fn reconcile(&self, _: &str, _: &[ExistingMemoryView]) -> Result<Vec<CuratorAction>, String> {
        panic!("not asked to write");
    }
    fn outdated(&self, _: &str, older: &[&str]) -> Result<Option<Vec<f32>>, String> {
        self.asked.fetch_add(older.len(), Ordering::SeqCst);
        if self.odds.load(Ordering::SeqCst) == CANNOT_TELL {
            return Ok(None);
        }
        Ok(Some(vec![self.odds.load(Ordering::SeqCst) as f32 / 100.0; older.len()]))
    }
}

struct Bank {
    odds: Arc<AtomicUsize>,
    asked: Arc<AtomicUsize>,
    engine: Engine,
    clock: Arc<VirtualClock>,
}

impl Bank {
    /// The verifier calls every pair a conflict, this sure.
    fn new(sure: f32, odds: f32) -> Bank {
        let conflict = Relation {
            conflicts: sure,
            ..Default::default()
        };
        Bank::with(move |_, _| conflict, odds, false)
    }

    fn with(relation: impl Fn(&str, &str) -> Relation + Send + Sync + 'static, odds: f32, check_saved_facts: bool) -> Bank {
        let clock = Arc::new(VirtualClock::new(T0));
        let mut cfg = EngineConfig::default();
        cfg.recall.verify_on_read = false;
        cfg.check_saved_facts = check_saved_facts;
        let percent = if odds.is_nan() {
            CANNOT_TELL
        } else {
            (odds * 100.0).round() as usize
        };
        let odds = Arc::new(AtomicUsize::new(percent));
        let asked = Arc::new(AtomicUsize::new(0));
        let over = Over {
            odds: odds.clone(),
            asked: asked.clone(),
        };
        let engine = Engine::open(cfg, Arc::new(MemoryBackend::new()), clock.clone(), Arc::new(SeqIds::new(7)))
            .with_verifier(Arc::new(Relates(relation)))
            .with_curator(Arc::new(over));
        let bank = Bank {
            odds,
            asked,
            engine,
            clock,
        };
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

    fn agent(&self, method: &str, input: Value) -> Value {
        self.call(
            &Caller::agent(AGENT, "dev"),
            method,
            json!({"meta": {"agent": AGENT}, "input": input}),
        )
    }

    /// Saves a memory a day after the one before. `change` may alter it before it is compared.
    fn save(&self, input: Value, change: impl FnOnce(&mut dyn WriteTxn, MemRid)) {
        self.clock.advance(DAY).unwrap();
        self.agent("Remember", input);
        let store = self.engine.store(AGENT).unwrap().unwrap();
        let newest = self.rows().last().unwrap().rid;
        let mut txn = store.write(WriteOpts::default()).unwrap();
        change(txn.as_mut(), newest);
        txn.commit().unwrap();
        run_pending(&self.engine, &AGENT.to_string(), true).unwrap();
    }

    fn fact(&self, text: &str) {
        self.save(json!({"kind": "fact", "text": text}), |_, _| {});
    }

    fn said_by(&self, node: NodeRid, text: &str) {
        self.save(json!({"kind": "fact", "text": text}), |txn, memory| {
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

    fn rows(&self) -> Vec<Memory> {
        let store = self.engine.store(AGENT).unwrap().unwrap();
        let mut rows = store.read().unwrap().memories(&(1..20).map(MemRid).collect::<Vec<_>>()).unwrap();
        rows.sort_by_key(|m| m.rid);
        rows
    }

    fn current(&self) -> Vec<String> {
        let now = self.clock.now_ms();
        self.rows()
            .into_iter()
            .filter(|m| m.valid_at(now) && m.retired_at.is_none())
            .map(|m| m.text)
            .collect()
    }

    fn conflicts(&self) -> usize {
        let rids: Vec<MemRid> = self.rows().iter().map(|m| m.rid).collect();
        let store = self.engine.store(AGENT).unwrap().unwrap();
        let txn = store.read().unwrap();
        let links = txn.links(&rids, Direction::Out, Some(&[LinkType::Contradicts]), 100).unwrap();
        links.len() / 2
    }
}

const OSLO: &str = "The archive server runs in Oslo.";
const TURIN: &str = "The archive server runs in Turin.";

/// What is current after `older` and then `newer` were saved, and the number of conflicts.
fn after(sure: f32, odds: f32, older: &str, newer: &str) -> (Vec<String>, usize) {
    let bank = Bank::new(sure, odds);
    bank.fact(older);
    bank.fact(newer);
    (bank.current(), bank.conflicts())
}

#[test]
fn the_later_of_two_that_disagree_is_an_update_if_the_curator_thinks_so_too() {
    let both = || vec![OSLO.to_string(), TURIN.to_string()];
    assert_eq!(after(0.97, 0.6, OSLO, TURIN), (vec![TURIN.to_string()], 0));
    // "Restarted it: the disk was full", "Restarted it: a slow query": both stay true.
    assert_eq!(after(0.97, 0.4, OSLO, TURIN), (both(), 1));
    // A verifier that is not sure needs a curator that is.
    assert_eq!(after(0.8, 0.6, OSLO, TURIN), (both(), 1));
    // A curator that can't tell.
    assert_eq!(after(0.97, f32::NAN, OSLO, TURIN), (both(), 1));
}

#[test]
fn a_third_and_a_returning_value_close_the_one_before() {
    let bank = Bank::new(0.97, 0.6);
    for text in [OSLO, TURIN, "The archive server runs in Ghent.", OSLO] {
        bank.fact(text);
        assert_eq!(bank.current(), [text]);
    }
}

#[test]
fn several_values_that_stayed_open_all_close() {
    let bank = Bank::new(0.97, 0.6);
    bank.odds.store(0, Ordering::SeqCst);
    bank.fact(OSLO);
    bank.fact(TURIN);
    assert_eq!(bank.current(), [OSLO, TURIN]);
    bank.odds.store(60, Ordering::SeqCst);
    bank.fact("The archive server runs in Ghent.");
    assert_eq!(bank.current(), ["The archive server runs in Ghent."]);
}

#[test]
fn a_saved_fact_wakes_the_curator_only_if_it_disagrees_with_something() {
    let bank = Bank::new(0.8, 0.6);
    bank.fact(OSLO);
    bank.fact(TURIN);
    assert_eq!(bank.asked.load(Ordering::SeqCst), 0, "not sure enough");
    let bank = Bank::new(0.97, 0.6);
    bank.fact(OSLO);
    bank.fact(TURIN);
    assert_eq!(bank.asked.load(Ordering::SeqCst), 1);
}

#[test]
fn the_older_value_is_still_there_as_the_past() {
    let bank = Bank::new(0.97, 0.6);
    bank.fact(OSLO);
    bank.fact(TURIN);
    let found = |as_of: Option<&str>| {
        let mut input = json!({"query": "Where does the archive server run?"});
        if let Some(t) = as_of {
            input["as_of"] = json!(t);
        }
        let reply = bank.agent("Recall", input);
        let memories = reply["data"]["memories"].as_array().cloned().unwrap_or_default();
        memories.iter().map(|m| m["text"].as_str().unwrap().to_string()).collect::<Vec<_>>()
    };
    assert_eq!(found(None), [TURIN]);
    assert_eq!(found(Some("2025-10-11T12:00:00.000Z")), [OSLO]);
}

#[test]
fn what_somebody_else_said_stays_as_a_conflict() {
    let cases = [
        (Some("Marta"), Some("Marta"), 1),
        (Some("Marta"), Some("Henrik"), 2),
        (Some("Marta"), None, 2),
        (None, Some("Marta"), 2),
    ];
    for (one, other, left) in cases {
        let bank = Bank::new(0.97, 0.6);
        for (who, text) in [(one, OSLO), (other, TURIN)] {
            match who {
                Some(name) => bank.said_by(bank.person(name), text),
                None => bank.fact(text),
            }
        }
        assert_eq!((bank.current().len(), bank.conflicts()), (left, left - 1), "{one:?} and {other:?}");
        assert_eq!(bank.asked.load(Ordering::SeqCst), 2 - left, "{one:?} and {other:?}");
    }
}

#[test]
fn a_dispute_with_somebody_else_keeps_nobodys_own_older_value_open() {
    let bank = Bank::new(0.97, 0.6);
    let (marta, henrik) = (bank.person("Marta"), bank.person("Henrik"));
    let ghent = "The archive server runs in Ghent.";
    bank.said_by(marta, OSLO);
    bank.said_by(henrik, ghent);
    bank.said_by(marta, TURIN);
    assert_eq!(bank.current(), [ghent, TURIN]);
}

#[test]
fn facts_that_wait_together_are_settled_in_their_order() {
    let bank = Bank::new(0.97, 0.6);
    for text in [OSLO, "The archive server runs in Ghent.", TURIN] {
        bank.clock.advance(DAY).unwrap();
        bank.agent("Remember", json!({"kind": "fact", "text": text}));
    }
    run_pending(&bank.engine, &AGENT.to_string(), true).unwrap();
    // The links from before each older one was closed are left over. Recall needs both to be current for a conflict.
    assert_eq!(bank.current(), [TURIN]);
}

#[test]
fn a_note_with_more_to_say_neither_closes_nor_is_closed() {
    let detail = "It was moved there in spring, together with the two printers and the old scanner.";
    let (short, long) = (
        json!({"kind": "fact", "text": OSLO}),
        json!({"kind": "fact", "text": TURIN, "detail": detail}),
    );
    for (first, second) in [(&short, &long), (&long, &short)] {
        let bank = Bank::new(0.97, 1.0);
        bank.save(first.clone(), |_, _| {});
        bank.save(second.clone(), |_, _| {});
        assert_eq!((bank.current().len(), bank.conflicts()), (2, 1));
        assert_eq!(bank.asked.load(Ordering::SeqCst), 0);
    }
}

#[test]
fn a_less_trusted_source_an_event_or_an_earlier_time_closes_nothing() {
    let bank = Bank::new(0.97, 1.0);
    let input = json!({"kind": "fact", "text": OSLO});
    bank.call(&Caller::admin("adm"), "Remember", json!({"meta": {"agent": AGENT}, "input": input}));
    bank.fact(TURIN);
    assert_eq!((bank.current().len(), bank.conflicts()), (2, 1), "less trusted");
    assert_eq!(bank.asked.load(Ordering::SeqCst), 0, "less trusted");

    let bank = Bank::new(0.97, 1.0);
    bank.save(json!({"kind": "event", "text": OSLO}), |_, _| {});
    bank.fact(TURIN);
    assert_eq!(bank.current().len(), 2, "an event");

    // Told later about an earlier time: what was saved before is the newer fact, and stays.
    let bank = Bank::new(0.97, 1.0);
    bank.fact(OSLO);
    let earlier = json!({"kind": "fact", "text": TURIN, "valid_from": "2024-01-05T00:00:00.000Z"});
    bank.save(earlier, |_, _| {});
    assert_eq!((bank.current().len(), bank.conflicts()), (2, 1), "an earlier time");
    assert_eq!(bank.asked.load(Ordering::SeqCst), 0);
}

/// What is current after a memory and then one that the verifier surely takes for its end, and how often the curator was asked.
fn replaced(odds: f32, check_saved_facts: bool) -> (Vec<String>, usize) {
    let replaces = Relation {
        replaces: 0.97,
        ..Default::default()
    };
    let bank = Bank::with(move |_, _| replaces, odds, check_saved_facts);
    bank.fact("I play golf at the weekend.");
    bank.fact("He gave up golf as well.");
    assert_eq!(bank.conflicts(), 0);
    (bank.current(), bank.asked.load(Ordering::SeqCst))
}

#[test]
fn what_the_verifier_takes_for_over_stays_if_the_curator_is_sure_that_it_holds() {
    let news = || vec!["He gave up golf as well.".to_string()];
    let both = || vec!["I play golf at the weekend.".to_string(), "He gave up golf as well.".to_string()];
    assert_eq!(replaced(0.05, true), (both(), 1));
    assert_eq!(replaced(0.2, true), (news(), 1));
    // Where the curator can't tell or isn't to be woken, the verifier decides alone.
    assert_eq!(replaced(f32::NAN, true).0, news());
    assert_eq!(replaced(0.05, false), (news(), 0));
}

#[test]
fn news_about_one_item_of_a_list_is_linked_to_it_whatever_the_curator_says_of_the_whole() {
    let replaces = Relation {
        replaces: 0.97,
        ..Default::default()
    };
    let bank = Bank::with(move |_, _| replaces, 0.02, true);
    let list = "Depot North runs v7.1; Depot South runs v7.2; Depot West runs v7.3.";
    let news = "Depot South runs v7.4.";
    bank.fact(list);
    bank.fact(news);
    assert_eq!(bank.current(), [list, news]);
    assert_eq!(bank.asked.load(Ordering::SeqCst), 0);
    let store = bank.engine.store(AGENT).unwrap().unwrap();
    let txn = store.read().unwrap();
    let links = txn
        .links(&[MemRid(1), MemRid(2)], Direction::Out, Some(&[LinkType::Supersedes]), 10)
        .unwrap();
    assert_eq!(links.len(), 1);
}

#[test]
fn news_that_the_curator_objects_to_is_not_merged_into_what_was_said_before() {
    // The curator doesn't see that the second and the third end the one before. The third says the same as the first.
    let given_up = |text: &str| text.contains(" up ");
    let relation = move |newer: &str, older: &str| match given_up(newer) == given_up(older) {
        true => Relation {
            same: 0.97,
            ..Default::default()
        },
        false => Relation {
            replaces: 0.97,
            ..Default::default()
        },
    };
    let texts = [
        "We gave up the backups to tape.",
        "We write the backups to tape.",
        "We have given up the backups to tape.",
    ];
    let bank = Bank::with(relation, 0.0, true);
    texts.iter().for_each(|text| bank.fact(text));
    assert_eq!(bank.current(), texts);
    // It would be otherwise.
    let bank = Bank::with(relation, 0.0, true);
    [texts[0], texts[2]].iter().for_each(|text| bank.fact(text));
    assert_eq!(bank.current(), [texts[0]]);
}
