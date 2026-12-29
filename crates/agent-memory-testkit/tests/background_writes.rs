//! A bank in which agents save what they learn, with the real models: the server must add no memory that nobody said.
//! What it closed is printed.
//!
//! `AGENT_MEMORY_MODEL_DIR=.. AGENT_MEMORY_VERIFIER_DIR=.. AGENT_MEMORY_CURATOR_DIR=.. [WAY=saved|curated|reconcile]
//! cargo test --release -p agent-memory-testkit --test background_writes -- --ignored --nocapture`
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::ports::{Clock, SeqIds, VirtualClock};
use agent_memory_core::proto::v1::*;
use agent_memory_core::storage::{MemRid, Memory};
use agent_memory_core::{Caller, Engine, EngineConfig, Reply};
use agent_memory_store_memory::MemoryBackend;
use prost::Message;

const AGENT: &str = "agt_worker";

/// What agents save at work: `l` lessons, `f` facts, `p` preferences.
const SAVED: &str = "\
l Run the database migration before restarting the api, or the first requests fail with a missing column.
l The staging deploy hangs when the cache volume is full; clear it first.
l Never trust the exit code of the export script: read its last log line.
l When a review comes back twice with the same finding, ask the reviewer for an example instead of guessing.
l Rebase on main before asking for a review; stale branches cost Priya an hour last week.
l The PDF renderer drops footnotes unless fonts are embedded.
l Check the budget page before starting a long job.
l Long messages to Tomas get no answer. Send three lines and a link.
l Tests that touch the clock must use the fake one.
l A 403 from the billing api usually means the token expired, not that access is missing.
l Restart the queue worker after changing its config, it reads the file only once.
l Write the decision down in the project doc the same day.
l Before deleting a branch, check that nobody opened a pull request from it.
l The nightly backup locks the orders table from 2:00 to 2:20.
l Ask for the invoice number first, customers rarely send it.
l Do not run two imports at once: the second overwrites the first.
l Al desplegar en producción, avisa primero a Lucía por el canal de guardia.
l Antes de fechar o mês, confira as notas canceladas.
f Priya owns the billing service.
f The staging database runs on port 5433.
f The March invoice for Pinecrest was paid on April 2.
f Tomas works from Lisbon on Fridays.
f The orders service moved to the new cluster.
f Clara leads the design team.
f The api rate limit is 600 requests per minute.
f The office in Porto closes at six.
p Vitor wants short status updates without tables.
p Priya prefers pull requests under 300 lines.
p Clara likes mockups in dark mode.
p Tomas wants to be asked before a dependency is added.
l Run the migration before the api restart, otherwise a column is missing.
l Clear the cache volume before a staging deploy.
f The staging database now runs on port 5440.
f Tomas moved to Madrid.
l Rebase before you ask for a review.
l Check the budget page before any long job.";

fn call<I: Message, O: Message + Default>(engine: &Engine, caller: &Caller, method: &str, input: I) -> O {
    let meta = RequestMeta {
        agent: AGENT.into(),
        ..Default::default()
    };
    let mut b = Vec::new();
    prost::encoding::message::encode(1, &meta, &mut b);
    prost::encoding::message::encode(2, &input, &mut b);
    let r: Reply = engine.handle(caller, method, &b);
    assert!(r.ok(), "{method} failed: {:?}", r.raw().error);
    O::decode(r.raw().data.unwrap_or_default().as_slice()).unwrap()
}

#[test]
#[ignore = "requires AGENT_MEMORY_MODEL_DIR, AGENT_MEMORY_VERIFIER_DIR and AGENT_MEMORY_CURATOR_DIR"]
fn what_the_background_adds() {
    let way = std::env::var("WAY").unwrap_or_else(|_| "saved".into());
    let embedder = agent_memory_testkit::load_embedder().unwrap().expect("AGENT_MEMORY_MODEL_DIR");
    let verifier = agent_memory_testkit::load_verifier().unwrap().expect("AGENT_MEMORY_VERIFIER_DIR");
    let curator = agent_memory_testkit::load_curator().unwrap().expect("AGENT_MEMORY_CURATOR_DIR");
    let clock = Arc::new(VirtualClock::new(1_760_000_000_000));
    let mut cfg = EngineConfig {
        auto_curate_writes: way == "curated",
        ..Default::default()
    };
    cfg.recall.verify_on_read = false;
    let engine = Engine::open(cfg, Arc::new(MemoryBackend::new()), clock.clone(), Arc::new(SeqIds::new(5)))
        .with_embedder(embedder)
        .with_verifier(verifier)
        .with_curator(curator);
    let create = AgentCreateInput {
        agent_id: Some(AGENT.into()),
        display_name: "Worker".into(),
        ..Default::default()
    };
    let _: AgentCreateOutput = call(&engine, &Caller::admin("adm"), "AgentCreate", create);
    let caller = Caller::agent(AGENT, "dev");
    let said: Vec<(MemoryKind, &str)> = SAVED
        .lines()
        .map(|l| match l.split_at(2) {
            ("l ", text) => (MemoryKind::Lesson, text),
            ("p ", text) => (MemoryKind::Preference, text),
            (_, text) => (MemoryKind::Fact, text),
        })
        .collect();
    for (kind, text) in &said {
        if way == "reconcile" {
            let input = ReconcileInput {
                text: text.to_string(),
                ..Default::default()
            };
            let _: ReconcileOutput = call(&engine, &caller, "Reconcile", input);
        } else {
            let input = RememberInput {
                kind: Some(*kind as i32),
                text: text.to_string(),
                ..Default::default()
            };
            let _: RememberOutput = call(&engine, &caller, "Remember", input);
        }
        agent_memory_core::pipeline::run_pending(&engine, &AGENT.to_string(), true).unwrap();
        clock.advance(3_600_000).unwrap();
    }
    let store = engine.store(AGENT).unwrap().unwrap();
    let rows = store.read().unwrap().memories(&(1..500).map(MemRid).collect::<Vec<_>>()).unwrap();
    let now = clock.now_ms();
    let current: Vec<&Memory> = rows.iter().filter(|m| m.valid_at(now) && m.retired_at.is_none()).collect();
    let made_up: Vec<&str> = current
        .iter()
        .map(|m| m.text.as_str())
        .filter(|t| said.iter().all(|s| s.1 != *t))
        .collect();
    println!(
        "{way}: saved {}, now current {}, made up {}",
        said.len(),
        current.len(),
        made_up.len()
    );
    for (_, text) in said.iter().filter(|s| current.iter().all(|m| m.text != s.1)) {
        println!("  closed: {text}");
    }
    assert!(made_up.is_empty(), "{made_up:?}");
}
