//! What feedback does over several turns, on both backends: the agent recalls, says which memories
//! helped or misled it, and asks again in other words. Rules and conflicts stay visible whatever the
//! agent said about them.
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::ports::{CuratorAction, ExistingMemoryView, MemoryCurator, SeqIds, VirtualClock};
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_testkit::BackendKind;
use serde_json::{json, Value};

const AGENT: &str = "agt";

/// Reports the two invoice memories as a disagreement.
struct Conflict;

impl MemoryCurator for Conflict {
    fn reconcile(&self, _observation: &str, existing: &[ExistingMemoryView]) -> Result<Vec<CuratorAction>, String> {
        let of = |word: &str| existing.iter().find(|m| m.text.contains(word)).map(|m| m.r#ref.clone());
        Ok(of("240")
            .zip(of("315"))
            .map(|(ref_a, ref_b)| CuratorAction::FlagConflict {
                ref_a,
                ref_b,
                slot: "march_invoice".into(),
            })
            .into_iter()
            .collect())
    }
}

struct Fx {
    engine: Engine,
    _dir: Option<agent_memory_testkit::backends::TempDir>,
}

fn both(test: fn(&Fx)) {
    for kind in [BackendKind::Memory, BackendKind::SqliteNormal] {
        let inst = kind.make().unwrap();
        let clock = Arc::new(VirtualClock::new(1_796_256_000_000));
        let engine = Engine::open(EngineConfig::default(), inst.backend, clock, Arc::new(SeqIds::new(9))).with_curator(Arc::new(Conflict));
        let f = Fx { engine, _dir: inst.dir };
        f.admin("AgentCreate", json!({}), json!({"agent_id": AGENT, "display_name": "A"}));
        test(&f);
    }
}

impl Fx {
    fn call(&self, c: &Caller, method: &str, meta: Value, input: Value) -> Value {
        let request = json!({"meta": meta, "input": input}).to_string();
        let r = self.engine.handle_json(c, method, &request).to_amp_json().to_value();
        assert!(r["error"].is_null(), "{method}: {r}");
        r["data"].clone()
    }

    fn admin(&self, method: &str, meta: Value, input: Value) -> Value {
        self.call(&Caller::admin("adm"), method, meta, input)
    }

    fn agent(&self, method: &str, input: Value) -> Value {
        self.call(&Caller::agent(AGENT, "dev"), method, json!({"agent": AGENT}), input)
    }

    fn remember(&self, text: &str, kind: &str) -> String {
        let d = self.agent("Remember", json!({"text": text, "kind": kind}));
        d["written"][0]["ref"].as_str().unwrap().to_string()
    }

    fn settle(&self) {
        agent_memory_core::pipeline::run_pending(&self.engine, &AGENT.to_string(), true).unwrap();
    }

    /// The refs that Recall returns, best first.
    fn recall(&self, query: &str) -> Vec<String> {
        let d = self.agent("Recall", json!({"query": query}));
        let memories = d["memories"].as_array().cloned().unwrap_or_default();
        memories.iter().map(|m| m["ref"].as_str().unwrap().to_string()).collect()
    }
}

fn place(refs: &[String], r: &str) -> usize {
    refs.iter().position(|x| x == r).unwrap_or_else(|| panic!("{r} is not in {refs:?}"))
}

#[test]
fn ratings_count_when_the_outcome_has_no_lesson() {
    both(|f| {
        let a = f.remember("Flaky payment test: seed the clock before the run.", "lesson");
        f.settle();
        let d = f.agent("Reflect", json!({"outcome": "success", "helped": [a]}));
        assert_eq!(d["feedback_applied"], 1, "{d}");
        assert_eq!(d["text"], "ok 1 judged; the outcome was not kept, it needs a lesson\n");
    });
}

const REWORDED: [&str; 2] = [
    "how should I fix the flaky payment test",
    "what do we do about the flaky payment test",
];

#[test]
fn a_lesson_that_helped_twice_passes_one_that_nobody_rated() {
    both(|f| {
        let helped = f.remember("Flaky payment test: seed the clock before the run.", "lesson");
        let unrated = f.remember("Flaky payment test: raise the timeout before the run.", "lesson");
        f.settle();
        // Rate the one that starts behind, so that only the ratings can move it.
        let first = f.recall("flaky payment test");
        let (behind, ahead) = if place(&first, &helped) > place(&first, &unrated) {
            (helped, unrated)
        } else {
            (unrated, helped)
        };
        for _ in 0..2 {
            f.agent("Reflect", json!({"outcome": "success", "helped": [behind]}));
            f.settle();
        }
        for query in REWORDED {
            let now = f.recall(query);
            assert!(place(&now, &behind) < place(&now, &ahead), "{query}: {now:?}");
        }
    });
}

#[test]
fn a_memory_that_misled_falls_behind_but_stays_in_the_answer() {
    both(|f| {
        let a = f.remember("Flaky payment test: seed the clock before the run.", "fact");
        let b = f.remember("Flaky payment test: raise the timeout before the run.", "fact");
        f.settle();
        let first = f.recall("flaky payment test");
        let (ahead, behind) = if place(&first, &a) < place(&first, &b) { (a, b) } else { (b, a) };
        f.agent("Reflect", json!({"outcome": "failure", "misled": [ahead]}));
        for query in REWORDED {
            let now = f.recall(query);
            assert!(place(&now, &ahead) > place(&now, &behind), "{query}: {now:?}");
        }
        // Helpful after all: the mark goes.
        f.agent("Reflect", json!({"outcome": "success", "helped": [ahead]}));
        let d = f.agent("Recall", json!({"query": REWORDED[0]}));
        assert!(!d.to_string().contains("\"feedback\":{"), "{d}");
    });
}

#[test]
fn bad_ratings_hide_neither_a_rule_nor_a_conflict() {
    both(|f| {
        let rule = f.admin(
            "RuleAdd",
            json!({"agent": AGENT}),
            json!({"rule": {"text": "Never pay an invoice on a Friday", "polarity": "forbid", "target": "Invoices", "scope": "always"}}),
        );
        let rule = rule["rule"]["ref"].as_str().unwrap().to_string();
        let a = f.remember("The March invoice states 240 euros.", "fact");
        let b = f.remember("The March invoice states 315 euros.", "fact");
        f.settle();
        let report = f.engine.reconcile_observation(&AGENT.to_string(), "March invoice", 50).unwrap();
        assert_eq!(report.conflicts_flagged, 1);
        let ask = || f.agent("Recall", json!({"query": "What does the March invoice state?"}));
        let check = |d: &Value, turn: usize| {
            assert_eq!(d["answer_status"], "conflict", "turn {turn}: {d}");
            assert_eq!(d["memories"].as_array().map(Vec::len), Some(2), "turn {turn}: {d}");
            assert!(d["rules"].to_string().contains(&rule), "turn {turn}: {d}");
        };
        check(&ask(), 0);
        for turn in 1..=3 {
            f.agent("Reflect", json!({"outcome": "failure", "misled": [a, b, rule]}));
            f.settle();
            check(&ask(), turn);
        }
    });
}
