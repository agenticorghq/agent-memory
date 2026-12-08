//! F1 through the engine on both backends ([plan](../../../docs/plans/f1-feedback.md)): a harmful
//! or irrelevant verdict demotes the memory in recall, for questions like the one given or for any
//! question, without hiding it; the demotion fades, a helpful verdict lifts it, recall tells the
//! agent, `as_of` before the mark ignores it; a hook's outcome is recorded without signals.
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::storage::*;
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_testkit::BackendKind;
use serde_json::{json, Value};

const T0: i64 = 1_796_256_000_000;
const DAY: i64 = 86_400_000;
const AGENT: &str = "agt";

const Q: &str = "how do we deploy the billing service";

struct Fx {
    engine: Arc<Engine>,
    clock: Arc<VirtualClock>,
    _dir: Option<agent_memory_testkit::backends::TempDir>,
}

fn fx(kind: BackendKind) -> Fx {
    let inst = kind.make().unwrap();
    let clock = Arc::new(VirtualClock::new(T0));
    let engine = Engine::open(EngineConfig::default(), inst.backend, clock.clone(), Arc::new(SeqIds::new(9)));
    let f = Fx {
        engine: Arc::new(engine),
        clock,
        _dir: inst.dir,
    };
    let r = f.call(
        &Caller::admin("adm"),
        "AgentCreate",
        json!({"meta": {}, "input": {"agent_id": AGENT, "display_name": "A"}}),
    );
    assert!(r["error"].is_null(), "{r}");
    f
}

fn both(test: fn(BackendKind)) {
    test(BackendKind::Memory);
    test(BackendKind::SqliteNormal);
}

impl Fx {
    fn call(&self, c: &Caller, method: &str, req: Value) -> Value {
        self.engine.handle_json(c, method, &req.to_string()).to_amp_json().to_value()
    }

    fn agent(&self, method: &str, input: Value) -> Value {
        self.call(
            &Caller::agent(AGENT, "dev_agt"),
            method,
            json!({"meta": {"agent": AGENT}, "input": input}),
        )
    }

    fn host(&self, method: &str, input: Value) -> Value {
        self.call(
            &Caller::admin("adm"),
            method,
            json!({"meta": {"agent": AGENT, "content_trust": "system"}, "input": input}),
        )
    }

    fn remember(&self, text: &str) -> String {
        let r = self.agent("Remember", json!({"text": text, "kind": "fact"}));
        assert!(r["error"].is_null(), "{r}");
        r["data"]["written"][0]["ref"].as_str().unwrap().to_string()
    }

    fn settle(&self) {
        agent_memory_core::pipeline::run_pending(&self.engine, &AGENT.to_string(), true).unwrap();
    }

    fn recall(&self, input: Value) -> Value {
        let r = self.agent("Recall", input);
        assert!(r["error"].is_null(), "{r}");
        r["data"].clone()
    }

    /// The memory's entry in a recall for `query` (it must be there: demoted, never hidden).
    fn hit(&self, query: &str, r: &str) -> Value {
        let d = self.recall(json!({"query": query}));
        d["memories"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["ref"] == r)
            .cloned()
            .unwrap_or_else(|| panic!("{r} missing from the recall of {query:?}: {d}"))
    }

    fn score(&self, query: &str, r: &str) -> f64 {
        self.hit(query, r)["score"].as_f64().unwrap()
    }

    fn feedback(&self, input: Value) -> Value {
        self.agent("Feedback", input)
    }

    fn rid(&self, r: &str) -> MemRid {
        let store = self.engine.store(AGENT).unwrap().unwrap();
        let read = store.read().unwrap();
        read.by_ref(r).unwrap()[0]
    }

    fn marks(&self, r: &str) -> Vec<FeedbackMark> {
        let rid = self.rid(r);
        let store = self.engine.store(AGENT).unwrap().unwrap();
        let read = store.read().unwrap();
        read.feedback_marks(&[rid]).unwrap()
    }

    fn signals(&self, r: &str) -> Vec<SignalWrite> {
        let rid = self.rid(r);
        let store = self.engine.store(AGENT).unwrap().unwrap();
        let read = store.read().unwrap();
        read.signals_in(&[rid]).unwrap()
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-3 * b.abs().max(1e-9)
}

/// The deploy memory and a second one on the same topic, settled.
fn setup(f: &Fx) -> (String, String) {
    let a = f.remember("The billing service is deployed with the blue-green deploy script.");
    let b = f.remember("Billing invoices are stored in the invoices bucket, one PDF per month.");
    f.settle();
    (a, b)
}

#[test]
fn irrelevant_for_a_question_demotes_on_that_question_and_its_rewordings_only() {
    both(|k| {
        let f = fx(k);
        let (a, _) = setup(&f);
        let other = "billing service invoices bucket";
        let (before, reworded_before, other_before) = (f.score(Q, &a), f.score("deploying the billing service", &a), f.score(other, &a));
        let r = f.feedback(json!({"refs": [a], "verdict": "irrelevant", "query": Q}));
        assert!(r["error"].is_null(), "{k:?}: {r}");
        assert_eq!(r["data"]["applied"], 1);
        let m = f.marks(&a);
        assert_eq!(m.len(), 1, "{k:?}");
        assert!(!m[0].any && !m[0].terms.is_empty() && m[0].at == T0);
        // Halved on the question and on a rewording; an unrelated question is untouched.
        assert!(close(f.score(Q, &a), before * 0.5), "{k:?}: {} vs {before}", f.score(Q, &a));
        assert!(close(f.score("deploying the billing service", &a), reworded_before * 0.5), "{k:?}");
        assert!(close(f.score(other, &a), other_before), "{k:?}");
        // Still there, and the agent is told.
        let h = f.hit(Q, &a);
        assert_eq!(h["feedback"]["verdict"], "irrelevant", "{k:?}: {h}");
        assert_eq!(h["feedback"]["scope"], "query", "{k:?}: {h}");
        let r = f.call(
            &Caller::agent(AGENT, "dev_agt"),
            "Recall",
            json!({"meta": {"agent": AGENT, "render": "text"}, "input": {"query": Q}}),
        );
        let text = r["data"]["text"].as_str().unwrap_or_else(|| panic!("{r}")).to_string();
        let line = text.lines().find(|l| l.contains(&a)).unwrap();
        assert!(
            line.ends_with("[marked not relevant on 2026-12-03 for a similar question]"),
            "{k:?}: {line}"
        );
        assert!(f.hit(other, &a).get("feedback").is_none_or(Value::is_null), "{k:?}");
    });
}

#[test]
fn the_demotion_fades_and_a_helpful_verdict_lifts_it() {
    both(|k| {
        let f = fx(k);
        let (a, _) = setup(&f);
        let before = f.score(Q, &a);
        f.feedback(json!({"refs": [a], "verdict": "irrelevant", "query": Q}));
        f.clock.advance(30 * DAY).unwrap();
        // The memory's own activation is unchanged by a negative verdict, so the ratio is D alone.
        let fresh = f.score(Q, &a);
        assert!(fresh > before * 0.5, "{k:?}: the demotion fades ({fresh} vs {before})");
        // An as_of recall before the mark ignores it.
        let past = f.recall(json!({"query": Q, "as_of": agent_memory_proto::time::format_ms(T0 - 1)}));
        let entry = past["memories"].as_array().unwrap().iter().find(|m| m["ref"] == a).cloned();
        if let Some(e) = entry {
            assert!(e.get("feedback").is_none_or(Value::is_null), "{k:?}: {e}");
        }
        let r = f.feedback(json!({"refs": [a], "verdict": "helpful"}));
        assert!(r["error"].is_null(), "{k:?}: {r}");
        assert!(f.marks(&a).is_empty(), "{k:?}: helpful clears the marks");
        assert!(f.hit(Q, &a).get("feedback").is_none_or(Value::is_null), "{k:?}");
    });
}

#[test]
fn any_scope_and_reflect_demote_everywhere() {
    both(|k| {
        let f = fx(k);
        let (a, b) = setup(&f);
        let other = "billing invoices bucket";
        let before = f.score(other, &a);
        let r = f.feedback(json!({"refs": [a], "verdict": "harmful", "scope": "any"}));
        assert!(r["error"].is_null(), "{k:?}: {r}");
        assert!(close(f.score(other, &a), before * 0.5), "{k:?}");
        let h = f.hit(other, &a);
        assert_eq!(h["feedback"]["scope"], "any", "{k:?}: {h}");
        assert_eq!(h["feedback"]["verdict"], "harmful", "{k:?}: {h}");
        // No query and no scope: any question.
        f.feedback(json!({"refs": [b], "verdict": "irrelevant"}));
        assert!(f.marks(&b)[0].any, "{k:?}");
        // reflect's irrelevant marks for any question; its helped clears.
        let r = f.agent("Reflect", json!({"irrelevant": [a]}));
        assert!(r["error"].is_null(), "{k:?}: {r}");
        assert_eq!(f.marks(&a).len(), 2, "{k:?}");
        let r = f.agent("Reflect", json!({"helped": [a, b]}));
        assert!(r["error"].is_null(), "{k:?}: {r}");
        assert!(f.marks(&a).is_empty() && f.marks(&b).is_empty(), "{k:?}");
    });
}

#[test]
fn invalid_feedback_is_refused() {
    both(|k| {
        let f = fx(k);
        let (a, _) = setup(&f);
        let code = |r: Value| r["error"]["code"].as_str().unwrap_or("").to_string();
        assert_eq!(
            code(f.feedback(json!({"refs": [a], "verdict": "irrelevant", "scope": "query"}))),
            "invalid_input",
            "{k:?}"
        );
        assert_eq!(
            code(f.feedback(json!({"refs": [a], "verdict": "helpful", "query": Q}))),
            "invalid_input",
            "{k:?}"
        );
        assert_eq!(
            code(f.feedback(json!({"refs": [a], "verdict": "irrelevant", "query": "what is the"}))),
            "invalid_input",
            "{k:?}"
        );
        assert!(f.marks(&a).is_empty(), "{k:?}: nothing was written");
    });
}

#[test]
fn a_hook_outcome_is_recorded_without_signals_and_a_host_outcome_keeps_them() {
    both(|k| {
        let f = fx(k);
        let earlier = f.remember("The invoice migration renames the totals column.");
        let ev = |summary: &str| json!({"events": [{"outcome": {"source_kind": "ci", "outcome": "failure", "summary": summary, "refs": [earlier]}}]});
        let r = f.agent("Capture", ev("CI failed on the invoice migration"));
        assert!(r["error"].is_null(), "{k:?}: {r}");
        let hook = r["data"]["accepted"][0]["ref"].as_str().unwrap().to_string();
        let r = f.host("Capture", ev("CI failed again on the invoice migration"));
        assert!(r["error"].is_null(), "{k:?}: {r}");
        let host = r["data"]["accepted"][0]["ref"].as_str().unwrap().to_string();
        f.settle();
        let hook_signals: Vec<_> = f.signals(&hook).into_iter().filter(|s| s.channel != "novelty").collect();
        assert!(hook_signals.is_empty(), "{k:?}: a hook records, the agent judges: {hook_signals:?}");
        let tags = f.agent("Get", json!({"refs": [hook]}))["data"]["memories"][0]["tags"].clone();
        assert!(tags.as_array().unwrap().iter().any(|t| t == "outcome:failure"), "{k:?}: {tags}");
        assert!(
            f.signals(&host).iter().any(|s| s.channel == "outcome"),
            "{k:?}: a host's outcome keeps its signal"
        );
        let on_earlier: Vec<_> = f.signals(&earlier).into_iter().filter(|s| s.channel == "outcome").collect();
        assert_eq!(
            on_earlier.len(),
            1,
            "{k:?}: only the host's outcome reached the ref: {on_earlier:?}"
        );
    });
}
