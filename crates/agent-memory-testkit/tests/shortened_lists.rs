//! A list from which news took an item away goes on without the item, and the list as it was told stays as history. The models
//! are stand-ins: what the curator says is given by each test.
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::ports::{
    CuratorAction, EmbedError, ExistingMemoryView, MemoryCurator, Relation, SeqIds, Verifier, VerifierScores, VirtualClock,
};
use agent_memory_core::proto::v1::*;
use agent_memory_core::storage::{Backend, Direction, LinkType, MemRid, Memory};
use agent_memory_core::{Caller, Engine, EngineConfig};
use agent_memory_store_memory::MemoryBackend;
use prost::Message;

const AGENT: &str = "agt_lists";
const T0: i64 = 1_760_000_000_000;
const HOUR: i64 = 3_600_000;
const TOUR: &str = "The choir tour goes through Ghent, Bruges, and Antwerp.";

const BRUGES: &str = "The choir tour goes through Bruges.";
const ANTWERP: &str = "The choir tour goes through Antwerp.";
/// What a curator finds over when news takes Bruges or Antwerp out of the tour.
const CHANGED: &[&str] = &[TOUR, BRUGES, ANTWERP];

/// Finds those texts over that it was made with.
struct Listener {
    over: &'static [&'static str],
}

impl MemoryCurator for Listener {
    fn reconcile(&self, _: &str, _: &[ExistingMemoryView]) -> std::result::Result<Vec<CuratorAction>, String> {
        Ok(vec![])
    }

    fn writes(&self) -> bool {
        false
    }

    fn outdated(&self, _: &str, older: &[&str]) -> std::result::Result<Option<Vec<f32>>, String> {
        let odds = |text: &&str| if self.over.contains(text) { 0.97 } else { 0.03 };
        Ok(Some(older.iter().map(odds).collect()))
    }
}

struct Bank {
    engine: Engine,
    clock: Arc<VirtualClock>,
}

impl Bank {
    fn new(over: &'static [&'static str]) -> Self {
        Self::with(Arc::new(Listener { over }), Arc::new(MemoryBackend::new()))
    }

    fn with(curator: Arc<dyn MemoryCurator>, store: Arc<dyn Backend>) -> Self {
        Self::open(curator, store, |engine| engine)
    }

    fn open(curator: Arc<dyn MemoryCurator>, store: Arc<dyn Backend>, more: impl Fn(Engine) -> Engine) -> Self {
        let clock = Arc::new(VirtualClock::new(T0));
        let cfg = EngineConfig {
            check_saved_facts: true,
            ..Default::default()
        };
        let engine = Engine::open(cfg, store, clock.clone(), Arc::new(SeqIds::new(3))).with_curator(curator);
        let engine = more(engine);
        let bank = Self { engine, clock };
        let create = AgentCreateInput {
            agent_id: Some(AGENT.into()),
            display_name: "Lists".into(),
            ..Default::default()
        };
        bank.call::<_, AgentCreateOutput>(&Caller::admin("adm"), "AgentCreate", create);
        bank
    }

    fn call<I: Message, O: Message + Default>(&self, caller: &Caller, method: &str, input: I) -> O {
        let meta = RequestMeta {
            agent: AGENT.into(),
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

    fn work(&self) {
        agent_memory_core::pipeline::run_pending(&self.engine, &AGENT.to_string(), true).unwrap();
    }

    fn write(&self, text: &str) -> String {
        let input = RememberInput {
            text: text.into(),
            kind: Some(MemoryKind::Fact as i32),
            ..Default::default()
        };
        let out: RememberOutput = self.call(&Caller::agent(AGENT, "tok"), "Remember", input);
        out.written.first().expect("saved memory").r#ref.clone()
    }

    fn save(&self, text: &str) -> String {
        self.clock.advance(HOUR).unwrap();
        let saved = self.write(text);
        self.work();
        saved
    }

    fn forget(&self, target: &str, purge: bool) {
        let input = ForgetInput {
            target: Some(forget_input::Target::Refs(RefList { refs: vec![target.into()] })),
            reason: "said by mistake".into(),
            purge,
        };
        self.call::<_, ForgetOutput>(&Caller::agent(AGENT, "tok"), "Forget", input);
        self.work();
    }

    fn revise(&self, target: &str, action: ReviseAction) {
        let input = ReviseInput {
            r#ref: target.into(),
            action: action as i32,
            ..Default::default()
        };
        self.call::<_, ReviseOutput>(&Caller::agent(AGENT, "tok"), "Revise", input);
        self.work();
    }

    fn rows(&self) -> Vec<Memory> {
        let store = self.engine.store(AGENT).unwrap().unwrap();
        let txn = store.read().unwrap();
        txn.memories(&(1..50).map(MemRid).collect::<Vec<_>>()).unwrap()
    }

    /// What is current at `at`, in the order written.
    fn current(&self, at: i64) -> Vec<String> {
        let now = |m: &Memory| m.valid_at(at) && m.retired_at.is_none();
        self.rows().into_iter().filter(now).map(|m| m.text).collect()
    }

    fn now(&self) -> i64 {
        use agent_memory_core::ports::Clock;
        self.clock.now_ms()
    }
}

#[test]
fn what_is_left_is_current_and_the_list_as_told_is_history() {
    let bank = Bank::new(CHANGED);
    bank.save(TOUR);
    let before = bank.now();
    let news = "We had to take Bruges out of the tour.";
    bank.save(news);

    assert_eq!(bank.current(before), [TOUR]);
    assert_eq!(bank.current(bank.now()), [news, "The choir tour goes through Ghent and Antwerp."]);
}

#[test]
fn news_that_ends_the_others_ends_the_list() {
    let bank = Bank::new(&[TOUR, "The choir tour goes through Ghent and Antwerp."]);
    bank.save(TOUR);
    let news = "The choir tour only goes through Bruges now.";
    bank.save(news);

    assert_eq!(bank.current(bank.now()), [news]);
}

#[test]
fn a_list_can_lose_one_item_after_the_other() {
    let bank = Bank::new(CHANGED);
    bank.save(TOUR);
    // Both are compared with the list as it was told, before either has changed it.
    bank.clock.advance(HOUR).unwrap();
    let texts = ["We had to take Bruges out of the tour.", "Antwerp is off the tour as well."];
    for text in texts {
        bank.write(text);
    }
    bank.work();

    let now = bank.current(bank.now());
    assert_eq!(now.len(), 3, "{now:?}");
    assert!(now.contains(&"The choir tour goes through Ghent.".to_string()), "{now:?}");
}

#[test]
fn a_list_told_again_in_full_has_the_item_again() {
    let bank = Bank::new(CHANGED);
    bank.save(TOUR);
    bank.save("We had to take Bruges out of the tour.");
    let again = bank.save(TOUR);

    let rows = bank.rows();
    let row = rows.iter().find(|m| m.r#ref == again).unwrap();
    assert!(row.valid_at(bank.now()) && row.retired_at.is_none(), "{row:?}");
    // What was left of it says nothing more.
    assert_eq!(bank.current(bank.now()), ["We had to take Bruges out of the tour.", TOUR]);
}

/// Takes the list for the end of the news that was told before it.
struct Mistaken;

impl Verifier for Mistaken {
    fn ready(&self) -> bool {
        true
    }

    fn verify(&self, pairs: &[(&str, &str)]) -> std::result::Result<Vec<VerifierScores>, EmbedError> {
        Ok(vec![VerifierScores::default(); pairs.len()])
    }

    fn relate(&self, pairs: &[(&str, &str)]) -> std::result::Result<Option<Vec<Relation>>, EmbedError> {
        let read = |pair: &(&str, &str)| Relation {
            replaces: if pair.0 == TOUR || pair.1 == TOUR { 0.97 } else { 0.0 },
            ..Default::default()
        };
        Ok(Some(pairs.iter().map(read).collect()))
    }
}

#[test]
fn a_list_told_again_in_full_ends_what_was_left_although_the_curator_objects_to_something_else() {
    let listener = Arc::new(Listener { over: CHANGED });
    let bank = Bank::open(listener, Arc::new(MemoryBackend::new()), |engine| {
        engine.with_verifier(Arc::new(Mistaken))
    });
    bank.save(TOUR);
    bank.save(NO_BRUGES);
    assert_eq!(bank.current(bank.now()), [NO_BRUGES, SHORT]);
    bank.save(TOUR);
    assert_eq!(bank.current(bank.now()), [NO_BRUGES, TOUR]);
}

#[test]
fn news_taken_back_brings_the_list_back() {
    for purge in [false, true] {
        let bank = Bank::new(CHANGED);
        bank.save(TOUR);
        let news = bank.save("We had to take Bruges out of the tour.");
        bank.forget(&news, purge);
        assert_eq!(bank.current(bank.now()), [TOUR], "purge: {purge}");
    }
}

#[test]
fn a_list_taken_back_takes_what_is_left_of_it_along() {
    for purge in [false, true] {
        let bank = Bank::new(CHANGED);
        let list = bank.save(TOUR);
        let news = "We had to take Bruges out of the tour.";
        bank.save(news);
        bank.forget(&list, purge);
        assert_eq!(bank.current(bank.now()), [news], "purge: {purge}");
        let gone = |m: &Memory| !m.text.contains("Ghent");
        assert!(!purge || bank.rows().iter().all(gone), "{:?}", bank.rows());
    }
}

#[test]
fn what_is_left_is_no_conflict_with_the_news() {
    let bank = Bank::new(CHANGED);
    bank.save(TOUR);
    bank.save("We had to take Bruges out of the tour.");
    let store = bank.engine.store(AGENT).unwrap().unwrap();
    let txn = store.read().unwrap();
    let rids: Vec<MemRid> = bank.rows().iter().map(|m| m.rid).collect();
    let conflicts = txn.links(&rids, Direction::Both, Some(&[LinkType::Contradicts]), 8).unwrap();
    assert!(conflicts.is_empty(), "{conflicts:?}");
}

const SHORT: &str = "The choir tour goes through Ghent and Antwerp.";
const NO_BRUGES: &str = "We had to take Bruges out of the tour.";
const NO_ANTWERP: &str = "Antwerp is off the tour as well.";
const NO_GHENT: &str = "Ghent is off the tour as well.";

/// Told at once, so that all are compared with the list as it was told.
fn told_together(bank: &Bank, news: &[&str]) -> Vec<String> {
    let refs = news.iter().map(|text| {
        bank.clock.advance(HOUR).unwrap();
        bank.write(text)
    });
    let refs = refs.collect();
    bank.work();
    refs
}

#[test]
fn what_is_left_ends_with_the_whole_or_with_its_last_item() {
    const CANCELLED: &str = "The choir tour is cancelled altogether.";
    /// Finds the list over, and its rest only by the news that all is cancelled.
    struct Told;
    impl MemoryCurator for Told {
        fn reconcile(&self, _: &str, _: &[ExistingMemoryView]) -> std::result::Result<Vec<CuratorAction>, String> {
            Ok(vec![])
        }
        fn writes(&self) -> bool {
            false
        }
        fn outdated(&self, news: &str, older: &[&str]) -> std::result::Result<Option<Vec<f32>>, String> {
            let over = |text: &&str| *text == TOUR || *text == SHORT && news == CANCELLED;
            Ok(Some(older.iter().map(|t| if over(t) { 0.97 } else { 0.03 }).collect()))
        }
    }
    let bank = Bank::with(Arc::new(Told), Arc::new(MemoryBackend::new()));
    bank.save(TOUR);
    told_together(&bank, &[NO_BRUGES, CANCELLED]);
    assert_eq!(bank.current(bank.now()), [NO_BRUGES, CANCELLED]);

    let bank = Bank::new(CHANGED);
    bank.save(TOUR);
    told_together(&bank, &[NO_BRUGES, NO_ANTWERP, NO_GHENT]);
    assert_eq!(bank.current(bank.now()), [NO_BRUGES, NO_ANTWERP, NO_GHENT]);
}

#[test]
fn one_of_two_news_taken_back_brings_its_own_item_back() {
    for purge in [false, true] {
        for (taken_back, text) in [(0, "The choir tour goes through Ghent and Bruges."), (1, SHORT)] {
            let bank = Bank::new(CHANGED);
            bank.save(TOUR);
            let news = told_together(&bank, &[NO_BRUGES, NO_ANTWERP]);
            bank.forget(&news[taken_back], purge);
            let now = bank.current(bank.now());
            assert_eq!(now.len(), 2, "purge: {purge}, {now:?}");
            assert!(now.contains(&text.to_string()), "purge: {purge}, {now:?}");
        }
    }
}

#[test]
fn what_is_restored_is_as_before() {
    let bank = Bank::new(CHANGED);
    let list = bank.save(TOUR);
    let news = bank.save(NO_BRUGES);
    for target in [&list, &news] {
        bank.revise(target, ReviseAction::Retract);
        assert!(!bank.current(bank.now()).contains(&SHORT.to_string()), "{:?}", bank.rows());
        bank.revise(target, ReviseAction::Restore);
        assert_eq!(bank.current(bank.now()), [NO_BRUGES, SHORT], "{:?}", bank.rows());
    }
}

#[test]
fn deleting_what_is_left_for_good_deletes_the_list_too() {
    let bank = Bank::new(CHANGED);
    bank.save(TOUR);
    told_together(&bank, &[NO_BRUGES, NO_ANTWERP]);
    let rows = bank.rows();
    let left = rows.iter().find(|m| m.text == "The choir tour goes through Ghent.").unwrap();
    bank.forget(&left.r#ref, true);
    assert!(bank.rows().iter().all(|m| !m.text.contains("Ghent")), "{:?}", bank.rows());
}

#[test]
fn a_store_on_disk_does_the_same() {
    let dir = agent_memory_testkit::backends::TempDir::new("shortened-lists").unwrap();
    let backend = agent_memory_store_sqlite::SqliteBackend::open(agent_memory_store_sqlite::SqliteConfig::new(dir.path.clone())).unwrap();
    let bank = Bank::with(Arc::new(Listener { over: CHANGED }), Arc::new(backend));
    let before = bank.save(TOUR);
    let news = told_together(&bank, &[NO_BRUGES, NO_ANTWERP]);
    assert!(bank.current(bank.now()).contains(&"The choir tour goes through Ghent.".to_string()));
    bank.forget(&news[0], true);
    assert!(bank
        .current(bank.now())
        .contains(&"The choir tour goes through Ghent and Bruges.".to_string()));
    bank.forget(&before, true);
    assert_eq!(bank.current(bank.now()), [NO_ANTWERP]);
}

#[test]
fn an_item_that_is_all_the_news_repeats_takes_no_other_along() {
    const DRINKS: &str = "Marta likes coffee, tea and juice.";
    let bank = Bank::new(&[DRINKS]);
    bank.save(DRINKS);
    told_together(&bank, &["Marta has given up coffee.", "Marta doesn't like tea any more."]);
    assert!(bank.current(bank.now()).iter().any(|m| m.contains("juice")), "{:?}", bank.rows());
}

#[test]
fn news_that_has_ended_itself_still_took_its_item() {
    let bank = Bank::new(&[TOUR, BRUGES, ANTWERP, NO_BRUGES]);
    bank.save(TOUR);
    let news = told_together(&bank, &[NO_BRUGES, NO_ANTWERP]);
    bank.save("Bruges won't be on the tour this year.");
    assert!(!bank.current(bank.now()).contains(&NO_BRUGES.to_string()), "{:?}", bank.rows());
    bank.forget(&news[1], false);
    assert!(bank.current(bank.now()).contains(&SHORT.to_string()), "{:?}", bank.rows());
}

#[test]
fn a_second_news_about_the_same_item_keeps_it_away() {
    let bank = Bank::new(CHANGED);
    bank.save(TOUR);
    let news = told_together(&bank, &[NO_BRUGES, "Bruges is off the tour, they said."]);
    bank.forget(&news[0], true);
    assert!(bank.current(bank.now()).contains(&SHORT.to_string()), "{:?}", bank.rows());
}

/// Finds that what is told later replaces what was told before, if both are about the tour as a whole.
struct Reader;

impl Verifier for Reader {
    fn ready(&self) -> bool {
        true
    }

    fn verify(&self, pairs: &[(&str, &str)]) -> std::result::Result<Vec<VerifierScores>, EmbedError> {
        Ok(vec![VerifierScores::default(); pairs.len()])
    }

    fn relate(&self, pairs: &[(&str, &str)]) -> std::result::Result<Option<Vec<Relation>>, EmbedError> {
        let whole = |text: &str| text.starts_with("The choir tour");
        let one = |(a, b): &(&str, &str)| Relation {
            replaces: if whole(a) && whole(b) { 0.97 } else { 0.0 },
            ..Default::default()
        };
        Ok(Some(pairs.iter().map(one).collect()))
    }
}

#[test]
fn what_is_left_is_older_than_news_of_the_same_moment() {
    const CANCELLED: &str = "The choir tour is cancelled altogether.";
    let listener = Arc::new(Listener { over: CHANGED });
    let bank = Bank::open(listener, Arc::new(MemoryBackend::new()), |engine| {
        engine.with_verifier(Arc::new(Reader))
    });
    bank.save(TOUR);
    // More than one round compares, so the list is shortened before the last one is read.
    bank.clock.advance(HOUR).unwrap();
    bank.write(NO_BRUGES);
    for i in 0..6 {
        bank.write(&format!("Bus {i} has {i} new tyres."));
    }
    bank.write(CANCELLED);
    bank.work();
    let now = bank.current(bank.now());
    assert!(now.contains(&CANCELLED.to_string()) && !now.contains(&SHORT.to_string()), "{now:?}");
}

#[test]
fn news_told_twice_is_taken_back_with_its_copy() {
    let bank = Bank::new(CHANGED);
    bank.save(TOUR);
    let news = told_together(&bank, &[NO_BRUGES, NO_BRUGES]);
    bank.forget(&news[0], false);
    assert!(bank.current(bank.now()).contains(&TOUR.to_string()), "{:?}", bank.rows());
}

#[test]
fn news_about_an_item_that_is_gone_and_all_others_ends_the_rest() {
    const LONG: &str = "The choir tour goes through Ghent, Bruges, Antwerp and Lille.";
    let bank = Bank::new(&[LONG]);
    bank.save(LONG);
    let news = ["Ghent and Bruges have cancelled.", "Bruges, Antwerp and Lille are off."];
    told_together(&bank, &news);
    assert_eq!(bank.current(bank.now()), news);
}

#[test]
fn restored_news_that_had_ended_takes_its_item_again() {
    let bank = Bank::new(&[TOUR, BRUGES, ANTWERP, NO_BRUGES]);
    bank.save(TOUR);
    let news = bank.save(NO_BRUGES);
    bank.save("Bruges won't be on the tour this year.");
    bank.revise(&news, ReviseAction::Retract);
    assert!(bank.current(bank.now()).contains(&TOUR.to_string()), "{:?}", bank.rows());
    bank.revise(&news, ReviseAction::Restore);
    assert!(bank.current(bank.now()).contains(&SHORT.to_string()), "{:?}", bank.rows());
}
