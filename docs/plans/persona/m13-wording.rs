//! Controlled comparison of short labels, punctuation and full questions. See m13-independent.md.
#![forbid(unsafe_code)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_memory_core::pipeline::PipelineControl;
use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_testkit::BackendKind;
use serde_json::{json, Value};

const AGENT: &str = "agt_wording";
const NOW: &str = "2026-03-10T12:00:00.000Z";

struct Fx {
    engine: Engine,
    _dir: Option<agent_memory_testkit::backends::TempDir>,
}
fn fx(kind: BackendKind) -> Fx {
    let inst = kind.make().unwrap();
    let engine = Engine::open(
        EngineConfig::default(),
        inst.backend,
        Arc::new(VirtualClock::new(agent_memory_core::proto::time::parse_ms(NOW).unwrap())),
        Arc::new(SeqIds::new(191)),
    );
    let f = Fx { engine, _dir: inst.dir };
    f.admin("AgentCreate", json!({}), json!({"agent_id":AGENT,"display_name":"Wording control"}));
    f
}
fn both(f: impl Fn(BackendKind)) {
    f(BackendKind::Memory);
    f(BackendKind::Sqlite);
}
impl Fx {
    fn call(&self, caller: &Caller, method: &str, meta: Value, input: Value) -> Value {
        self.engine
            .handle_json(caller, method, &json!({"meta":meta,"input":input}).to_string())
            .to_amp_json()
            .to_value()
    }
    fn admin(&self, method: &str, mut meta: Value, input: Value) -> Value {
        if !meta.is_object() {
            meta = json!({});
        }
        if method != "AgentCreate" {
            meta["agent"] = json!(AGENT);
        }
        let out = self.call(&Caller::admin("adm_wording"), method, meta, input);
        assert!(out["error"].is_null(), "{method}: {out}");
        out["data"].clone()
    }
    fn remember(&self, text: &str, about: &[&str]) {
        self.admin(
            "Remember",
            json!({}),
            json!({"kind":"fact","text":text,"about":about,"valid_from":"2026-03-01T00:00:00Z"}),
        );
    }
    fn settle(&self) {
        self.engine
            .drain(Some(&AGENT.to_string()), Instant::now() + Duration::from_secs(30))
            .unwrap();
    }
    fn recall(&self, q: &str, about: &[&str], extra: Value) -> Value {
        let mut input = json!({"query":q,"about":about,"k":20,"max_tokens":2000});
        for (k, v) in extra.as_object().unwrap() {
            input[k] = v.clone();
        }
        let out = self.call(
            &Caller::agent(AGENT, "dev_wording"),
            "Recall",
            json!({"agent":AGENT,"render":"text"}),
            input,
        );
        assert!(out["error"].is_null(), "{out}");
        out
    }
}

fn main() {
    // All probes use separate non-session stores. Only the object in the
    // stored assertion and the form of the request vary within each group.
    let examples = [
        ("walnut", "bench", "sideboard"),
        ("linen", "curtain", "napkin"),
        ("brass", "ladle", "lamp"),
        ("paper", "kite", "folder"),
        ("ceramic", "mug", "plate"),
        ("velvet", "scarf", "cushion"),
    ];
    both(|kind| {
        for (adjective, noun, other) in examples {
            let topic = format!("{adjective} {noun}");
            for (arm, subject) in [
                ("positive", topic.clone()),
                ("overlap", format!("{adjective} {other}")),
                ("unrelated", "rubber duck".to_owned()),
            ] {
                let fact = format!("The {subject} is in the basement.");
                for (form, q) in [
                    ("label", topic.clone()),
                    ("punctuated", format!("{topic}?")),
                    ("question", format!("Where is the {topic}?")),
                ] {
                    let f = fx(kind);
                    f.remember(&fact, &[]);
                    f.settle();
                    let out = f.recall(&q, &[], json!({"include":{"episodes":false,"memories":false}}));
                    let d = &out["data"];
                    let shown = d["text"].as_str().unwrap_or("").contains(&fact);
                    assert!(d["memories"].as_array().is_none_or(|a| a.is_empty()));
                    println!(
                        "{}",
                        json!({"backend": format!("{kind:?}"), "topic":topic, "arm":arm, "form":form, "status":d["answer_status"], "shown":shown})
                    );
                }
            }
        }
    });
}
