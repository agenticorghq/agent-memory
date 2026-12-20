//! Public Recall checks for complete witnesses and closely related non-witnesses.
#![forbid(unsafe_code)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_memory_core::pipeline::PipelineControl;
use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_testkit::{backends::TempDir, BackendKind};
use serde_json::{json, Value};

const AGENT: &str = "agt_evidence_recovery";
const ROOMY: u32 = 1200;

struct Fixture {
    engine: Engine,
    backend: BackendKind,
    _dir: Option<TempDir>,
}

fn both(test: impl Fn(BackendKind)) {
    for backend in [BackendKind::Memory, BackendKind::Sqlite] {
        test(backend);
    }
}

impl Fixture {
    fn new(backend: BackendKind) -> Self {
        let instance = backend.make().unwrap();
        let now = agent_memory_core::proto::time::parse_ms("2026-03-10T12:00:00Z").unwrap();
        let mut engine = Engine::open(
            EngineConfig::default(),
            instance.backend,
            Arc::new(VirtualClock::new(now)),
            Arc::new(SeqIds::new(316)),
        );
        if let Ok(Some(v)) = agent_memory_testkit::load_verifier() {
            engine = engine.with_verifier(v);
        }
        let f = Self {
            engine,
            backend,
            _dir: instance.dir,
        };
        f.call(
            &Caller::admin("adm_recovery"),
            "AgentCreate",
            json!({}),
            json!({"agent_id":AGENT,"display_name":"Recall recovery"}),
        );
        f
    }

    fn call(&self, caller: &Caller, method: &str, meta: Value, input: Value) -> Value {
        let out = self
            .engine
            .handle_json(caller, method, &json!({"meta":meta, "input":input}).to_string())
            .to_amp_json()
            .to_value();
        assert!(out["error"].is_null(), "{:?} {method}: {out}", self.backend);
        out
    }

    fn episode(&self, messages: Value) {
        self.call(
            &Caller::agent(AGENT, "dev_recovery"),
            "Capture",
            json!({"agent":AGENT}),
            json!({"events":[{"at":"2026-03-05T10:00:00Z","episode":{"messages":messages}}]}),
        );
        self.settle();
    }

    fn remember(&self, kind: &str, about: &[&str], text: &str) {
        self.call(
            &Caller::admin("adm_recovery"),
            "Remember",
            json!({"agent":AGENT}),
            json!({"kind":kind,"text":text,"about":about,"valid_from":"2026-03-01T10:00:00Z"}),
        );
        self.settle();
    }

    fn settle(&self) {
        self.engine
            .drain(Some(&AGENT.to_string()), Instant::now() + Duration::from_secs(30))
            .unwrap();
    }

    fn recall(&self, query: &str, render: &str, budget: u32, options: Value) -> Value {
        let mut input = json!({"query":query,"k":20,"max_tokens":budget});
        input.as_object_mut().unwrap().extend(options.as_object().unwrap().clone());
        let out = self.call(
            &Caller::agent(AGENT, "dev_recovery"),
            "Recall",
            json!({"agent":AGENT,"render":render}),
            input,
        );
        let tokens = out["meta"]["tokens"].as_u64().unwrap();
        if tokens > u64::from(budget) {
            // Mandatory lines include the unmatched terms. A one-token
            // budget can fit neither those lines nor any optional evidence.
            assert_eq!(budget, 1, "{out}");
            assert!(
                out["meta"]["warnings"].as_array().unwrap().iter().any(|w| w == "rules_over_budget"),
                "{out}"
            );
            assert_withheld(&out, &[]);
        }
        out
    }
}

fn assert_withheld(out: &Value, excluded: &[&str]) {
    let data = &out["data"];
    assert_eq!(data["answer_status"], "abstain", "{out}");
    for key in ["memories", "evidence"] {
        assert!(data[key].is_null() || data[key].as_array().is_some_and(Vec::is_empty), "{out}");
    }
    let text = data["text"].as_str().unwrap_or_default();
    for phrase in excluded {
        assert!(!text.contains(phrase), "{out}");
    }
    assert!(!out["meta"]["warnings"].to_string().contains("conversation_context_only"), "{out}");
}

fn assert_witness(out: &Value, render: &str, field: &str, quote: &str) {
    let data = &out["data"];
    assert_eq!(data["answer_status"], "answerable", "{out}");
    let witnesses = data[field].as_array().unwrap();
    assert_eq!(witnesses.len(), 1, "{out}");
    assert_eq!(witnesses[0]["text"], quote, "{out}");
    if render == "text" {
        assert!(data["text"].as_str().is_some_and(|text| text.contains(quote)), "{out}");
    }
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn a_routine_requires_the_same_activity_speaker_and_day() {
    both(|backend| {
        let query = "Where do I practice the mandolin on Thursdays?";
        let options = json!({"include":{"memories":false,"untrusted":true}});
        let positive = "On Thursdays I rehearse on the mandolin in the choir loft.";
        for (role, quote, supported) in [
            ("user", positive, true),
            ("assistant", positive, false),
            ("user", "On Tuesdays I rehearse on the mandolin in the choir loft.", false),
            ("user", "On Thursdays I repair the mandolin in the choir loft.", false),
            ("user", "On Thursdays I rehearse on the banjo in the choir loft.", false),
        ] {
            let f = Fixture::new(backend);
            f.episode(json!([{"role":role,"text":quote}]));
            for render in ["json", "text"] {
                let out = f.recall(query, render, ROOMY, options.clone());
                if supported {
                    assert_witness(&out, render, "evidence", positive);
                } else {
                    assert_withheld(&out, &["choir loft"]);
                }
            }
        }
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn an_instruction_and_a_prohibition_do_not_prove_the_same_destination() {
    both(|backend| {
        let query = "Where did I ask you to leave the insurance forms?";
        let affirmative = "Please put the insurance forms in the blue pigeonhole.";
        for (quote, supported) in [
            (affirmative, true),
            ("Please do not put the insurance forms in the blue pigeonhole.", false),
            ("Please put the reimbursement forms in the blue pigeonhole.", false),
        ] {
            let f = Fixture::new(backend);
            f.episode(json!([{"role":"user","text":quote}]));
            for render in ["json", "text"] {
                let out = f.recall(query, render, ROOMY, json!({"include":{"memories":false}}));
                if supported {
                    assert_witness(&out, render, "evidence", affirmative);
                } else {
                    assert_withheld(&out, &["blue pigeonhole"]);
                }
            }
        }
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn a_named_delivery_does_not_transfer_to_the_other_person_or_object() {
    both(|backend| {
        let query = "Where did Nell Ortiz deliver Owen Park's brass key?";
        let affirmative = "Nell Ortiz dropped off Owen Park's brass key at Harlow Cafe.";
        for (quote, supported) in [
            (affirmative, true),
            ("Owen Park dropped off Nell Ortiz's brass key at Harlow Cafe.", false),
            ("Nell Ortiz dropped off Owen Park's brass lock at Harlow Cafe.", false),
        ] {
            let f = Fixture::new(backend);
            f.remember("event", &["Nell Ortiz", "Owen Park"], quote);
            for render in ["json", "text"] {
                let out = f.recall(query, render, ROOMY, json!({"include":{"episodes":false}}));
                if supported {
                    assert_witness(&out, render, "memories", affirmative);
                } else {
                    assert_withheld(&out, &["Harlow Cafe"]);
                }
            }
        }
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn a_preference_is_bound_to_the_requested_circumstance() {
    both(|backend| {
        let f = Fixture::new(backend);
        let quote = "Asha Rao prefers ginger tea after choir practice.";
        f.remember("preference", &["Asha Rao"], quote);
        let filters = json!({"about":["Asha Rao"],"kinds":["preference"],"include":{"episodes":false}});
        for render in ["json", "text"] {
            let positive = f.recall(
                "What drink does Asha Rao prefer after choir practice?",
                render,
                ROOMY,
                filters.clone(),
            );
            assert_witness(&positive, render, "memories", quote);
            let changed = f.recall(
                "What drink does Asha Rao prefer before choir practice?",
                render,
                ROOMY,
                filters.clone(),
            );
            assert_withheld(&changed, &["ginger tea"]);
        }
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn a_related_discussion_is_delivered_as_qualified_context() {
    both(|backend| {
        let f = Fixture::new(backend);
        let quote = "A mesh cover catches leaves before they land in the fountain basin.";
        f.remember("fact", &[], quote);
        f.remember("fact", &[], "A wire grate protects the storm drain from branches.");
        let query = "Could you recommend a way to keep the fountain basin clear of leaves?";
        for render in ["json", "text"] {
            let out = f.recall(query, render, ROOMY, json!({}));
            assert_eq!(out["data"]["answer_status"], "ambiguous", "{out}");
            assert!(out["meta"]["warnings"].to_string().contains("conversation_context_only"), "{out}");
            let memories = out["data"]["memories"].as_array().unwrap();
            assert_eq!(memories.len(), 1, "{out}");
            assert_eq!(memories[0]["text"], quote, "{out}");
            if render == "text" {
                let text = out["data"]["text"].as_str().unwrap();
                assert!(text.contains(quote) && text.contains("answer unverified"), "{out}");
            }
            let factual = f.recall("Who bought the mesh cover for the fountain basin?", render, ROOMY, json!({}));
            assert_withheld(&factual, &["catches leaves", "wire grate"]);
            assert_withheld(&f.recall(query, render, 1, json!({})), &["mesh cover"]);
        }
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn an_episode_witness_remains_subject_to_trust_scope_and_budget() {
    both(|backend| {
        let f = Fixture::new(backend);
        let quote = "The ceramic compass sits in the linen cupboard.";
        f.episode(json!([
            {"role":"tool","text":quote},
            {"role":"user","text":"The ceramic sundial sits beside the rafters."}
        ]));
        let query = "Where is the ceramic compass?";
        for render in ["json", "text"] {
            for (budget, include, supported) in [
                (ROOMY, json!({"untrusted":true}), true),
                (ROOMY, json!({"untrusted":false}), false),
                (ROOMY, json!({"untrusted":true,"episodes":false}), false),
                (1, json!({"untrusted":true}), false),
            ] {
                let out = f.recall(query, render, budget, json!({"include":include}));
                if supported {
                    assert_witness(&out, render, "evidence", quote);
                    assert!(!out["data"].to_string().contains("rafters"), "{out}");
                } else {
                    assert_withheld(&out, &["linen cupboard", "rafters"]);
                }
            }
        }
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn a_clipped_episode_cannot_substitute_for_an_intact_witness() {
    both(|backend| {
        let query = "Where did I store the velvet mask?";
        let intact = "I stored the velvet mask in the scenery loft.";
        let clipped = format!(
            "I stored the velvet mask, after {}, in the scenery loft.",
            "a visit to the ticket booth and ".repeat(12) + "a walk around the hall"
        );
        for (quote, supported) in [(intact, true), (clipped.as_str(), false)] {
            let f = Fixture::new(backend);
            f.episode(json!([{"role":"user","text":quote}]));
            for render in ["json", "text"] {
                let options = json!({"include":{"memories":false}});
                let out = f.recall(query, render, ROOMY, options.clone());
                if supported {
                    assert_witness(&out, render, "evidence", intact);
                    assert_withheld(&f.recall(query, render, 1, options), &["scenery loft"]);
                } else {
                    assert_withheld(&out, &["scenery loft", "ticket booth"]);
                }
            }
        }
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn a_ranking_margin_cannot_resolve_incompatible_instructions() {
    both(|backend| {
        let f = Fixture::new(backend);
        f.episode(json!([
            {"role":"user","text":"Please put the warranty cards in the glass case."},
            {"role":"user","text":"Please place the warranty cards in the narrow cabinet."}
        ]));
        for render in ["json", "text"] {
            let out = f.recall(
                "Where did I ask you to leave the warranty cards?",
                render,
                ROOMY,
                json!({"include":{"memories":false}}),
            );
            assert_withheld(&out, &["glass case", "narrow cabinet"]);
        }
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn an_offer_and_its_attribution_are_packed_together() {
    both(|backend| {
        let f = Fixture::new(backend);
        let id = "person:ira-dalton-proofreader";
        let author = json!({"identity":id, "name":"Ira Dalton", "kind":"person"});
        f.call(&Caller::admin("adm_recovery"), "EntityLink", json!({"agent":AGENT}), author.clone());
        let query = "Who offered to proofread the annual report?";
        let quote = "I can proofread the annual report.";
        f.episode(json!([{"role":"user","text":quote, "author":author}]));
        assert_withheld(&f.recall(query, "text", ROOMY, json!({})), &[quote]);
        let fact = "Ira Dalton volunteered to proofread the annual report.";
        f.remember("fact", &[id], fact);
        f.engine.set_recall_trace(true);
        for render in ["json", "text"] {
            let out = f.recall(query, render, ROOMY, json!({}));
            let trace = f.engine.take_recall_trace().unwrap().evidence;
            assert_eq!((trace.selected, trace.packed), (2, 2));
            assert_witness(&out, render, "memories", fact);
            assert_witness(&out, render, "evidence", quote);
            let budget = out["meta"]["tokens"].as_u64().unwrap() as u32 - 1;
            assert_withheld(&f.recall(query, render, budget, json!({})), &[fact, quote]);
        }
    })
}
