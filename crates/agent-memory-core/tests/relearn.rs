//! `maintain relearn`: what the local curator once wrote itself is closed, what that had closed holds again unless
//! it was replaced indeed, and the conversations are quoted.
#![forbid(unsafe_code)]

use std::result::Result;
use std::sync::Arc;

use agent_memory_core::model::memory::PINNED_TAG;
use agent_memory_core::pipeline::{distill, run_pending};
use agent_memory_core::ports::*;
use agent_memory_core::proto::v1::*;
use agent_memory_core::storage::{MemRid, Memory, MemoryChange, WriteOpts};
use agent_memory_core::write::reconcile::apply_actions;
use agent_memory_core::{Caller, Engine, EngineConfig, Reply};
use agent_memory_store_memory::MemoryBackend;
use prost::Message;

const AGENT: &str = "agt_relearn";
const MINUTE: i64 = 60_000;

/// A curator that writes. What the small model wrote is put in by [`Bank::spoiled`].
struct Writer;

impl MemoryCurator for Writer {
    fn reconcile(&self, _: &str, _: &[ExistingMemoryView]) -> Result<Vec<CuratorAction>, String> {
        Ok(vec![])
    }
}

/// Quotes what is said about backups.
struct Reader;

impl MemoryCurator for Reader {
    fn writes(&self) -> bool {
        false
    }
    fn reconcile(&self, _: &str, _: &[ExistingMemoryView]) -> Result<Vec<CuratorAction>, String> {
        panic!("it writes badly");
    }
    fn read(&self, said: &[Said]) -> Result<Option<Vec<Reading>>, String> {
        let one = |s: &Said| Reading {
            keep: s.text.contains("ackups"),
            ..Default::default()
        };
        Ok(Some(said.iter().map(one).collect()))
    }
}

/// Knows what Fridays mean for Mondays, Joana for Clara and three euros for two.
struct Checker;

impl Verifier for Checker {
    fn ready(&self) -> bool {
        true
    }
    fn verify(&self, _: &[(&str, &str)]) -> Result<Vec<VerifierScores>, EmbedError> {
        panic!("two memories are related, not verified");
    }
    fn relate(&self, pairs: &[(&str, &str)]) -> Result<Option<Vec<Relation>>, EmbedError> {
        let one = |(later, earlier): &(&str, &str)| {
            let days = later.contains("Fridays") && earlier.contains("Mondays");
            let lead = later.starts_with("Joana leads") && earlier.starts_with("Clara leads");
            let price = later.contains("three euros") && earlier.contains("two euros");
            Relation {
                replaces: if days || lead { 0.95 } else { 0.0 },
                conflicts: if price { 0.95 } else { 0.0 },
                ..Default::default()
            }
        };
        Ok(Some(pairs.iter().map(one).collect()))
    }
}

struct Bank {
    backend: Arc<MemoryBackend>,
    clock: Arc<VirtualClock>,
    engine: Engine,
}

impl Bank {
    fn open(backend: Arc<MemoryBackend>, clock: Arc<VirtualClock>, curator: Arc<dyn MemoryCurator>, seed: u64) -> Bank {
        let cfg = EngineConfig {
            extract_jobs: true,
            ..Default::default()
        };
        let engine = Engine::open(cfg, backend.clone(), clock.clone(), Arc::new(SeqIds::new(seed)))
            .with_curator(curator)
            .with_verifier(Arc::new(Checker));
        Bank { backend, clock, engine }
    }

    /// A bank in which the small model wrote.
    fn spoiled() -> Bank {
        Self::spoiled_by(Some(
            "We had lunch. The backups run on Fridays now. Parking costs three euros from today!",
        ))
    }

    /// Without `heard`, the conversation is no longer stored.
    fn spoiled_by(heard: Option<&str>) -> Bank {
        let clock = Arc::new(VirtualClock::new(1_760_000_000_000));
        let b = Self::open(Arc::new(MemoryBackend::new()), clock, Arc::new(Writer), 1);
        let create = AgentCreateInput {
            agent_id: Some(AGENT.into()),
            display_name: "Relearn".into(),
            ..Default::default()
        };
        b.call::<_, AgentCreateOutput>(&Caller::admin("adm"), "AgentCreate", create, false);
        let written = [
            ("The office closes at six.", "Relocated Paloma."),
            ("Backups run on Mondays.", "Backups run on Fridays or so."),
            ("Clara leads design.", "A moment."),
            ("Parking costs two euros.", "Parking costs three euros."),
        ];
        written.iter().for_each(|(saved, _)| b.remember(saved));
        heard.iter().for_each(|text| b.capture(text));
        // As the model did up to v2.1.0-alpha.8, which also left out where it had a memory from.
        let rows = b.rows();
        let target = |text: &str| rows.iter().find(|m| m.text == text).unwrap().r#ref.clone();
        let replace = |(old, new): &(&str, &str)| CuratorAction::Supersede {
            target_ref: target(old),
            new_text: new.to_string(),
            triple: None,
            reason: String::new(),
        };
        let mut actions: Vec<CuratorAction> = written.iter().map(replace).collect();
        actions.push(CuratorAction::UpsertProcedure {
            title: "Upsert-procedure".into(),
            trigger: String::new(),
            steps: vec!["update_relationship".into()],
            about: vec![],
            supersedes_ref: None,
        });
        let store = b.engine.store(AGENT).unwrap().unwrap();
        let mut txn = store.write(WriteOpts::default()).unwrap();
        let ids: Arc<dyn IdSource> = Arc::new(SeqIds::new(9));
        apply_actions(txn.as_mut(), &actions, &ids, b.clock.now_ms(), "curator:episode".into()).unwrap();
        txn.commit().unwrap();
        b.drain();
        b
    }

    /// The same bank after the update.
    fn updated(self) -> Bank {
        Self::open(self.backend, self.clock, Arc::new(Reader), 2)
    }

    fn call<I: Message, O: Message + Default>(&self, caller: &Caller, method: &str, input: I, dry_run: bool) -> O {
        let meta = RequestMeta {
            agent: AGENT.into(),
            dry_run,
            ..Default::default()
        };
        let mut b = Vec::new();
        prost::encoding::message::encode(1, &meta, &mut b);
        prost::encoding::message::encode(2, &input, &mut b);
        let r: Reply = self.engine.handle(caller, method, &b);
        assert!(r.ok(), "{method} failed: {:?}", r.raw().error);
        O::decode(r.raw().data.unwrap_or_default().as_slice()).unwrap()
    }

    fn drain(&self) {
        self.clock.advance(MINUTE).unwrap();
        distill::distill_pending(&self.engine, &AGENT.to_string()).unwrap();
        run_pending(&self.engine, &AGENT.to_string(), true).unwrap();
        self.clock.advance(MINUTE).unwrap();
    }

    fn remember(&self, text: &str) {
        let input = RememberInput {
            text: text.into(),
            ..Default::default()
        };
        self.call::<_, RememberOutput>(&Caller::agent(AGENT, "dev"), "Remember", input, false);
        self.drain();
    }

    fn capture(&self, text: &str) {
        let messages = vec![CapturedMessage {
            role: "user".into(),
            text: text.into(),
            ..Default::default()
        }];
        let input = CaptureInput {
            events: vec![CaptureEvent {
                at: None,
                event: Some(capture_event::Event::Episode(EpisodeEvent { messages })),
            }],
            hook: None,
        };
        self.call::<_, CaptureOutput>(&Caller::agent(AGENT, "dev"), "Capture", input, false);
        self.drain();
    }

    fn maintain(&self, job: &str, dry_run: bool) -> String {
        let input = MaintainInput {
            job: job.into(),
            agent_id: Some(AGENT.into()),
            all: false,
        };
        self.call::<_, MaintainOutput>(&Caller::admin("adm"), "Maintain", input, dry_run)
            .report
    }

    fn rows(&self) -> Vec<Memory> {
        let store = self.engine.store(AGENT).unwrap().unwrap();
        let rows = store.read().unwrap().memories(&(1..100).map(MemRid).collect::<Vec<_>>());
        rows.unwrap()
    }

    /// The texts that hold now, sorted.
    fn current(&self) -> Vec<String> {
        let now = self.clock.now_ms();
        let mut texts: Vec<String> = self.rows().into_iter().filter(|m| m.valid_at(now)).map(|m| m.text).collect();
        texts.sort();
        texts
    }
}

/// What the model got right.
const RIGHT: &str = "Parking costs three euros.";
const PROCEDURE: &str = "Procedure: Upsert-procedure. Steps: 1. update_relationship";

#[test]
fn what_nobody_said_goes_and_what_it_closed_comes_back() {
    let b = Bank::spoiled();
    let spoiled = ["A moment.", "Backups run on Fridays or so.", RIGHT, PROCEDURE, "Relocated Paloma."];
    assert_eq!(b.current(), spoiled);
    let b = b.updated();
    b.remember("Joana leads design.");
    let before = b.current();

    let counts = "4 written memories closed (1 lessons), 3 opened again that they had closed, 1 conversations to read again; \
                  left alone: 1 closed ones that a conversation replaced or that were saved again, 0 written ones";
    let report = b.maintain("relearn", true);
    assert!(
        report.contains("nothing changed. It would be: ") && report.contains(counts),
        "{report}"
    );
    b.drain();
    assert_eq!(b.current(), before, "a dry run only counts");

    let report = b.maintain("relearn", false);
    assert!(report.contains(&format!("ok {counts}")), "{report}");
    b.drain();
    // Clara was closed for no reason, but somebody else leads since. A conversation ended Mondays, and is quoted now.
    let relearned = [
        "Joana leads design.",
        RIGHT,
        "The backups run on Fridays now.",
        "The office closes at six.",
    ];
    assert_eq!(b.current(), relearned);
    assert!(b.maintain("relearn", false).contains("ok nothing to do"));
    b.drain();
    assert_eq!(b.current(), relearned);

    // The way back: Clara was closed again meanwhile, so that end stays.
    let report = b.maintain("relearn-undo", true);
    assert!(report.contains("It would be: 4 opened again, 1 closed again"), "{report}");
    assert_eq!(b.current(), relearned);
    b.maintain("relearn-undo", false);
    let mut undone: Vec<&str> = before
        .iter()
        .map(String::as_str)
        .chain(["The backups run on Fridays now."])
        .collect();
    undone.sort();
    assert_eq!(b.current(), undone);
    let clara = b.rows().into_iter().find(|m| m.text == "Clara leads design.").unwrap();
    let joana = b.rows().into_iter().find(|m| m.text == "Joana leads design.").unwrap();
    assert_eq!(clara.valid_to, Some(joana.valid_from));
    assert!(b.maintain("relearn-undo", false).contains("ok 0 opened again, 0 closed again"));

    // And once more. The conversation is quoted already.
    let report = b.maintain("relearn", false);
    assert!(report.contains("1 opened again") && report.contains("0 conversations"), "{report}");
    b.drain();
    assert_eq!(b.current(), relearned);
}

#[test]
fn what_somebody_pinned_or_replaced_stays_as_it_is() {
    let b = Bank::spoiled().updated();
    let store = b.engine.store(AGENT).unwrap().unwrap();
    let row = |text: &str| b.rows().into_iter().find(|m| m.text == text).unwrap();
    let pin = MemoryChange {
        rid: row(PROCEDURE).rid,
        tags: Some(vec![PINNED_TAG.into()]),
        ..Default::default()
    };
    // Somebody set an earlier end by hand.
    let office = row("The office closes at six.");
    let end = MemoryChange {
        rid: office.rid,
        valid_to: Some(Some(office.valid_from + 1)),
        ..Default::default()
    };
    let mut txn = store.write(WriteOpts::default()).unwrap();
    txn.update_memories(&[pin, end]).unwrap();
    txn.commit().unwrap();
    let report = b.maintain("relearn", false);
    assert!(
        report.contains("ok 3 written memories closed (0 lessons), 2 opened again"),
        "{report}"
    );
    assert!(report.contains("1 written ones that are pinned"), "{report}");
    b.drain();
    assert_eq!(
        b.current(),
        ["Clara leads design.", RIGHT, PROCEDURE, "The backups run on Fridays now."]
    );
}

#[test]
fn nothing_goes_when_no_conversation_is_left_to_read() {
    let b = Bank::spoiled_by(None).updated();
    let before = b.current();
    let report = b.maintain("relearn", false);
    assert!(report.contains("nothing changed, no conversation from that time"), "{report}");
    b.drain();
    assert_eq!(b.current(), before);
}

#[test]
fn a_curator_that_writes_well_is_left_alone() {
    let b = Bank::spoiled();
    let input = MaintainInput {
        job: "relearn".into(),
        agent_id: Some(AGENT.into()),
        all: false,
    };
    let mut raw = Vec::new();
    prost::encoding::message::encode(1, &RequestMeta::default(), &mut raw);
    prost::encoding::message::encode(2, &input, &mut raw);
    let before = b.current();
    assert!(!b.engine.handle(&Caller::admin("adm"), "Maintain", &raw).ok());
    b.drain();
    assert_eq!(b.current(), before);
}
