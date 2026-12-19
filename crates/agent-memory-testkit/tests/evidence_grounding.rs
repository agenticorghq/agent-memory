//! Public recall controls for single-source factual grounding.
#![forbid(unsafe_code)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_memory_core::pipeline::PipelineControl;
use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_testkit::BackendKind;
use serde_json::{json, Value};

const AGENT: &str = "agt_evidence_grounding";
const NOW: &str = "2026-03-10T12:00:00.000Z";

struct Fx {
    engine: Engine,
    _dir: Option<agent_memory_testkit::backends::TempDir>,
}
fn fx(kind: BackendKind) -> Fx {
    let inst = kind.make().unwrap();
    let mut engine = Engine::open(
        EngineConfig::default(),
        inst.backend,
        Arc::new(VirtualClock::new(agent_memory_core::proto::time::parse_ms(NOW).unwrap())),
        Arc::new(SeqIds::new(214)),
    );
    if let Ok(Some(v)) = agent_memory_testkit::load_verifier() {
        engine = engine.with_verifier(v);
    }
    let f = Fx { engine, _dir: inst.dir };
    f.admin("AgentCreate", json!({}), json!({"agent_id":AGENT,"display_name":"Grounding"}));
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
        let out = self.call(&Caller::admin("adm_grounding"), method, meta, input);
        assert!(out["error"].is_null(), "{method}: {out}");
        out["data"].clone()
    }
    fn remember(&self, text: &str) {
        self.admin(
            "Remember",
            json!({}),
            json!({"kind":"fact","text":text,"valid_from":"2026-03-01T00:00:00Z"}),
        );
    }
    fn settle(&self) {
        self.engine
            .drain(Some(&AGENT.to_string()), Instant::now() + Duration::from_secs(30))
            .unwrap();
    }
    fn recall(&self, q: &str, extra: Value, render: &str) -> Value {
        let mut input = json!({"query":q,"k":20,"max_tokens":2000});
        for (k, v) in extra.as_object().unwrap() {
            input[k] = v.clone();
        }
        let out = self.call(
            &Caller::agent(AGENT, "dev_grounding"),
            "Recall",
            json!({"agent":AGENT,"render":render}),
            input,
        );
        assert!(out["error"].is_null(), "{out}");
        out
    }
}

fn assert_absent(out: &Value, excluded: &[&str]) {
    let d = &out["data"];
    assert_eq!(d["answer_status"], "abstain", "{out}");
    for key in ["evidence", "memories"] {
        assert!(d[key].as_array().is_none_or(Vec::is_empty), "{out}");
    }
    // Unmatched terms may echo the request. Inspect only delivered content.
    let rendered = d["text"].as_str().unwrap_or_default();
    for term in excluded {
        assert!(!rendered.contains(term), "{out}");
    }
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn discussion_leads_are_qualified_and_only_if_delivered() {
    both(|kind| {
        let f = fx(kind);
        f.remember("A nylon brush cleans brass hinges gently.");
        f.remember("A red cloth protects the copper hinges.");
        f.settle();
        let query = "Could you recommend a way to clean brass hinges?";
        for render in ["json", "text"] {
            let out = f.recall(query, json!({}), render);
            assert_eq!(out["data"]["answer_status"], "ambiguous", "{kind:?} {out}");
            assert!(out["meta"]["warnings"].to_string().contains("conversation_context_only"), "{out}");
            assert_eq!(out["data"]["memories"].as_array().unwrap().len(), 1);
            assert!(out["data"]["memories"][0]["text"].to_string().contains("nylon"));
            assert!(!out["data"].to_string().contains("red cloth"));
            if render == "text" {
                assert!(out["data"]["text"].to_string().contains("answer unverified"));
            }
        }
        for extra in [json!({"max_tokens":1}), json!({"include":{"memories":false}})] {
            let out = f.recall(query, extra, "json");
            assert_absent(&out, &["nylon"]);
            assert!(!out["meta"]["warnings"].to_string().contains("conversation_context_only"));
        }
        for request in [
            "Can you recommend a way to clean brass plates?",
            "Who bought the nylon brush for the brass hinges?",
        ] {
            assert_absent(&f.recall(request, json!({}), "text"), &["cleans brass", "red cloth"]);
        }
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn preferred_material_is_context_and_does_not_prove_ownership() {
    both(|kind| {
        let f = fx(kind);
        f.admin(
            "Remember",
            json!({"content_trust":"person"}),
            json!({"kind":"event","text":"Oak has been my preferred material for desk tops."}),
        );
        f.settle();
        let out = f.recall("What material are my preferred desk tops?", json!({}), "text");
        assert_eq!(out["data"]["answer_status"], "ambiguous", "{kind:?} {out}");
        assert!(out["meta"]["warnings"].to_string().contains("conversation_context_only"));
        assert!(out["data"]["text"].to_string().contains("Oak"));
        assert_absent(&f.recall("What material are my desk tops?", json!({}), "text"), &["Oak"]);
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn a_personal_statement_beyond_the_gist_is_delivered_or_withheld_as_a_unit() {
    both(|kind| {
        let f = fx(kind);
        let quote = "I stored the striped scarf in the cedar chest.";
        let source = format!("{}{quote}", "The attic was quiet. ".repeat(23));
        f.admin("Remember", json!({"content_trust":"person"}), json!({"kind":"fact","text":source}));
        f.remember("Pia stored the striped scarf in the locker.");
        f.settle();
        let query = "Where did I store the striped scarf?";
        for (render, structured) in [("json", true), ("text", false), ("text", true)] {
            let out = f.recall(query, json!({"include":{"memories":structured}}), render);
            assert_eq!(out["data"]["answer_status"], "answerable", "{kind:?} {out}");
            assert_eq!(out["data"]["text"].to_string().contains(quote), render == "text", "{out}");
            assert_eq!(out["data"]["memories"].to_string().contains(quote), structured, "{out}");
            assert!(!out["data"].to_string().contains("locker"));
        }
        assert_absent(&f.recall(query, json!({"max_tokens":24}), "text"), &["cedar", "locker"]);
        assert_absent(
            &f.recall("Where did I store the checked scarf?", json!({}), "text"),
            &["cedar", "locker"],
        );
        f.admin("Forget", json!({}), json!({"agent_wide":true}));
        assert_absent(&f.recall(query, json!({}), "text"), &["cedar", "locker"]);
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn a_single_addressee_can_carry_a_typed_follow_up_across_an_effective_change() {
    both(|kind| {
        let f = fx(kind);
        let before = f.admin(
            "Remember",
            json!({}),
            json!({"kind":"preference","about":["Lee Yu"],
            "text":"Lee Yu prefers a phone call when arranging a visit.","valid_from":"2026-03-01T10:00:00Z"}),
        );
        f.admin(
            "Remember",
            json!({}),
            json!({"kind":"preference","about":["Lee Yu"],
            "text":"Lee Yu now asks for visits to be arranged by email.","valid_from":"2026-03-05T10:00:00Z",
            "replaces":before["written"][0]["ref"]}),
        );
        f.settle();
        let ask = |q, when| f.recall(q, json!({"about":["Lee Yu"],"kinds":["preference"],"as_of":when}), "text");
        let q = "A visit needs arranging with Lee Yu. Which channel do they prefer we use?";
        for (time, yes, no) in [
            ("2026-03-03T10:00:00Z", "phone", "email"),
            ("2026-03-06T10:00:00Z", "email", "phone"),
        ] {
            let out = ask(q, time);
            assert_eq!(out["data"]["answer_status"], "answerable", "{kind:?} {out}");
            for key in ["text", "memories"] {
                let content = out["data"][key].to_string();
                assert!(content.contains(yes) && !content.contains(no), "{out}");
            }
        }
        let ambiguous = "A visit needs arranging with Sol and Lee Yu. Which channel do they prefer we use?";
        assert_absent(&ask(ambiguous, "2026-03-06T10:00:00Z"), &["phone", "email"]);
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn a_symbol_pair_preserves_direction_and_requires_a_relation() {
    both(|kind| {
        let q = "Does North_App run on Green_Host?";
        for (text, present) in [
            ("North_App uses Green_Host to process orders.", true),
            ("Green_Host uses North_App to process orders.", false),
            ("North_App and Green_Host both process orders.", false),
            ("North_App uses Green_Host_Replica to process orders.", false),
        ] {
            let f = fx(kind);
            f.remember(text);
            f.settle();
            let out = f.recall(q, json!({}), "text");
            if present {
                assert!(out["data"]["text"].as_str().unwrap_or_default().contains(text), "{out}");
            } else {
                assert_absent(&out, &["process orders"]);
            }
        }
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn labels_and_questions_need_the_same_object_on_both_surfaces() {
    both(|kind| {
        for (object, present) in [("woven hamper", true), ("woven blanket", false), ("garden chair", false)] {
            let f = fx(kind);
            let fact = format!("The {object} is in the basement.");
            f.remember(&fact);
            f.settle();
            for q in [
                "woven hamper",
                "woven hamper?",
                "Where is the woven hamper",
                "Where is the woven hamper?",
            ] {
                for (render, memories) in [("text", false), ("json", true), ("text", true)] {
                    let out = f.recall(q, json!({"include":{"episodes":false, "memories":memories}}), render);
                    let d = &out["data"];
                    if present {
                        assert_eq!(d["answer_status"], "answerable", "{kind:?} {q} {out}");
                        assert_eq!(d["memories"].to_string().contains(&fact), memories, "{out}");
                        assert_eq!(d["text"].as_str().unwrap_or_default().contains(&fact), render == "text", "{out}");
                    } else {
                        assert_absent(&out, &["basement"]);
                    }
                }
            }
        }
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn excluded_message_cannot_be_replaced_by_a_visible_distractor() {
    both(|kind| {
        let f = fx(kind);
        let capture = f.call(
            &Caller::agent(AGENT, "dev_grounding"),
            "Capture",
            json!({"agent":AGENT}),
            json!({"events":[{"episode":{"messages":[
                {"role":"tool","text":"The copper lantern is stored in the west cabinet."},
                {"role":"user","text":"The copper notebook is kept in the north drawer."}
            ]}}]}),
        );
        assert!(capture["error"].is_null(), "{capture}");
        f.settle();
        let q = "Where is the copper lantern?";
        let excluded = f.recall(q, json!({"include":{"untrusted":false}}), "text");
        assert_absent(&excluded, &["west cabinet", "north drawer"]);
        let disabled = f.recall(q, json!({"include":{"episodes":false,"untrusted":true}}), "text");
        assert_absent(&disabled, &["west cabinet", "north drawer"]);
        for (query, expected, other) in [
            (q, "west cabinet", "north drawer"),
            ("Where is the copper notebook?", "north drawer", "west cabinet"),
        ] {
            let out = f.recall(query, json!({"include":{"untrusted":true}}), "text");
            let d = &out["data"];
            assert_eq!(d["answer_status"], "answerable", "{out}");
            for key in ["text", "evidence"] {
                let content = d[key].to_string();
                assert!(content.contains(expected) && !content.contains(other), "{out}");
            }
        }
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn explicit_about_request_does_not_borrow_a_different_objects_value() {
    both(|kind| {
        let f = fx(kind);
        let store = |text| {
            f.admin(
                "Remember",
                json!({}),
                json!({"kind":"fact","about":["Mira"],"text":text,"valid_from":"2026-03-01T00:00:00Z"}),
            );
            f.settle();
        };
        store("Mira's bicycle is blue. Her camera costs 240 dollars.");
        let ask = || f.recall("How much does Mira's bicycle cost?", json!({"about":["Mira"]}), "text");
        assert_absent(&ask(), &["240"]);
        store("Mira's bicycle costs 880 dollars.");
        let out = ask();
        assert_eq!(out["data"]["answer_status"], "answerable", "{out}");
        for key in ["text", "memories"] {
            let content = out["data"][key].to_string();
            assert!(content.contains("880") && !content.contains("240"), "{out}");
        }
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn diagnostic_stages_distinguish_search_verification_and_pack_loss() {
    both(|kind| {
        let f = fx(kind);
        f.engine.set_recall_trace(true);
        let query = "Where is the blue vase?";
        let trace = |budget| {
            let _ = f.recall(query, json!({"max_tokens":budget}), "text");
            let t = f.engine.take_recall_trace().unwrap().evidence;
            assert!(t.question);
            (t.eligible_memories, t.selected, t.packed)
        };
        assert_eq!(trace(300), (0, 0, 0));
        f.remember("The blue jug is in the loft.");
        f.settle();
        assert_eq!(trace(300), (1, 0, 0));
        f.remember("The blue vase is in the study.");
        f.settle();
        assert_eq!(trace(300), (2, 1, 1));
        assert_eq!(trace(1), (2, 1, 0));
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn preference_exceptions_require_their_own_grounded_answer_and_respect_corrections() {
    both(|kind| {
        let f = fx(kind);
        let source = "I used to prefer coffee, but since my surgery, I've switched to tea unless I'm travelling.";
        let original = f.admin(
            "Remember",
            json!({}),
            json!({"kind":"preference","text":source, "valid_from":"2026-03-01T10:00:00Z"}),
        );
        f.settle();
        let ask = |q, options: Value| {
            let mut input = json!({"kinds":["preference"]});
            input.as_object_mut().unwrap().extend(options.as_object().unwrap().clone());
            f.recall(q, input, "text")
        };
        let current = "What do I prefer now?";
        let first = ask(current, json!({}));
        let revision = first["data"]["knowledge_revision"].clone();
        assert!(!revision.is_null(), "{first}");
        for q in [current, "What did I prefer before my surgery?", "What do I prefer after surgery?"] {
            let out = ask(q, json!({}));
            assert_eq!(out["data"]["answer_status"], "answerable", "{out}");
            assert!(out["data"]["text"].as_str().unwrap_or_default().contains("unless"), "{out}");
        }
        let special = "What do I prefer when travelling?";
        assert_absent(&ask(special, json!({})), &["coffee", "tea"]);
        assert_absent(&ask("What do I prefer after graduation?", json!({})), &["coffee", "tea"]);

        f.admin(
            "Remember",
            json!({}),
            json!({"kind":"preference","text":"I prefer water when travelling."}),
        );
        f.admin(
            "Remember",
            json!({}),
            json!({
                "kind":"preference","text":"I prefer cocoa unless I'm travelling.",
                "valid_from":"2026-03-05T10:00:00Z","replaces":original["written"][0]["ref"]
            }),
        );
        f.settle();
        for (q, opts, expected, rejected) in [
            (special, json!({}), "water", "cocoa"),
            (current, json!({}), "cocoa", "coffee"),
            (current, json!({"known_at_revision":revision}), "coffee", "cocoa"),
            (current, json!({"as_of":"2026-03-03T10:00:00Z"}), "coffee", "cocoa"),
        ] {
            let out = ask(q, opts);
            let d = &out["data"];
            assert_eq!(d["answer_status"], "answerable", "{out}");
            for key in ["text", "memories"] {
                let content = d[key].to_string();
                assert!(content.contains(expected) && !content.contains(rejected), "{out}");
            }
        }
    });
}

/// A small, repeatable cost breakdown. These observations are local to
/// one warm reader with no encoder. They do not measure transport or load.
#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn report_verification_cost() {
    both(|kind| {
        let f = fx(kind);
        f.remember("The blue vase is in the study.");
        f.remember("Ana completed assembly of the maple cabinet at Pier Studio.");
        for (text, date) in [
            ("The Cedar station began service.", "2026-03-01T00:00:00Z"),
            ("The Cedar station ended service.", "2026-03-05T00:00:00Z"),
        ] {
            f.admin("Remember", json!({}), json!({"kind":"event","text":text,"valid_from":date}));
        }
        f.settle();
        f.engine.set_recall_trace(true);
        for (task, query, expected, kinds) in [
            ("direct", "Where is the blue vase?", 1, json!(["fact"])),
            ("nominal", "Where did Ana assemble the maple cabinet?", 1, json!(["fact"])),
            ("missing", "Where is the blue basket?", 0, json!(["fact"])),
            (
                "pair",
                "How many days between the Cedar station beginning and ending service?",
                2,
                json!(["event"]),
            ),
        ] {
            let mut verify = Vec::new();
            let mut elapsed = Vec::new();
            for index in 0..210 {
                let out = f.recall(query, json!({"kinds":kinds}), "text");
                let trace = f.engine.take_recall_trace().unwrap();
                assert_eq!(trace.evidence.packed, expected, "{task} {out}");
                if index >= 10 {
                    verify.push(trace.evidence.verification_us);
                    elapsed.push(trace.total_us);
                }
            }
            for (stage, times) in [("verification", &mut verify), ("engine", &mut elapsed)] {
                times.sort_unstable();
                println!(
                    "{kind:?} {task} {stage} n=200 us p50={} p95={} p99={}",
                    times[99], times[189], times[197]
                );
            }
        }
    });
}
