//! Appraisal through the live pipeline on both backends (P1b B2, A1b-1): salience from the
//! channels and the caps, self-report calibration, novelty, mention spotting and the social
//! signal, behavioural tagging, re-appraisal, the backfill of old stores, and `list`'s filters.
#![forbid(unsafe_code)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_memory_core::pipeline::{appraise, PipelineControl};
use agent_memory_core::ports::*;
use agent_memory_core::storage::*;
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_testkit::BackendKind;
use serde_json::{json, Value};

const T0: i64 = 1_772_355_600_000;

/// A signal a test writes the way capture will: channel, value, valence, tags, source kind, trust.
type Sig<'a> = (&'a str, f32, Option<f32>, &'a [&'a str], &'a str, &'a str);

struct Fx {
    engine: Arc<Engine>,
    clock: Arc<VirtualClock>,
    _dir: Option<agent_memory_testkit::backends::TempDir>,
}

fn fx(kind: BackendKind) -> Fx {
    let inst = kind.make().unwrap();
    let clock = Arc::new(VirtualClock::new(T0));
    let engine = Engine::open(EngineConfig::default(), inst.backend, clock.clone(), Arc::new(SeqIds::new(5)));
    let f = Fx {
        engine: Arc::new(engine),
        clock,
        _dir: inst.dir,
    };
    let r = f.call(
        &Caller::admin("adm"),
        "AgentCreate",
        json!({"meta": {}, "input": {"agent_id": "agt", "display_name": "A"}}),
    );
    assert!(r["error"].is_null(), "{r}");
    f
}

impl Fx {
    fn call(&self, c: &Caller, method: &str, req: Value) -> Value {
        self.engine.handle_json(c, method, &req.to_string()).to_amp_json().to_value()
    }

    fn agent(&self, method: &str, input: Value) -> Value {
        self.call(
            &Caller::agent("agt", "dev_agt"),
            method,
            json!({"meta": {"agent": "agt"}, "input": input}),
        )
    }

    fn remember(&self, input: Value) -> String {
        self.remember_in(input, json!({"agent": "agt"}))
    }

    fn remember_in(&self, input: Value, meta: Value) -> String {
        let r = self.call(&Caller::agent("agt", "dev_agt"), "Remember", json!({"meta": meta, "input": input}));
        assert!(r["error"].is_null(), "{r}");
        r["data"]["written"][0]["ref"].as_str().unwrap().to_string()
    }

    fn get(&self, r: &str) -> Value {
        self.agent("Get", json!({"refs": [r]}))["data"]["memories"][0].clone()
    }

    fn appraisal(&self, r: &str) -> (f64, f64, f64, Value) {
        let a = &self.get(r)["appraisal"];
        (
            a["salience"].as_f64().unwrap_or(0.0),
            a["valence"].as_f64().unwrap_or(0.0),
            a["surprise"].as_f64().unwrap_or(0.0),
            a["emotion"].clone(),
        )
    }

    fn drain(&self) {
        self.engine
            .drain(Some(&"agt".to_string()), Instant::now() + Duration::from_secs(30))
            .unwrap();
    }

    /// Writes signals for a memory the way capture (B4) will, then queues its re-appraisal.
    fn signal(&self, memory: &str, sigs: Vec<Sig>) {
        use agent_memory_core::model::enums::Trust;
        let store = self.engine.store("agt").unwrap().unwrap();
        let now = self.engine.now();
        let mut w = store.write(WriteOpts::default()).unwrap();
        let rid = w.by_ref(memory).unwrap()[0];
        let rows: Vec<SignalWrite> = sigs
            .into_iter()
            .map(|(channel, value, valence, tags, kind, trust)| SignalWrite {
                memory: rid,
                channel: channel.into(),
                value,
                valence,
                tags: tags.iter().map(|t| t.to_string()).collect(),
                source_kind: kind.into(),
                source_trust: match trust {
                    "system" => Trust::System,
                    "person" => Trust::Person,
                    "external" => Trust::External,
                    _ => Trust::Agent,
                },
                at: now,
            })
            .collect();
        w.put_signals(&rows).unwrap();
        appraise::request(w.as_mut(), &[rid], now).unwrap();
        w.commit().unwrap();
        self.drain();
    }
}

fn both(test: fn(BackendKind)) {
    test(BackendKind::Memory);
    test(BackendKind::SqliteNormal);
}

#[test]
fn every_memory_gets_an_appraisal_and_novelty_falls_with_overlap() {
    both(|kind| {
        let f = fx(kind);
        let a = f.remember(json!({"text": "The billing service retries failed invoices every night"}));
        f.drain();
        let first = f.appraisal(&a);
        assert!(
            first.0 > 0.15 && first.0 < 0.25,
            "{kind:?}: a first memory has only its novelty (0.3 · 1.0 · 0.7): {first:?}"
        );
        assert_eq!(f.get(&a)["stage"], "consolidated");
        let b = f.remember(json!({"text": "The billing service retries failed invoices every night"}));
        let c = f.remember(json!({"text": "Quarterly planning happens in the Lisbon office with catering"}));
        f.drain();
        let (sb, sc) = (f.appraisal(&b).0, f.appraisal(&c).0);
        // The duplicate is merged by the link stage; the unrelated memory is as novel as the first.
        assert!(sc >= first.0 - 0.03, "{kind:?}: {sc} vs {first:?}");
        assert!(sb <= sc, "{kind:?}: {sb}");
    });
}

#[test]
fn self_report_inflation_is_calibrated_away_and_capped() {
    both(|kind| {
        let f = fx(kind);
        let mut last = 0.0;
        // An agent that says "1.0" about everything: its reports stop standing out.
        for i in 0..40 {
            let r = f.remember(json!({"text": format!("Renamed variable number {i} in the parser module"), "intensity": 1.0}));
            f.drain();
            last = f.appraisal(&r).0;
            assert!(last <= 0.55 + 1e-6, "{kind:?}: self-report alone is capped: {last}");
        }
        let quiet = f.remember(json!({"text": "Renamed another variable in an unrelated lexer module"}));
        f.drain();
        let q = f.appraisal(&quiet).0;
        assert!((last - q).abs() <= 0.05, "{kind:?}: inflation delta {last} vs {q}");
    });
}

#[test]
fn outcomes_order_salience_and_label_emotions() {
    both(|kind| {
        let f = fx(kind);
        let plain = f.remember(json!({"text": "Updated the changelog wording", "kind": "event"}));
        let ci = f.remember(json!({"text": "CI failed on the protected branch after the migration", "kind": "event"}));
        let revert = f.remember(json!({"text": "The migration was reverted from main in production", "kind": "event"}));
        let ok = f.remember(json!({"text": "Review approved the retry fix", "kind": "event"}));
        f.drain();
        f.signal(&ci, vec![("outcome", 0.7, Some(-0.7), &["failure"], "ci", "system")]);
        f.signal(
            &revert,
            vec![
                ("outcome", 0.8, Some(-0.8), &["loss"], "revert", "system"),
                ("stakes", 1.0, None, &[], "engine", "agent"),
                ("surprise", 1.0, None, &[], "engine", "agent"),
            ],
        );
        f.signal(&ok, vec![("outcome", 0.3, Some(0.5), &["success"], "review", "system")]);
        let (p, c, r, g) = (f.appraisal(&plain), f.appraisal(&ci), f.appraisal(&revert), f.appraisal(&ok));
        assert!(r.0 > c.0 && c.0 > g.0 && g.0 > p.0, "{kind:?}: {p:?} {c:?} {r:?} {g:?}");
        assert!(r.0 > 0.85, "{kind:?}: {r:?}");
        assert!(r.1 < -0.7 && g.1 > 0.4 && c.1 < -0.6, "{kind:?}: valence follows the outcomes");
        assert_eq!(r.3, "sadness", "{kind:?}");
        assert_eq!(g.3, "joy", "{kind:?}");
    });
}

#[test]
fn a_salient_event_tags_its_trajectory_neighbours() {
    both(|kind| {
        let f = fx(kind);
        let say = |s: &str| f.remember_in(json!({"text": s, "kind": "event"}), json!({"agent": "agt", "trajectory": "t-1"}));
        let before = say("Ran the schema migration dry run");
        f.clock.advance(5 * 60_000).unwrap();
        let event = say("The migration broke production orders");
        f.clock.advance(5 * 60_000).unwrap();
        let after = say("Rolled back the migration by hand");
        f.clock.advance(3 * 3_600_000).unwrap();
        let far = say("Wrote the postmortem outline");
        f.drain();
        let base = f.appraisal(&before).0;
        f.signal(&event, vec![("outcome", 1.0, Some(-1.0), &["loss"], "incident", "system")]);
        f.drain();
        let (b, e, a, z) = (
            f.appraisal(&before).0,
            f.appraisal(&event).0,
            f.appraisal(&after).0,
            f.appraisal(&far).0,
        );
        assert!(e >= 0.6, "{kind:?}: {e}");
        assert!(b > base + 0.05, "{kind:?}: the step before is kept with the failure: {base} -> {b}");
        assert!(a > base + 0.05, "{kind:?}: the step after too: {a}");
        assert!(z < b, "{kind:?}: a memory outside the window is not tagged: {z}");
    });
}

#[test]
fn a_person_mentioned_in_the_text_is_spotted_and_makes_the_memory_social() {
    both(|kind| {
        let f = fx(kind);
        // Ana exists as a person node (created by a first memory's `about`).
        f.remember(json!({"text": "Ana leads the platform team", "about": ["Ana"], "entity_kinds": {"Ana": "person"}}));
        f.drain();
        let plain = f.remember(json!({"text": "Reviewed the cache eviction patch"}));
        let named = f.remember(json!({"text": "Ana prefers small pull requests for the cache eviction patch"}));
        f.drain();
        let (p, n) = (f.appraisal(&plain).0, f.appraisal(&named).0);
        assert!(n > p, "{kind:?}: social adds to the named memory: {n} vs {p}");
        let about = f.agent("About", json!({"entity": "Ana"}));
        assert!(about["error"].is_null(), "{about}");
        assert!(
            about.to_string().contains("small pull requests"),
            "{kind:?}: the spotted mention is an edge: {about}"
        );
    });
}

#[test]
fn list_filters_by_salience_and_emotion_and_groups_by_emotion() {
    both(|kind| {
        let f = fx(kind);
        let a = f.remember(json!({"text": "CI failed after the dependency bump", "kind": "event"}));
        let b = f.remember(json!({"text": "Reviewer approved the dependency bump", "kind": "event"}));
        let c = f.remember(json!({"text": "Lunch is at noon on fridays", "kind": "event"}));
        f.drain();
        f.signal(&a, vec![("outcome", 0.9, Some(-0.9), &["loss"], "ci", "system")]);
        f.signal(&b, vec![("outcome", 0.9, Some(0.9), &["success"], "review", "system")]);
        let l = f.agent("List", json!({"min_salience": 0.5, "order": "salience"}));
        assert!(l["error"].is_null(), "{kind:?}: {l}");
        let refs: Vec<&str> = l["data"]["memories"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["ref"].as_str().unwrap())
            .collect();
        assert_eq!(refs.len(), 2, "{kind:?}: {l}");
        assert!(refs.contains(&a.as_str()) && refs.contains(&b.as_str()) && !refs.contains(&c.as_str()));
        let joy = f.agent("List", json!({"emotion": "joy"}));
        let refs: Vec<&str> = joy["data"]["memories"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["ref"].as_str().unwrap())
            .collect();
        assert_eq!(refs, vec![b.as_str()], "{kind:?}: {joy}");
        let by = f.agent("List", json!({"mode": "count", "group_by": "emotion"}));
        let groups = by["data"]["groups"].to_string();
        assert!(
            groups.contains("joy") && groups.contains("sadness") && groups.contains("neutral"),
            "{kind:?}: {groups}"
        );
    });
}

#[test]
fn the_backfill_appraises_a_store_written_before_appraisal_at_low_priority() {
    both(|kind| {
        let f = fx(kind);
        let a = f.remember(json!({"text": "Legacy memory one about retries", "intensity": 0.9, "outcome": "success"}));
        let b = f.remember(json!({"text": "Legacy memory two about queues"}));
        f.drain();
        // Pretend the store predates appraisal: wipe the appraisal columns and the signals' effect.
        let store = f.engine.store("agt").unwrap().unwrap();
        let mut w = store.write(WriteOpts::default()).unwrap();
        for r in [&a, &b] {
            let rid = w.by_ref(r).unwrap()[0];
            w.update_memories(&[MemoryChange {
                rid,
                appraisal: Some(Default::default()),
                ..Default::default()
            }])
            .unwrap();
        }
        w.commit().unwrap();
        assert_eq!(f.appraisal(&a).0, 0.0);
        let batches = appraise::backfill_agent(&f.engine, &"agt".to_string()).unwrap();
        assert!(batches >= 1);
        // The backfill only queued jobs, at the lowest priority.
        let depth = store.read().unwrap().pipeline_depth().unwrap();
        assert!(depth.ready_jobs >= 1, "{kind:?}: {depth:?}");
        f.drain();
        assert!(
            f.appraisal(&a).0 > 0.0,
            "{kind:?}: the legacy memory was appraised from its signals"
        );
        // A second pass finds it done and queues nothing.
        let again = appraise::backfill_agent(&f.engine, &"agt".to_string()).unwrap();
        assert_eq!(again, 1);
        let mut w = store.write(WriteOpts::default()).unwrap();
        let left = w
            .claim(
                "dbg",
                &[
                    JobKind::Encode,
                    JobKind::Appraise,
                    JobKind::Link,
                    JobKind::Consolidate,
                    JobKind::Reappraise,
                ],
                f.engine.now(),
                1000,
                10,
            )
            .unwrap();
        assert!(left.is_empty(), "{kind:?}: {left:?}");
    });
}

#[test]
fn the_workspace_and_the_session_focus_are_weak_seeds_that_rank_without_delivering_rules() {
    both(|kind| {
        let f = fx(kind);
        // Six memories match the query well and name no entity; the seventh matches weakly and
        // mentions the repository, so only a seed for the repository can lift it.
        for i in 0..6 {
            f.remember(json!({"text": format!("Retry logic lives in module number {i} of the request handler")}));
        }
        let b = f.remember(json!({
            "text": "Billing code uses retries",
            "about": ["billing-repo"],
            "entity_kinds": {"billing-repo": "repo"}
        }));
        f.drain();
        let score = |meta: Value, input: Value| -> f64 {
            let r = f.call(&Caller::agent("agt", "dev_agt"), "Recall", json!({"meta": meta, "input": input}));
            assert!(r["error"].is_null(), "{r}");
            r["data"]["memories"]
                .as_array()
                .unwrap()
                .iter()
                .find(|m| m["ref"] == b.as_str())
                .unwrap()["score"]
                .as_f64()
                .unwrap()
        };
        let q = json!({"query": "retry logic module"});
        let base = score(json!({"agent": "agt"}), q.clone());
        let ws = score(json!({"agent": "agt", "workspace": "/home/dev/src/billing-repo"}), q.clone());
        assert!(ws > base, "{kind:?}: the workspace repository is a weak seed: {ws} vs {base}");
        // The session focus: an explicit `about` call makes the entity a weak seed for the session.
        let s = json!({"agent": "agt", "session": {"id": "s-focus"}});
        let _ = f.call(
            &Caller::agent("agt", "dev_agt"),
            "Recall",
            json!({"meta": s.clone(), "input": {"query": "billing-repo", "about": ["billing-repo"]}}),
        );
        let focused = score(s, q.clone());
        assert!(
            focused > base,
            "{kind:?}: the session's focus follows the thread of the work: {focused} vs {base}"
        );
        let other = score(json!({"agent": "agt", "session": {"id": "other"}}), q);
        assert!((other - base).abs() < 1e-9, "{kind:?}: another session has no focus");
    });
}

/// Kendall τ between the engine's salience and an expert ordering (S6, A1b-1: τ ≥ 0.8).
#[test]
fn salience_orders_events_like_an_expert_does() {
    both(|kind| {
        let f = fx(kind);
        // Highest expert rank first; the defaults of model §4.2.
        let events: [(&str, Vec<Sig>); 9] = [
            (
                "Production outage after the schema change was linked to our work",
                vec![
                    ("outcome", 1.0, Some(-1.0), &["loss"], "incident", "system"),
                    ("stakes", 1.0, None, &[], "engine", "agent"),
                ],
            ),
            (
                "Never do that again, you dropped the wrong table",
                vec![("feedback", 0.9, Some(-1.0), &["corrected"], "person", "person")],
            ),
            (
                "CI failed on the protected branch for the retry change",
                vec![("outcome", 0.7, Some(-0.7), &["failure"], "ci", "system")],
            ),
            (
                "First green run after three failures on the flaky billing test",
                vec![
                    ("outcome", 0.6, Some(0.8), &["success"], "ci", "system"),
                    ("surprise", 0.5, None, &[], "engine", "agent"),
                ],
            ),
            (
                "Review rejected the approach to caching sessions",
                vec![("outcome", 0.5, Some(-0.5), &["rejected"], "review", "system")],
            ),
            (
                "The change was merged after a quick look",
                vec![("outcome", 0.4, Some(0.6), &["success"], "merge", "system")],
            ),
            (
                "Review approved the follow up cleanup",
                vec![("outcome", 0.3, Some(0.5), &["success"], "review", "system")],
            ),
            (
                "Sandbox denied writing outside the workspace",
                vec![("outcome", 0.3, Some(-0.3), &["blocked"], "hook", "agent")],
            ),
            ("Updated the wording of a comment", vec![]),
        ];
        let mut got = Vec::new();
        for (text, sigs) in &events {
            let r = f.remember(json!({"text": text, "kind": "event"}));
            f.drain();
            if !sigs.is_empty() {
                f.signal(&r, sigs.clone());
            }
            got.push(f.appraisal(&r).0);
        }
        let (mut conc, mut disc) = (0i32, 0i32);
        for i in 0..got.len() {
            for j in i + 1..got.len() {
                // The expert ranks i above j; ties of the engine count against it.
                if got[i] > got[j] {
                    conc += 1;
                } else {
                    disc += 1;
                }
            }
        }
        let tau = f64::from(conc - disc) / f64::from(conc + disc);
        assert!(tau >= 0.8, "{kind:?}: tau {tau}: {got:?}");
    });
}

/// Equal intensity, opposite outcome: the salience gap stays within 0.02 (S6, A1b-1).
#[test]
fn success_and_failure_of_equal_intensity_are_equally_salient() {
    both(|kind| {
        let f = fx(kind);
        let good =
            f.remember(json!({"text": "Billing fix shipped smoothly overnight", "kind": "event", "outcome": "success", "intensity": 0.8}));
        let bad = f.remember(
            json!({"text": "Warehouse sync crashed, alerts flooded oncall", "kind": "event", "outcome": "failure", "intensity": 0.8}),
        );
        f.drain();
        let (g, b) = (f.appraisal(&good), f.appraisal(&bad));
        assert!((g.0 - b.0).abs() <= 0.02, "{kind:?}: {g:?} {b:?}");
        assert!(g.1 > 0.0 && b.1 < 0.0, "{kind:?}: the valence has the outcome's sign");
        assert!((g.1 + b.1).abs() <= 0.02, "{kind:?}: and its size");
    });
}

/// Model §4.2: the first success after two failures in a trajectory is 0.6 / +0.8 with surprise 0.5.
#[test]
fn the_first_success_after_two_failures_gets_the_stronger_row() {
    both(|kind| {
        let f = fx(kind);
        let say = |s: &str| f.remember_in(json!({"text": s, "kind": "event"}), json!({"agent": "agt", "trajectory": "t-9"}));
        let (a, b, c) = (
            say("Quartz test run failed in the parser"),
            say("Marble test run failed again in the lexer"),
            say("Velvet test run passed at last"),
        );
        f.drain();
        f.signal(&a, vec![("outcome", 0.5, Some(-0.5), &["failure"], "test", "system")]);
        f.signal(&b, vec![("outcome", 0.5, Some(-0.5), &["failure"], "test", "system")]);
        f.signal(&c, vec![("outcome", 0.3, Some(0.5), &["success"], "test", "system")]);
        let (s, v, su, _) = f.appraisal(&c);
        assert!(s > 0.5 && v >= 0.69 && su >= 0.34, "{kind:?}: {s} {v} {su}");
        let lone = f.remember_in(
            json!({"text": "Onyx test run passed first time", "kind": "event"}),
            json!({"agent": "agt", "trajectory": "t-10"}),
        );
        f.drain();
        f.signal(&lone, vec![("outcome", 0.3, Some(0.5), &["success"], "test", "system")]);
        assert!(f.appraisal(&lone).0 < s - 0.1, "{kind:?}: a plain success stays at the default row");
    });
}
