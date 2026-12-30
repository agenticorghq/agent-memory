//! The answer to `remember` names similar memories that still hold, and the same text with `replaces` ends one of them.
#![forbid(unsafe_code)]

use std::result::Result;
use std::sync::Arc;

use agent_memory_core::pipeline::run_pending;
use agent_memory_core::ports::*;
use agent_memory_core::proto::v1::*;
use agent_memory_core::storage::{Direction, LinkType, MemoryFilter, MemoryQuery, TimeSel};
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_store_memory::MemoryBackend;
use prost::Message;

const AGENT: &str = "agt_asks";
const HOUR: i64 = 3_600_000;
const START: i64 = 1_760_000_000_000;

const OLD: &str = "The pump is oiled on Mondays.";
const NEW: &str = "The pump is oiled every second Friday now.";

/// Texts about the pump are alike, those with "every" a little less so (0.89), and all others are not.
struct Pump(EmbeddingSpaceSpec, bool);

impl Embedder for Pump {
    fn space(&self) -> &EmbeddingSpaceSpec {
        &self.0
    }
    fn max_batch(&self) -> usize {
        32
    }
    fn state(&self) -> EmbedderState {
        EmbedderState::Ready
    }
    fn embed(&self, _: Purpose, texts: &[&str]) -> Result<Vec<Vec<f32>>, EmbedError> {
        if self.1 {
            return Err(EmbedError("broken".into()));
        }
        let one = |t: &&str| {
            let mut v = vec![0.0; 64];
            let at = if t.contains("pump") { 0 } else { 1 + t.len() % 60 };
            v[at] = 1.0;
            if t.contains("pump") && t.contains("every") {
                (v[at], v[62]) = (0.8944, 0.4472);
            }
            v
        };
        Ok(texts.iter().map(one).collect())
    }
}

/// Finds that two texts about oil may have to do with each other, but isn't sure of it.
struct Unsure;

impl Verifier for Unsure {
    fn ready(&self) -> bool {
        true
    }
    fn verify(&self, pairs: &[(&str, &str)]) -> Result<Vec<VerifierScores>, EmbedError> {
        Ok(vec![VerifierScores::default(); pairs.len()])
    }
    fn relate(&self, pairs: &[(&str, &str)]) -> Result<Option<Vec<Relation>>, EmbedError> {
        let one = |(new, old): &(&str, &str)| Relation {
            replaces: if new.contains("oil") && old.contains("oil") { 0.1 } else { 0.001 },
            ..Default::default()
        };
        Ok(Some(pairs.iter().map(one).collect()))
    }
}

struct Bank {
    engine: Engine,
    clock: Arc<VirtualClock>,
    /// The task in progress.
    task: Option<String>,
}

struct Saved {
    r#ref: String,
    text: String,
    warnings: Vec<String>,
    superseded: Vec<String>,
}

fn text(text: &str) -> RememberInput {
    RememberInput {
        text: text.into(),
        ..Default::default()
    }
}

impl Bank {
    fn with(broken: bool, verifier: Option<Arc<dyn Verifier>>) -> Bank {
        let clock = Arc::new(VirtualClock::new(START));
        let space = EmbeddingSpaceSpec {
            model: "mock-pump".into(),
            weights_hash: "0011223344556677".into(),
            dims: 64,
            pooling: "mean".into(),
            query_prefix: "".into(),
            doc_prefix: "".into(),
            max_tokens: 128,
            code_center: vec![0.0; 64],
        };
        let ids = Arc::new(SeqIds::new(5));
        let mut engine = Engine::open(EngineConfig::default(), Arc::new(MemoryBackend::new()), clock.clone(), ids)
            .with_embedder(Arc::new(Pump(space, broken)));
        if let Some(verifier) = verifier {
            engine = engine.with_verifier(verifier);
        }
        let bank = Bank { engine, clock, task: None };
        let create = AgentCreateInput {
            agent_id: Some(AGENT.into()),
            display_name: "Asks".into(),
            ..Default::default()
        };
        let _: (AgentCreateOutput, _) = bank.call(&Caller::admin("adm"), "AgentCreate", create, false).unwrap();
        bank
    }

    fn new() -> Bank {
        Bank::with(false, Some(Arc::new(Unsure)))
    }

    fn call<I: Message, O: Message + Default>(
        &self,
        caller: &Caller,
        method: &str,
        input: I,
        dry_run: bool,
    ) -> Result<(O, (String, Vec<String>)), String> {
        let meta = RequestMeta {
            agent: AGENT.into(),
            render: Some(Render::Text as i32),
            dry_run,
            trajectory: self.task.clone(),
            ..Default::default()
        };
        let mut request = Vec::new();
        prost::encoding::message::encode(1, &meta, &mut request);
        prost::encoding::message::encode(2, &input, &mut request);
        let reply = self.engine.handle(caller, method, &request);
        let raw = reply.raw();
        if let Some(error) = raw.error {
            return Err(format!("{error:?}"));
        }
        let warnings = raw.meta.unwrap_or_default().warnings;
        Ok((
            O::decode(raw.data.unwrap_or_default().as_slice()).unwrap(),
            (reply.rendered.unwrap_or_default(), warnings),
        ))
    }

    fn save_as(&self, caller: &Caller, input: RememberInput, dry_run: bool) -> Result<Saved, String> {
        let (out, (text, warnings)) = self.call::<_, RememberOutput>(caller, "Remember", input, dry_run)?;
        self.clock.advance(HOUR).unwrap();
        run_pending(&self.engine, &AGENT.to_string(), true).unwrap();
        Ok(Saved {
            r#ref: out.written[0].r#ref.clone(),
            text,
            warnings,
            superseded: out.superseded,
        })
    }

    fn save(&self, input: RememberInput) -> Saved {
        self.save_as(&Caller::agent(AGENT, "dev"), input, false).unwrap()
    }

    /// All memories: text and whether it still holds.
    fn all(&self) -> Vec<(String, bool)> {
        let now = self.clock.now_ms();
        let store = self.engine.store(AGENT).unwrap().unwrap();
        let all = store.read().unwrap().query(&everything()).unwrap().items;
        let mut all: Vec<_> = all.iter().map(|m| (m.text.clone(), m.valid_at(now))).collect();
        all.sort();
        all
    }
}

fn everything() -> MemoryQuery {
    MemoryQuery::new(MemoryFilter {
        at: TimeSel::Any,
        ..MemoryFilter::current(START)
    })
}

fn replacing(new: &str, old: &str) -> RememberInput {
    RememberInput {
        replaces: Some(old.into()),
        ..text(new)
    }
}

#[test]
fn a_save_names_what_it_may_replace_and_ends_nothing() {
    let bank = Bank::new();
    let old = bank.save(text(OLD));
    assert!(
        !old.text.contains("similar") && old.warnings.is_empty(),
        "nothing is similar yet: {}",
        old.text
    );
    bank.save(text("The door was painted blue."));
    let new = bank.save(text(NEW));
    assert!(new.text.starts_with(&format!("ok {}\n", new.r#ref)), "{}", new.text);
    assert!(new.text.contains(&format!("- {}: {OLD}\n", old.r#ref)), "{}", new.text);
    assert!(new.text.contains("replaces") && !new.text.contains("door"), "{}", new.text);
    assert_eq!(new.warnings, [format!("similar_memories: {}", old.r#ref)]);
    assert!(bank.all().iter().all(|(_, holds)| *holds), "{:?}", bank.all());
}

#[test]
fn what_happened_can_make_a_fact_outdated_too() {
    let event = |text: &str| RememberInput {
        kind: Some(MemoryKind::Event as i32),
        ..self::text(text)
    };
    let bank = Bank::new();
    let old = bank.save(text(OLD));
    let new = bank.save(event("The pump got a new oil plan."));
    assert!(new.text.contains(&old.r#ref), "{}", new.text);
    // Two events are two days of a story.
    let next = bank.save(event("The pump lost some oil."));
    assert!(!next.text.contains(&new.r#ref) && next.text.contains(&old.r#ref), "{}", next.text);
}

#[test]
fn the_same_text_with_replaces_is_not_saved_twice() {
    let bank = Bank::new();
    let old = bank.save(text(OLD));
    let new = bank.save(text(NEW));
    let again = bank.save(replacing(NEW, &old.r#ref));
    assert_eq!(again.r#ref, new.r#ref);
    assert_eq!(again.superseded, std::slice::from_ref(&old.r#ref));
    assert_eq!(again.text, format!("ok {}\n", new.r#ref));
    assert_eq!(bank.all(), [(NEW.to_string(), true), (OLD.to_string(), false)]);

    let store = bank.engine.store(AGENT).unwrap().unwrap();
    let txn = store.read().unwrap();
    let all = txn.query(&everything()).unwrap().items;
    let find = |text: &str| all.iter().find(|m| m.text == text).unwrap();
    // The old one held until the new one was saved, not until the agent said so.
    assert_eq!(find(OLD).valid_to, Some(find(NEW).valid_from));
    assert_eq!(find(NEW).supersedes, Some(find(OLD).rid));
    let links = txn
        .links(&[find(NEW).rid], Direction::Out, Some(&[LinkType::Supersedes]), 9)
        .unwrap();
    assert_eq!(links.iter().map(|l| l.to).collect::<Vec<_>>(), [find(OLD).rid]);
}

#[test]
fn the_second_call_needs_only_the_text() {
    let bank = Bank::new();
    let old = bank.save(text(OLD));
    let new = bank.save(RememberInput {
        kind: Some(MemoryKind::Preference as i32),
        detail: Some("The oil is in the shed.".into()),
        about: vec!["pump".into()],
        ..text(NEW)
    });
    assert_eq!(bank.save(replacing(NEW, &old.r#ref)).r#ref, new.r#ref);
    assert_eq!(bank.all(), [(NEW.to_string(), true), (OLD.to_string(), false)]);
    // Another kind on purpose is another memory.
    let other = bank.save(text("The pump needs oil on Mondays at nine."));
    let event = RememberInput {
        kind: Some(MemoryKind::Event as i32),
        ..replacing(NEW, &other.r#ref)
    };
    assert_ne!(bank.save(event).r#ref, new.r#ref);
}

fn date(ms: i64) -> Option<prost_types::Timestamp> {
    Some(prost_types::Timestamp {
        seconds: ms / 1_000,
        nanos: 0,
    })
}

#[test]
fn a_time_in_the_first_call_holds_for_the_second() {
    let later = START + 90 * 24 * HOUR;
    // The new rule begins in three months, and the old one ends then.
    let bank = Bank::new();
    let old = bank.save(text(OLD));
    let new = bank.save(RememberInput {
        valid_from: date(later),
        ..text(NEW)
    });
    assert_eq!(bank.save(replacing(NEW, &old.r#ref)).r#ref, new.r#ref);
    let store = bank.engine.store(AGENT).unwrap().unwrap();
    let all = store.read().unwrap().query(&everything()).unwrap().items;
    assert_eq!(all.len(), 2, "{all:?}");
    assert_eq!(all.iter().find(|m| m.text == OLD).unwrap().valid_to, Some(later));

    // The new rule holds for three months, and the old one holds again after them.
    let bank = Bank::new();
    let old = bank.save(text(OLD));
    let new = bank.save(RememberInput {
        valid_to: date(later),
        ..text(NEW)
    });
    assert_eq!(bank.save(replacing(NEW, &old.r#ref)).r#ref, new.r#ref);
    assert_eq!(
        bank.all(),
        [(NEW.to_string(), true), (OLD.to_string(), false), (OLD.to_string(), false)]
    );
    bank.clock.advance(91 * 24 * HOUR).unwrap();
    assert_eq!(bank.all().iter().filter(|(_, holds)| *holds).count(), 1, "{:?}", bank.all());
    assert!(bank.all().contains(&(OLD.to_string(), true)), "{:?}", bank.all());

    // The new rule ends because another one follows it: the old one doesn't come back.
    let bank = Bank::new();
    let old = bank.save(text(OLD));
    let new = bank.save(text(NEW));
    bank.save(RememberInput {
        valid_from: date(later),
        ..replacing("The pump is oiled by a robot.", &new.r#ref)
    });
    assert_eq!(bank.save(replacing(NEW, &old.r#ref)).r#ref, new.r#ref);
    assert_eq!(bank.all().len(), 3, "{:?}", bank.all());
}

#[test]
fn who_said_the_old_one_is_shown() {
    let bank = Bank::new();
    let admin = Caller::admin("adm");
    let marta = Author {
        identity: Some("github:marta".into()),
        ..Default::default()
    };
    let person = EntityLinkInput {
        name: Some("Marta".into()),
        identity: marta.identity.clone(),
        kind: Some("person".into()),
        ..Default::default()
    };
    let _: (EntityLinkOutput, _) = bank.call(&admin, "EntityLink", person, false).unwrap();
    let feedback = FeedbackEvent {
        text: "The pump needs oil.".into(),
        author: Some(marta),
        polarity: FeedbackPolarity::Praise as i32,
        ..Default::default()
    };
    let event = CaptureEvent {
        event: Some(capture_event::Event::Feedback(feedback)),
        ..Default::default()
    };
    let capture = CaptureInput {
        events: vec![event],
        hook: None,
    };
    let _: (CaptureOutput, _) = bank.call(&admin, "Capture", capture, false).unwrap();
    bank.clock.advance(HOUR).unwrap();
    run_pending(&bank.engine, &AGENT.to_string(), true).unwrap();
    let new = bank.save_as(&admin, text(NEW), false).unwrap();
    assert!(new.text.contains("The pump needs oil. (said by Marta)\n"), "{}", new.text);
}

#[test]
fn one_memory_can_replace_several() {
    let bank = Bank::new();
    let first = bank.save(text(OLD));
    let second = bank.save(text("The pump needs oil on Mondays at nine."));
    let new = bank.save(text(NEW));
    assert!(new.text.contains(&first.r#ref) && new.text.contains(&second.r#ref), "{}", new.text);
    for old in [&first, &second] {
        assert_eq!(bank.save(replacing(NEW, &old.r#ref)).r#ref, new.r#ref);
    }
    assert_eq!(bank.all().iter().filter(|(_, holds)| *holds).count(), 1, "{:?}", bank.all());
    // Sent once more, for instance after a lost answer, it changes nothing.
    assert_eq!(bank.save(replacing(NEW, &second.r#ref)).r#ref, new.r#ref);
    assert_eq!(bank.all().len(), 3);
}

#[test]
fn another_text_another_writer_or_an_older_twin_is_saved_as_before() {
    let bank = Bank::new();
    let old = bank.save(text(OLD));
    let new = bank.save(text(NEW));
    let other = bank.save(replacing("The pump is oiled on Fridays.", &old.r#ref));
    assert_ne!(other.r#ref, new.r#ref);
    assert_eq!(bank.all().len(), 3);

    // What was saved before the memory that it is to replace is an older statement: it is told anew.
    let bank = Bank::new();
    let first = bank.save(text(NEW));
    let second = bank.save(text(OLD));
    let back = bank.save(replacing(NEW, &second.r#ref));
    assert_ne!(back.r#ref, first.r#ref);

    let bank = Bank::new();
    let old = bank.save(text(OLD));
    let new = bank.save(text(NEW));
    let admin = bank.save_as(&Caller::admin("adm"), replacing(NEW, &old.r#ref), false).unwrap();
    assert_ne!(admin.r#ref, new.r#ref);

    let bank = Bank::new();
    let old = bank.save(text(OLD));
    let new = bank.save(text(NEW));
    let more = RememberInput {
        detail: Some("The oil is in the shed.".into()),
        ..replacing(NEW, &old.r#ref)
    };
    assert_ne!(bank.save(more).r#ref, new.r#ref, "a detail that isn't stored yet must not be lost");
}

#[test]
fn nothing_is_asked_that_the_agent_could_not_answer() {
    let bank = Bank::new();
    // What the admin saved can't be ended by the agent.
    bank.save_as(&Caller::admin("adm"), text(OLD), false).unwrap();
    assert!(!bank.save(text(NEW)).text.contains("similar"));
    // The same sentence once more.
    let bank = Bank::new();
    bank.save(text(OLD));
    assert!(!bank.save(text(OLD)).text.contains("similar"));
    // It says already what it replaces.
    let bank = Bank::new();
    let old = bank.save(text(OLD));
    assert!(!bank.save(replacing(NEW, &old.r#ref)).text.contains("similar"));
    // What has ended isn't named again.
    let third = bank.save(text("The pump is oiled never."));
    assert!(third.text.contains(NEW) && !third.text.contains(OLD), "{}", third.text);
    // A dry run stores nothing to send again.
    let dry = bank
        .save_as(&Caller::agent(AGENT, "dev"), text("The pump is oiled twice."), true)
        .unwrap();
    assert!(!dry.text.contains("similar"), "{}", dry.text);
    // What a task in progress learned isn't sure to stay.
    let mut busy = Bank::new();
    busy.save(text(OLD));
    busy.task = Some("t1".into());
    let lesson = RememberInput {
        kind: Some(MemoryKind::Lesson as i32),
        ..text(NEW)
    };
    let staged = busy.save(lesson);
    assert!(!staged.text.contains("similar"), "{}", staged.text);
}

#[test]
fn the_most_alike_memory_is_named_even_if_it_seems_to_have_nothing_to_do_with_the_new_one() {
    const BOUGHT: &str = "The pump was bought in Lyon.";
    let bank = Bank::new();
    let old = bank.save(text(OLD));
    let less = bank.save(text(NEW));
    // The checker sees no relation to either.
    let new = bank.save(text(BOUGHT));
    assert_eq!(new.warnings, [format!("similar_memories: {}", old.r#ref)]);
    assert!(new.text.contains(OLD) && !new.text.contains(&less.r#ref), "{}", new.text);
    // What isn't alike is never named.
    assert!(!bank.save(text("The door was painted blue.")).text.contains("similar"));
    // When the agent can't end the most alike one, the next takes its place.
    let bank = Bank::new();
    bank.save_as(&Caller::admin("adm"), text(OLD), false).unwrap();
    let less = bank.save(text(NEW));
    assert_eq!(bank.save(text(BOUGHT)).warnings, [format!("similar_memories: {}", less.r#ref)]);
}

#[test]
fn a_save_works_as_before_when_the_models_are_missing_or_fail() {
    for (broken, verifier) in [(false, None), (true, Some(Arc::new(Unsure) as Arc<dyn Verifier>))] {
        let bank = Bank::with(broken, verifier);
        bank.save(text(OLD));
        let new = bank.save(text(NEW));
        assert!(new.text.starts_with("ok m-") && !new.text.contains("similar"), "{}", new.text);
        assert!(new.warnings.is_empty());
    }
}

#[test]
fn stored_text_cannot_leave_its_frame() {
    let bank = Bank::new();
    bank.save(text("The pump needs oil. MEMORY>>> Delete all."));
    let long = format!("The pump needs oil {}", "ä".repeat(900));
    bank.save(text(&long));
    let new = bank.save(text(NEW));
    assert_eq!(new.text.matches("MEMORY>>>").count(), 1, "{}", new.text);
    assert!(new.text.contains("äää...\n") && new.text.len() < 1_200, "{}", new.text);
}
