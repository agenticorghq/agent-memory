//! Public API checks for linked evidence completeness and withholding.
#![forbid(unsafe_code)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_memory_core::pipeline::PipelineControl;
use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_testkit::BackendKind;
use serde_json::{json, Value};

const AGENT: &str = "agt_evidence_linked";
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
        Arc::new(SeqIds::new(191)),
    );
    if let Ok(Some(v)) = agent_memory_testkit::load_verifier() {
        engine = engine.with_verifier(v);
    }
    let f = Fx { engine, _dir: inst.dir };
    f.admin("AgentCreate", json!({}), json!({"agent_id":AGENT,"display_name":"Evidence linked"}));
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
        let out = self.call(&Caller::admin("adm_evidence_linked"), method, meta, input);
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
            &Caller::agent(AGENT, "dev_evidence_linked"),
            "Recall",
            json!({"agent":AGENT,"render":"text"}),
            input,
        );
        assert!(out["error"].is_null(), "{out}");
        out
    }
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn scoped_storage_requires_a_matching_owner_item_and_deliverable_location() {
    both(|kind| {
        let f = fx(kind);
        let who = &["Cleo Hale"];
        let query = "Where does Cleo Hale keep the lens caps?";
        f.remember("Cleo Hale keeps the spare filters in the green box.", who);
        f.remember("Tori keeps the lens caps in the camera bag for Cleo Hale.", &["Tori", "Cleo Hale"]);
        f.remember("Cleo Hale keeps the lens caps under the darkroom bench.", who);
        f.settle();
        let answer = f.recall(query, who, json!({}));
        assert_eq!(answer["data"]["answer_status"], "answerable", "{kind:?} {answer}");
        for field in ["memories", "text"] {
            let delivered = answer["data"][field].to_string();
            assert!(delivered.contains("darkroom bench"), "{kind:?} {answer}");
            assert!(
                !delivered.contains("green box") && !delivered.contains("camera bag"),
                "{kind:?} {answer}"
            );
        }
        let cut = f.recall(query, who, json!({"max_tokens": 2}));
        assert_eq!(cut["data"]["answer_status"], "abstain", "{kind:?} {cut}");
        assert!(!cut["data"].to_string().contains("darkroom bench"));
        f.remember("Cleo Hale keeps the lens caps in the red trunk.", who);
        f.settle();
        let conflict = f.recall(query, who, json!({}));
        assert_eq!(conflict["data"]["answer_status"], "abstain", "{kind:?} {conflict}");
        assert_eq!(conflict["data"]["memories"], json!([]));
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn recipient_is_the_actor_of_the_placement_and_both_sources_are_required() {
    both(|kind| {
        let f = fx(kind);
        let ask = |extra| {
            f.recall(
                "Who did Owen give the site maps to, and then where did they leave them?",
                &["Owen"],
                extra,
            )
        };
        f.remember("Owen gave the site maps to June.", &["Owen", "June"]);
        f.remember("Theo left the site maps on the porch for June.", &["Theo", "June"]);
        f.settle();
        let unrelated = ask(json!({}));
        assert_eq!(unrelated["data"]["answer_status"], "abstain", "{kind:?} {unrelated}");
        f.remember("June left the site maps in the glove box.", &["June"]);
        f.settle();
        let related = ask(json!({}));
        assert_eq!(related["data"]["answer_status"], "answerable", "{kind:?} {related}");
        for field in ["memories", "text"] {
            let delivered = related["data"][field].to_string();
            assert!(
                delivered.contains("Owen gave") && delivered.contains("glove box"),
                "{kind:?} {related}"
            );
            assert!(!delivered.contains("porch"));
        }
        let incomplete = ask(json!({"k": 1}));
        assert_eq!(incomplete["data"]["answer_status"], "abstain", "{kind:?} {incomplete}");
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn linked_question_requires_complete_bridge_evidence() {
    both(|kind| {
        let f = fx(kind);
        f.remember(
            "Mara told Elias that the blueprints were stored in the west archive.",
            &["Mara", "Elias"],
        );
        f.remember("Elias works from the Harbor office.", &["Elias"]);
        f.settle();
        let q = "What did Mara say about the blueprints? Where is Elias's office?";
        let full = f.recall(q, &["Mara"], json!({}));
        assert_eq!(full["data"]["answer_status"], "answerable", "{kind:?}: {full}");
        assert!(
            full["data"].to_string().contains("west archive") && full["data"].to_string().contains("Harbor office"),
            "{kind:?}: {full}"
        );
        assert_eq!(full["data"]["memories"].as_array().unwrap().len(), 2);
        for field in ["text", "memories"] {
            let delivered = full["data"][field].to_string();
            assert!(
                delivered.contains("west archive") && delivered.contains("Harbor office"),
                "{kind:?}: {full}"
            );
        }
        for extra in [json!({"k":1}), json!({"max_tokens":5})] {
            let cut = f.recall(q, &["Mara"], extra);
            assert_eq!(cut["data"]["answer_status"], "abstain", "{kind:?}: {cut}");
            assert!(
                !cut["data"].to_string().contains("west archive") && !cut["data"].to_string().contains("Harbor office"),
                "{kind:?}: {cut}"
            );
        }
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn a_repeated_role_needs_an_assignment_and_an_unambiguous_bridge() {
    both(|kind| {
        let f = fx(kind);
        let ask = |role: &str| {
            let q = format!("Who reviews Ada's orchard permits, and where does the {role} keep blank receipts?");
            f.recall(&q, &["Ada"], json!({}))
        };
        f.remember("Ada assigned Jo Wells to review orchard permits.", &["Ada", "Jo Wells"]);
        f.settle();
        assert_eq!(ask("reviewer")["data"]["answer_status"], "abstain");
        f.remember("Jo Wells keeps blank receipts in the metal drawer.", &["Jo Wells"]);
        f.settle();
        let out = ask("reviewer");
        assert_eq!(out["data"]["answer_status"], "answerable", "{kind:?} {out}");
        assert_eq!(out["data"]["memories"].as_array().unwrap().len(), 2);
        assert_eq!(ask("inspector")["data"]["answer_status"], "abstain");
        f.remember("Ada assigned Jan Bell to review orchard permits.", &["Ada", "Jan Bell"]);
        f.settle();
        let out = ask("reviewer");
        assert_eq!(out["data"]["answer_status"], "abstain", "{kind:?} {out}");
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn open_delegation_keeps_the_role_without_conferring_authority() {
    both(|kind| {
        let f = fx(kind);
        let q = "Who is the Brook Club coordinator, and what may she allow members to visit?";
        f.remember("Brook Club names Jia Su as coordinator.", &["Brook Club", "Jia Su"]);
        f.remember("Jia Su ordered postcards from the art gallery.", &["Jia Su"]);
        f.remember("Oren has permission for the train depot.", &["Jia Su"]);
        f.settle();
        let role = f.recall(q, &["Brook Club"], json!({}));
        assert_eq!(role["data"]["answer_status"], "ambiguous", "{kind:?}: {role}");
        assert_eq!(role["data"]["memories"].as_array().unwrap().len(), 1);
        assert!(!role["data"].to_string().contains("gallery"));
        assert!(!role["data"].to_string().contains("depot"));

        f.remember("Jia Su holds a permit for the reading hall.", &["Jia Su"]);
        f.settle();
        let one = f.recall(q, &["Brook Club"], json!({}));
        assert_eq!(one["data"]["answer_status"], "ambiguous", "{kind:?}: {one}");
        assert_eq!(one["data"]["memories"].as_array().unwrap().len(), 2);
        assert!(one["data"]["text"].as_str().unwrap().contains("scope of permission unverified"));
        let tight = f.recall(q, &["Brook Club"], json!({"k":1}));
        assert!(tight["data"]["memories"].as_array().unwrap().is_empty());

        f.remember("Jia Su has access to the rehearsal room.", &["Jia Su"]);
        f.settle();
        let many = f.recall(q, &["Brook Club"], json!({}));
        assert_eq!(many["data"]["answer_status"], "ambiguous", "{kind:?}: {many}");
        assert_eq!(many["data"]["memories"].as_array().unwrap().len(), 1);
        assert!(!many["data"].to_string().contains("reading hall"));
        assert!(!many["data"].to_string().contains("rehearsal room"));
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn second_object_must_be_supported_after_resolving_the_person() {
    both(|kind| {
        let f = fx(kind);
        f.remember("Amin maintains Bea's orchard pump.", &["Bea", "Amin"]);
        f.remember("Amin repaired a copper hose.", &["Amin"]);
        f.remember("Fiona repaired the inlet valve.", &["Fiona"]);
        f.settle();
        let q = "Who maintains Bea's orchard pump, and which valve did that person repair?";
        let missing = f.recall(q, &["Bea"], json!({}));
        assert_eq!(missing["data"]["answer_status"], "abstain", "{kind:?}: {missing}");
        f.remember("Amin repaired the intake valve.", &["Amin"]);
        f.settle();
        let supported = f.recall(q, &["Bea"], json!({}));
        assert_eq!(supported["data"]["answer_status"], "answerable", "{kind:?}: {supported}");
        assert_eq!(supported["data"]["memories"].as_array().unwrap().len(), 2);
        assert!(!supported["data"].to_string().contains("Fiona"));
        assert!(!supported["data"].to_string().contains("copper"));
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn a_shared_modifier_or_a_plan_cannot_supply_a_location() {
    both(|kind| {
        let f = fx(kind);
        f.remember("Amin maintains Bea's orchard pump.", &["Bea", "Amin"]);
        f.remember("Amin keeps his spare motor in the attic.", &["Amin"]);
        f.remember("Amin plans to put his spare seal in the closet.", &["Amin"]);
        f.remember("Amin checked his spare seal at noon.", &["Amin"]);
        f.settle();
        let q = "Who maintains Bea's orchard pump, and where does that person keep his spare seal?";
        let withheld = f.recall(q, &["Bea"], json!({}));
        assert_eq!(withheld["data"]["answer_status"], "abstain", "{kind:?}: {withheld}");
        assert!(withheld["data"]["memories"].as_array().unwrap().is_empty());
        f.remember("Amin keeps his spare seal in the red tool chest.", &["Amin"]);
        f.settle();
        let found = f.recall(q, &["Bea"], json!({}));
        assert_eq!(found["data"]["answer_status"], "answerable", "{kind:?}: {found}");
        assert!(found["data"]["text"].as_str().unwrap().contains("red tool chest"));
        assert_eq!(found["data"]["memories"].as_array().unwrap().len(), 2);
        f.remember("Amin keeps his spare seal on the top shelf.", &["Amin"]);
        f.settle();
        let ambiguous = f.recall(q, &["Bea"], json!({}));
        assert_eq!(ambiguous["data"]["answer_status"], "abstain", "{kind:?}: {ambiguous}");
        assert!(ambiguous["data"]["memories"].as_array().unwrap().is_empty());
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn linked_question_does_not_cross_missing_or_different_bridge() {
    both(|kind| {
        let f = fx(kind);
        f.remember(
            "Nina told Oliver that the brass compass is in the north cabinet.",
            &["Nina", "Oliver"],
        );
        f.settle();
        let q = "What did Nina say about the compass? Where does Oliver keep his maps?";
        let missing = f.recall(q, &["Nina"], json!({}));
        assert_eq!(missing["data"]["answer_status"], "abstain", "{kind:?}: {missing}");
        assert!(!missing["data"].to_string().contains("north cabinet"));

        let g = fx(kind);
        g.remember(
            "Nina told Oliver that the brass compass is in the north cabinet.",
            &["Nina", "Oliver"],
        );
        g.remember("Priya keeps her maps in the glass studio.", &["Priya"]);
        g.settle();
        let mismatch = g.recall(q, &["Nina"], json!({}));
        assert_eq!(mismatch["data"]["answer_status"], "abstain", "{kind:?}: {mismatch}");
        assert!(!mismatch["data"].to_string().contains("glass studio"));
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn opposite_state_conflicts_but_qualified_reports_are_compatible() {
    both(|kind| {
        let f = fx(kind);
        f.remember("A signed inspection says the greenhouse valve was open at noon.", &["Tessa"]);
        f.remember("A signed inspection says the greenhouse valve was closed at noon.", &["Tessa"]);
        f.settle();
        let conflict = f.recall("Was Tessa's greenhouse valve open at noon?", &["Tessa"], json!({}));
        assert_eq!(conflict["data"]["answer_status"], "conflict", "{kind:?}: {conflict}");
        let cut = f.recall("Was Tessa's greenhouse valve open at noon?", &["Tessa"], json!({"k":1}));
        assert_eq!(cut["data"]["answer_status"], "conflict", "{kind:?}: {cut}");
        assert!(cut["data"]["memories"].as_array().unwrap().is_empty());
        assert!(!cut["data"]["text"].as_str().unwrap_or("").contains("signed inspection"));

        let g = fx(kind);
        g.remember("At the morning inspection, Tessa's greenhouse valve was open.", &["Tessa"]);
        g.remember("At the evening inspection, Tessa's greenhouse valve was closed.", &["Tessa"]);
        g.settle();
        let qualified = g.recall("Was Tessa's greenhouse valve open in the morning?", &["Tessa"], json!({}));
        assert_eq!(qualified["data"]["answer_status"], "answerable", "{kind:?}: {qualified}");

        let h = fx(kind);
        h.remember(
            "A signed inspection says Noel's greenhouse valve was open at noon.",
            &["Tessa", "Noel"],
        );
        h.remember(
            "A signed inspection says Noel's greenhouse valve was closed at noon.",
            &["Tessa", "Noel"],
        );
        h.settle();
        let unrelated = h.recall("Was Tessa's greenhouse valve open at noon?", &["Tessa"], json!({}));
        assert_eq!(unrelated["data"]["answer_status"], "abstain", "{kind:?}: {unrelated}");
        assert!(unrelated["data"]["memories"].as_array().unwrap().is_empty());
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn requested_person_and_object_must_match_both_link_legs() {
    both(|kind| {
        let f = fx(kind);
        f.remember("Lena asked Omar to deliver the cedar sketches to the depot.", &["Lena", "Omar"]);
        f.remember("Omar left the oak sketches at the mill.", &["Omar"]);
        f.remember("Ivo left the cedar sketches at the mill.", &["Ivo"]);
        f.settle();
        let questions = [
            "Where did Lena ask Omar to deliver the cedar sketches, and where did Omar leave them?",
            "Who did Lena ask to deliver the cedar sketches, and where did that person leave the cedar sketches?",
        ];
        let withheld = |q, extra| {
            let cut = f.recall(q, &["Lena"], extra);
            assert_eq!(cut["data"]["answer_status"], "abstain", "{kind:?}: {cut}");
            assert!(cut["data"]["memories"].as_array().unwrap().is_empty());
            assert!(!cut["data"]["text"].to_string().contains("sketches"));
        };
        for q in questions {
            withheld(q, json!({}));
        }
        f.remember("Omar left the cedar sketches at the river depot.", &["Omar"]);
        f.settle();
        for q in questions {
            let found = f.recall(q, &["Lena"], json!({}));
            assert_eq!(found["data"]["answer_status"], "answerable", "{kind:?}: {found}");
            assert_eq!(found["data"]["memories"].as_array().unwrap().len(), 2);
            for field in ["text", "memories"] {
                let evidence = found["data"][field].to_string();
                assert!(evidence.contains("Lena asked") && evidence.contains("river depot"));
                assert!(!evidence.contains("mill"));
            }
            withheld(q, json!({"k":1}));
        }
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn equal_value_and_different_qualifier_are_not_conflicts() {
    both(|kind| {
        let f = fx(kind);
        f.remember("A signed invoice records that Rafi paid 240 dollars for the repair.", &["Rafi"]);
        f.remember("A signed receipt records that Rafi paid $240 for the repair.", &["Rafi"]);
        f.remember("A signed invoice records that Rafi paid 90 dollars for the inspection.", &["Rafi"]);
        f.settle();
        let out = f.recall("How much did Rafi pay for the repair?", &["Rafi"], json!({}));
        assert_eq!(out["data"]["answer_status"], "answerable", "{kind:?}: {out}");
        assert!(out["data"]["text"].to_string().contains("240"));
        assert!(!out["data"]["text"].to_string().contains("90 dollars"));
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn choices_with_independent_contexts_preserve_both_sources() {
    both(|kind| {
        let f = fx(kind);
        f.remember("For the spring outing, Mina chose the Canal Trail.", &["Mina"]);
        f.remember("For the summer outing, Mina picked a shaded route along the ridge.", &["Mina"]);
        f.remember("Mina picked up maps for the outing at reception.", &["Mina"]);
        f.settle();
        let q = "Which route did Mina select for the outing?";
        let out = f.recall(q, &["Mina"], json!({}));
        assert_eq!(out["data"]["answer_status"], "ambiguous", "{kind:?}: {out}");
        assert_eq!(out["data"]["memories"].as_array().unwrap().len(), 2);
        for field in ["text", "memories"] {
            let evidence = out["data"][field].to_string();
            assert!(evidence.contains("Canal Trail") && evidence.contains("ridge"));
            assert!(!evidence.contains("reception"));
        }
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn a_report_author_is_not_the_payer() {
    both(|kind| {
        let f = fx(kind);
        f.remember("Ari's receipt says that Vic paid $75 for the van hire.", &["Ari", "Vic"]);
        f.remember("Ari's receipt says that Vic paid $95 for the van hire.", &["Ari", "Vic"]);
        f.settle();
        let author = f.recall("How much did Ari pay for the van hire?", &["Ari"], json!({}));
        assert_eq!(author["data"]["answer_status"], "abstain", "{kind:?}: {author}");
        assert!(author["data"]["memories"].as_array().unwrap().is_empty());
        assert!(!author["data"]["text"].to_string().contains("receipt"));
        let payer = f.recall("How much did Vic pay for the van hire?", &["Vic"], json!({}));
        assert_eq!(payer["data"]["answer_status"], "conflict", "{kind:?}: {payer}");
        assert_eq!(payer["data"]["memories"].as_array().unwrap().len(), 2);
    });
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR (v2 neural verifier)"]
fn signed_money_disagreement_is_a_conflict() {
    both(|kind| {
        let f = fx(kind);
        f.remember("A signed receipt records that Jo paid 240 dollars for the kiln repair.", &["Jo"]);
        f.remember("A signed receipt records that Jo paid 310 dollars for the kiln repair.", &["Jo"]);
        f.settle();
        let q = "How much did Jo pay for the kiln repair?";
        let out = f.recall(q, &["Jo"], json!({}));
        assert_eq!(out["data"]["answer_status"], "conflict", "{kind:?}: {out}");
        for field in ["text", "memories"] {
            let evidence = out["data"][field].to_string();
            assert!(evidence.contains("240 dollars") && evidence.contains("310 dollars"));
        }
        let cut = f.recall(q, &["Jo"], json!({"k":1}));
        assert_eq!(cut["data"]["answer_status"], "conflict", "{kind:?}: {cut}");
        assert!(cut["data"]["memories"].as_array().unwrap().is_empty());
        assert!(!cut["data"]["text"].to_string().contains("dollars"));
    });
}
