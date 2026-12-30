//! Updating a memory that is only partly outdated (T-A1459).
//!
//! Models the 29 December 2026 case with invented names: one memory records the
//! running versions of four depots; later one depot upgrades. Recall for the
//! changed depot must give the new value first (not `ambiguous` or `conflict`
//! with the outdated memory first), while the other three depots stay available.
#![forbid(unsafe_code)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use agent_memory_core::ports::{EmbedError, QueryIntent, Relation, SeqIds, Verifier, VerifierScores, VirtualClock};
use agent_memory_core::proto::v1::*;
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_store_memory::MemoryBackend;
use prost::Message;

const AGENT: &str = "agt_partial";
const T0: i64 = 1_760_000_000_000;
const HOUR: i64 = 3_600_000;
const DEPOTS: [&str; 4] = ["Depot-1", "Depot-2", "Depot-3", "Depot-4"];

fn depots_in(text: &str) -> Vec<&'static str> {
    DEPOTS.iter().copied().filter(|d| text.contains(d)).collect()
}

fn speaker_of(text: &str) -> Option<&str> {
    let (prefix, _) = text.split_once(": ")?;
    if !prefix.is_empty() && !prefix.contains(' ') {
        Some(prefix)
    } else {
        None
    }
}

#[derive(Clone, Copy)]
enum WholeBehavior {
    /// Whole-memory comparison says the older memory is over (`replaces`).
    Replaces,
    /// Whole-memory comparison says the two memories disagree (`conflicts`).
    Conflicts,
    /// Whole-memory comparison says the two memories are unrelated.
    Unrelated,
}

/// Models a verifier comparing version statements about depots:
/// - Two single-depot statements about the same depot (and same speaker) with different text: `replaces`.
/// - Statements from different speakers (`"Adaeze: ..."` vs `"Kofi: ..."`) never replace each other.
/// - A single-depot update against a whole multi-depot memory follows `whole`.
/// - On recall, any memory mentioning the asked depot's version supports the question.
struct DepotVersions {
    whole: WholeBehavior,
    relate_calls: Arc<AtomicUsize>,
}

impl Verifier for DepotVersions {
    fn ready(&self) -> bool {
        true
    }

    fn reads_intent(&self) -> bool {
        true
    }

    fn relate(&self, pairs: &[(&str, &str)]) -> std::result::Result<Option<Vec<Relation>>, EmbedError> {
        self.relate_calls.fetch_add(1, Ordering::Relaxed);
        let one = |(newer, older): &(&str, &str)| {
            if let (Some(sn), Some(so)) = (speaker_of(newer), speaker_of(older)) {
                if sn != so {
                    return Relation {
                        conflicts: 0.80,
                        ..Default::default()
                    };
                }
            }
            let dn = depots_in(newer);
            let do_ = depots_in(older);
            if dn.len() == 1 && do_.len() == 1 && dn[0] == do_[0] && newer.contains("runs v") && older.contains("runs v") && newer != older
            {
                Relation {
                    replaces: 0.95,
                    ..Default::default()
                }
            } else if dn.len() == 1 && do_.len() > 1 && do_.contains(&dn[0]) {
                match self.whole {
                    WholeBehavior::Replaces => Relation {
                        replaces: 0.94,
                        ..Default::default()
                    },
                    WholeBehavior::Conflicts => Relation {
                        conflicts: 0.85,
                        ..Default::default()
                    },
                    WholeBehavior::Unrelated => Relation::default(),
                }
            } else {
                Relation::default()
            }
        };
        Ok(Some(pairs.iter().map(one).collect()))
    }

    fn verify(&self, pairs: &[(&str, &str)]) -> std::result::Result<Vec<VerifierScores>, EmbedError> {
        let score = |support, contradict, absent| VerifierScores {
            support,
            contradict,
            absent,
            ..Default::default()
        };
        Ok(pairs
            .iter()
            .map(|(a, b)| {
                if *b == QueryIntent::PAIR {
                    return score(0.0, 1.0, 0.0);
                }
                if a.contains('?') {
                    let qd = depots_in(a);
                    if qd.len() == 1 && b.contains(qd[0]) && b.contains("runs v") {
                        return score(0.90, 0.0, 0.10);
                    }
                    if a.contains("each depot") && b.contains("runs v") {
                        return score(0.90, 0.0, 0.10);
                    }
                    if a.contains("close") && b.contains("closes") {
                        return score(0.90, 0.0, 0.10);
                    }
                    return score(0.02, 0.0, 0.98);
                }
                // Pairwise recall check: neither the whole multi-depot memory nor the
                // single-depot update entails the other.
                score(0.15, 0.0, 0.85)
            })
            .collect())
    }
}

struct Bank {
    engine: Engine,
    clock: Arc<VirtualClock>,
    relate_calls: Arc<AtomicUsize>,
}

impl Bank {
    fn new(whole: WholeBehavior) -> Self {
        let mut cfg = EngineConfig::default();
        cfg.recall.verify_on_read = true;
        let clock = Arc::new(VirtualClock::new(T0));
        let relate_calls = Arc::new(AtomicUsize::new(0));
        let engine = Engine::open(cfg, Arc::new(MemoryBackend::new()), clock.clone(), Arc::new(SeqIds::new(11))).with_verifier(Arc::new(
            DepotVersions {
                whole,
                relate_calls: relate_calls.clone(),
            },
        ));
        let bank = Self {
            engine,
            clock,
            relate_calls,
        };
        let create = AgentCreateInput {
            agent_id: Some(AGENT.into()),
            display_name: "Partial".into(),
            ..Default::default()
        };
        bank.call::<_, AgentCreateOutput>(&Caller::admin("adm"), "AgentCreate", "", create);
        bank
    }

    fn call<I: Message, O: Message + Default>(&self, caller: &Caller, method: &str, agent: &str, input: I) -> O {
        let meta = RequestMeta {
            agent: agent.into(),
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

    fn save_kind(&self, text: &str, kind: MemoryKind) -> String {
        self.clock.advance(HOUR).unwrap();
        let input = RememberInput {
            text: text.into(),
            kind: Some(kind as i32),
            ..Default::default()
        };
        let out: RememberOutput = self.call(&Caller::agent(AGENT, "tok"), "Remember", AGENT, input);
        agent_memory_core::pipeline::run_pending(&self.engine, &AGENT.to_string(), true).unwrap();
        out.written.first().expect("saved memory").r#ref.clone()
    }

    fn save(&self, text: &str) -> String {
        self.save_kind(text, MemoryKind::Fact)
    }

    /// Saves what has held since `valid_from`, after what was saved before.
    fn save_since(&self, text: &str, valid_from: i64) -> String {
        self.clock.advance(HOUR).unwrap();
        let input = RememberInput {
            text: text.into(),
            kind: Some(MemoryKind::Fact as i32),
            valid_from: Some(agent_memory_core::proto::time::ms_timestamp(valid_from)),
            ..Default::default()
        };
        let out: RememberOutput = self.call(&Caller::agent(AGENT, "tok"), "Remember", AGENT, input);
        agent_memory_core::pipeline::run_pending(&self.engine, &AGENT.to_string(), true).unwrap();
        out.written.first().expect("saved memory").r#ref.clone()
    }

    fn forget(&self, mem_ref: &str, purge: bool) {
        self.call::<_, ForgetOutput>(
            &Caller::agent(AGENT, "tok"),
            "Forget",
            AGENT,
            ForgetInput {
                target: Some(forget_input::Target::Refs(RefList {
                    refs: vec![mem_ref.into()],
                })),
                reason: "retracted".into(),
                purge,
            },
        );
    }

    fn ask(&self, query: &str) -> RecallOutput {
        self.call(
            &Caller::agent(AGENT, "tok"),
            "Recall",
            AGENT,
            RecallInput {
                query: Some(query.into()),
                ..Default::default()
            },
        )
    }
}

#[test]
fn changing_one_depot_version_puts_new_value_first_and_keeps_other_depots() {
    let bank = Bank::new(WholeBehavior::Replaces);
    let all_four = bank.save("Depot-1 runs v2.1.4. Depot-2 runs v2.1.4. Depot-3 runs v2.1.3. Depot-4 runs v2.1.4.");
    let updated = bank.save("Depot-1 now runs v2.2.0.");

    // Changed part: recall must give the new value first and not close or hide the rest.
    let depot1 = bank.ask("What version is Depot-1 running?");
    assert_eq!(depot1.answer_status.as_deref(), Some("answerable"), "{}", depot1.text);
    assert_eq!(
        depot1.memories.first().map(|m| m.r#ref.as_str()),
        Some(updated.as_str()),
        "expected new value {updated} first, got:\n{}",
        depot1.text
    );

    // Unchanged parts: the other three depots must stay available.
    for (depot, version) in [("Depot-2", "v2.1.4"), ("Depot-3", "v2.1.3"), ("Depot-4", "v2.1.4")] {
        let out = bank.ask(&format!("What version is {depot} running?"));
        assert_eq!(out.answer_status.as_deref(), Some("answerable"), "{depot}:\n{}", out.text);
        assert_eq!(
            out.memories.first().map(|m| m.r#ref.as_str()),
            Some(all_four.as_str()),
            "{depot}:\n{}",
            out.text
        );
        assert!(out.memories[0].text.contains(version), "{depot}:\n{}", out.text);
    }
}

#[test]
fn changing_one_depot_version_does_not_leave_a_conflict_when_whole_memory_disagrees() {
    let bank = Bank::new(WholeBehavior::Conflicts);
    let all_four = bank.save("Depot-1 runs v2.1.4. Depot-2 runs v2.1.4. Depot-3 runs v2.1.3. Depot-4 runs v2.1.4.");
    let updated = bank.save("Depot-1 now runs v2.2.0.");

    let depot1 = bank.ask("What version is Depot-1 running?");
    assert_eq!(depot1.answer_status.as_deref(), Some("answerable"), "{}", depot1.text);
    assert_eq!(
        depot1.memories.first().map(|m| m.r#ref.as_str()),
        Some(updated.as_str()),
        "expected new value {updated} first, got:\n{}",
        depot1.text
    );

    let depot2 = bank.ask("What version is Depot-2 running?");
    assert_eq!(depot2.answer_status.as_deref(), Some("answerable"), "{}", depot2.text);
    assert_eq!(
        depot2.memories.first().map(|m| m.r#ref.as_str()),
        Some(all_four.as_str()),
        "{}",
        depot2.text
    );
}

#[test]
fn chained_partial_updates_keep_latest_first() {
    let bank = Bank::new(WholeBehavior::Conflicts);
    let all_four = bank.save("Depot-1 runs v2.1.4. Depot-2 runs v2.1.4. Depot-3 runs v2.1.3. Depot-4 runs v2.1.4.");
    let _v22 = bank.save("Depot-1 now runs v2.2.0.");
    let v23 = bank.save("Depot-1 now runs v2.3.0.");

    let depot1 = bank.ask("What version is Depot-1 running?");
    assert_eq!(depot1.answer_status.as_deref(), Some("answerable"), "{}", depot1.text);
    assert_eq!(
        depot1.memories.first().map(|m| m.r#ref.as_str()),
        Some(v23.as_str()),
        "expected latest update {v23} first, got:\n{}",
        depot1.text
    );

    let depot2 = bank.ask("What version is Depot-2 running?");
    assert_eq!(depot2.answer_status.as_deref(), Some("answerable"), "{}", depot2.text);
    assert_eq!(
        depot2.memories.first().map(|m| m.r#ref.as_str()),
        Some(all_four.as_str()),
        "{}",
        depot2.text
    );
}

#[test]
fn retracting_newer_update_restores_older_memory_answer() {
    let bank = Bank::new(WholeBehavior::Conflicts);
    let all_four = bank.save("Depot-1 runs v2.1.4. Depot-2 runs v2.1.4. Depot-3 runs v2.1.3. Depot-4 runs v2.1.4.");
    let updated = bank.save("Depot-1 now runs v2.2.0.");

    let before = bank.ask("What version is Depot-1 running?");
    assert_eq!(before.memories.first().map(|m| m.r#ref.as_str()), Some(updated.as_str()));

    bank.forget(&updated, false);

    let after = bank.ask("What version is Depot-1 running?");
    assert_eq!(after.answer_status.as_deref(), Some("answerable"), "{}", after.text);
    assert_eq!(
        after.memories.first().map(|m| m.r#ref.as_str()),
        Some(all_four.as_str()),
        "expected older memory {all_four} to answer again after retracting {updated}, got:\n{}",
        after.text
    );
}

#[test]
fn purging_newer_update_leaves_older_memory_intact_and_answering() {
    let bank = Bank::new(WholeBehavior::Conflicts);
    let all_four = bank.save("Depot-1 runs v2.1.4. Depot-2 runs v2.1.4. Depot-3 runs v2.1.3. Depot-4 runs v2.1.4.");
    let updated = bank.save("Depot-1 now runs v2.2.0.");

    let before = bank.ask("What version is Depot-1 running?");
    assert_eq!(before.memories.first().map(|m| m.r#ref.as_str()), Some(updated.as_str()));

    bank.forget(&updated, true);

    let after = bank.ask("What version is Depot-1 running?");
    assert_eq!(after.answer_status.as_deref(), Some("answerable"), "{}", after.text);
    assert_eq!(
        after.memories.first().map(|m| m.r#ref.as_str()),
        Some(all_four.as_str()),
        "expected older memory {all_four} to stay intact and answer again after purging {updated}, got:\n{}",
        after.text
    );
}

#[test]
fn news_about_one_part_costs_no_extra_model_call() {
    let bank = Bank::new(WholeBehavior::Replaces);
    bank.save("Depot-1 runs v2.1.4. Depot-2 runs v2.1.4. Depot-3 runs v2.1.3. Depot-4 runs v2.1.4.");
    let before = bank.relate_calls.load(Ordering::Relaxed);
    bank.save("Depot-1 now runs v2.2.0.");
    let calls = bank.relate_calls.load(Ordering::Relaxed) - before;
    assert_eq!(calls, 1, "only the whole-memory comparison may reach the model");
}

#[test]
fn news_that_names_no_part_ends_the_whole_memory() {
    let bank = Bank::new(WholeBehavior::Replaces);
    // Both sentences name both depots, so the news about one depot singles out neither.
    let old = bank.save("Depot-1 is on v2.1.4, as is Depot-2. Depot-1 and Depot-2 report on Fridays.");
    let new = bank.save("Depot-1 now runs v2.2.0.");

    let out = bank.ask("What version is Depot-1 running?");
    let refs: Vec<&str> = out.memories.iter().map(|m| m.r#ref.as_str()).collect();
    assert!(refs.contains(&new.as_str()) && !refs.contains(&old.as_str()), "{}", out.text);
}

#[test]
fn disagreement_about_different_people_stays_untouched() {
    let bank = Bank::new(WholeBehavior::Conflicts);
    bank.save("Adaeze: Depot-1 runs v2.1.4. Depot-2 runs v2.1.4.");
    bank.save("Kofi: Depot-1 runs v2.2.0.");

    let out = bank.ask("What version is Depot-1 running?");
    assert_ne!(
        out.answer_status.as_deref(),
        Some("answerable"),
        "disagreement between two speakers must not silently supersede:\n{}",
        out.text
    );
}

#[test]
fn disagreement_at_different_times_for_events_stays_untouched() {
    let bank = Bank::new(WholeBehavior::Conflicts);
    let e1 = bank.save_kind("Depot-1 runs v2.1.4. Depot-2 runs v2.1.4.", MemoryKind::Event);
    let e2 = bank.save_kind("Depot-1 runs v2.2.0.", MemoryKind::Event);

    let out = bank.ask("What version is Depot-1 running?");
    let refs: Vec<&str> = out.memories.iter().map(|m| m.r#ref.as_str()).collect();
    assert!(
        refs.contains(&e1.as_str()) && refs.contains(&e2.as_str()),
        "events at different times must both stay present:\n{}",
        out.text
    );
    assert!(
        out.text.contains(&format!("ANSWERED BY {e1}, {e2}")) || out.text.contains(&format!("ANSWERED BY {e2}, {e1}")),
        "events at different times must not supersede each other:\n{}",
        out.text
    );
}

#[test]
fn genuine_alternatives_for_different_cases_remain_ambiguous() {
    let bank = Bank::new(WholeBehavior::Unrelated);
    bank.save("Depot-1 closes at six.");
    bank.save("Depot-1, south gate, closes at nine.");

    let out = bank.ask("When does Depot-1 close?");
    assert_eq!(out.answer_status.as_deref(), Some("ambiguous"), "{}", out.text);
}

#[test]
fn news_after_a_lead_in_ends_the_whole_memory() {
    let bank = Bank::new(WholeBehavior::Replaces);
    let old = bank.save("Oh, one more thing. Depot-1 runs v2.1.4.");
    let new = bank.save("Depot-1 now runs v2.2.0.");

    let out = bank.ask("What version is Depot-1 running?");
    let refs: Vec<&str> = out.memories.iter().map(|m| m.r#ref.as_str()).collect();
    assert!(refs.contains(&new.as_str()) && !refs.contains(&old.as_str()), "{}", out.text);
}

#[test]
fn news_that_only_adds_ends_nothing() {
    let bank = Bank::new(WholeBehavior::Replaces);
    let old = bank.save("Depot-1 runs v2.1.4.");
    bank.save("Please also add that Depot-1 runs v2.2.0.");

    let out = bank.ask("What version is Depot-1 running?");
    assert!(out.memories.iter().any(|m| m.r#ref == old), "{}", out.text);
}

/// The wording of 29 December 2026: the old value of the changed depot also stands in a list
/// inside one of the sentences.
#[test]
fn a_depot_named_in_a_list_inside_a_sentence_gets_the_new_version_first() {
    for whole in [WholeBehavior::Replaces, WholeBehavior::Conflicts] {
        let bank = Bank::new(whole);
        let old = bank.save(
            "As of 29 December the depots no longer run v1.8. Depot-1 runs v2.3. Depot-2, Depot-3 and Depot-4 run \
             their own build from 26 December. Depot-2 is next to get v2.5.",
        );
        let new = bank.save("Depot-2 runs v2.5 since 29 December, about 15:37 UTC.");

        let out = bank.ask("Which version runs on each depot?");
        assert_eq!(out.answer_status.as_deref(), Some("answerable"), "{}", out.text);
        assert_eq!(out.memories.first().map(|m| m.r#ref.as_str()), Some(new.as_str()), "{}", out.text);
        let kept = out.memories.iter().find(|m| m.r#ref == old);
        assert!(
            kept.is_some_and(|m| ["Depot-1", "Depot-3", "Depot-4"].iter().all(|d| m.text.contains(d))),
            "the other depots must still be found:\n{}",
            out.text
        );
    }
}

/// The list is written down after two of its depots have already changed.
#[test]
fn a_list_saved_late_gets_every_later_change_first() {
    let bank = Bank::new(WholeBehavior::Conflicts);
    let first = bank.save("Depot-1 now runs v2.2.0.");
    let second = bank.save("Depot-2 now runs v2.2.0.");
    let list = bank.save_since("Depot-1 runs v2.1.4. Depot-2 runs v2.1.4. Depot-3 runs v2.1.3.", T0);

    for (depot, newest) in [("Depot-1", &first), ("Depot-2", &second), ("Depot-3", &list)] {
        let out = bank.ask(&format!("What version is {depot} running?"));
        assert_eq!(out.answer_status.as_deref(), Some("answerable"), "{depot}:\n{}", out.text);
        assert_eq!(
            out.memories.first().map(|m| m.r#ref.as_str()),
            Some(newest.as_str()),
            "{depot}:\n{}",
            out.text
        );
    }
}

#[test]
fn inspect_shows_a_partial_update_on_both_sides_and_marks_it() {
    let bank = Bank::new(WholeBehavior::Replaces);
    let list = bank.save("Depot-1 runs v2.1.4. Depot-2 runs v2.1.4.");
    let updated = bank.save("Depot-1 now runs v2.2.0.");

    let inspector = bank.engine.inspect(AGENT).unwrap();
    for mem_ref in [&list, &updated] {
        let chain = inspector.lineage(mem_ref).unwrap().chain;
        assert_eq!(chain.len(), 2, "{mem_ref}");
        let (older, newer) = (&chain[0], &chain[1]);
        assert_eq!((&older.memory.r#ref, &newer.memory.r#ref), (&list, &updated), "{mem_ref}");
        let by = older.superseded_by.iter().map(|n| (&n.r#ref, n.partial));
        assert_eq!(by.collect::<Vec<_>>(), [(&updated, true)], "{mem_ref}");
        let of = newer.supersedes.iter().map(|n| (&n.r#ref, n.partial));
        assert_eq!(of.collect::<Vec<_>>(), [(&list, true)], "{mem_ref}");
        assert!(older.memory.valid_to.is_none() && older.supersedes.is_empty() && newer.superseded_by.is_empty());
    }
}
