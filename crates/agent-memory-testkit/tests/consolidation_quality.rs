//! How well background consolidation keeps a growing bank tidy, on labelled memories
//! (`data/consolidation.txt` and its nine successors) and the real models.
//!
//! The old half of every pair is written first, then all the other facts, then the new half, so by
//! the time the new half arrives its partner is no longer among the newest memories about the
//! entity. The report counts what was tidied and what was damaged.
//!
//! `AGENT_MEMORY_MODEL_DIR=.. AGENT_MEMORY_VERIFIER_DIR=.. [AGENT_MEMORY_CURATOR_DIR=..]
//! [SPLIT=dev|held|dev2|held2|dev3|held3|dev4|held4|dev5|held5|dev6|held6|dev7|held7|held8|dev9|held9|dev10|held10|dev11|held11] cargo test --release -p agent-memory-testkit --test consolidation_quality --
//! --ignored --nocapture`
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Instant;

use agent_memory_core::pipeline::rem;
use agent_memory_core::ports::{Clock, SeqIds, VirtualClock};
use agent_memory_core::proto::v1::*;
use agent_memory_core::storage::{Direction, LinkType, MemRid, Memory, Millis};
use agent_memory_core::{Caller, Engine, EngineConfig, Reply};
use agent_memory_store_memory::MemoryBackend;
use prost::Message;

const DATA: &str = concat!(
    include_str!("data/consolidation.txt"),
    include_str!("data/consolidation-2.txt"),
    include_str!("data/consolidation-3.txt"),
    include_str!("data/consolidation-4.txt"),
    include_str!("data/consolidation-5.txt"),
    include_str!("data/consolidation-6.txt"),
    include_str!("data/consolidation-7.txt"),
    include_str!("data/consolidation-8.txt"),
    include_str!("data/consolidation-9.txt"),
    include_str!("data/consolidation-10.txt")
);
const AGENT: &str = "agt_tidy";
const T0: i64 = 1_760_000_000_000;

struct Line {
    label: char,
    group: usize,
    text: String,
    /// 0: before the other facts, 1: one of them, 2: after them.
    phase: u8,
}

fn load(split: &str) -> Vec<Line> {
    let (mut out, mut wanted) = (Vec::new(), false);
    for (group, line) in DATA.lines().enumerate() {
        if let Some(head) = line.strip_prefix("@ ") {
            wanted = head.split(' ').next() == Some(split);
        } else if wanted && !line.is_empty() && !line.starts_with('#') {
            let label = line.chars().next().unwrap();
            let texts: Vec<&str> = line[1..].split(" | ").map(str::trim).collect();
            for (i, text) in texts.iter().enumerate() {
                let phase = match (label, i + 1 == texts.len()) {
                    ('-', _) => 1,
                    (_, true) => 2,
                    (_, false) => 0,
                };
                out.push(Line {
                    label,
                    group,
                    text: text.to_string(),
                    phase,
                });
            }
        }
    }
    out.sort_by_key(|l| l.phase);
    out
}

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

type BankSnapshot = (BTreeMap<MemRid, Memory>, Vec<(MemRid, LinkType, MemRid)>);

/// The bank after consolidation: the rows, and the links among them.
fn rows(engine: &Engine) -> BankSnapshot {
    let store = engine.store(AGENT).unwrap().unwrap();
    let txn = store.read().unwrap();
    let rids: Vec<MemRid> = (1..2_000).map(MemRid).collect();
    let rows: BTreeMap<MemRid, Memory> = txn.memories(&rids).unwrap().into_iter().map(|m| (m.rid, m)).collect();
    let have: Vec<MemRid> = rows.keys().copied().collect();
    let kinds = [LinkType::Contradicts, LinkType::Supersedes];
    let links = txn.links(&have, Direction::Out, Some(&kinds), 100_000).unwrap();
    (rows, links.into_iter().map(|l| (l.from, l.kind, l.to)).collect())
}

fn report(title: &str, lines: &HashMap<String, (char, usize)>, engine: &Engine, now: Millis) {
    let (rows, links) = rows(engine);
    let label = |r: &MemRid| rows.get(r).and_then(|m| lines.get(&m.text)).copied();
    let current = |m: &Memory| m.valid_at(now) && m.retired_at.is_none();
    let mut groups: BTreeMap<(char, usize), Vec<&Memory>> = BTreeMap::new();
    for m in rows.values() {
        if let Some(l) = lines.get(&m.text) {
            groups.entry(*l).or_default().push(m);
        }
    }
    let flagged = |g: (char, usize)| {
        links
            .iter()
            .any(|(a, k, b)| *k == LinkType::Contradicts && label(a) == Some(g) && label(b) == Some(g))
    };
    let mut done: BTreeMap<char, (u32, u32)> = BTreeMap::new();
    let mut lost = Vec::new();
    for (g, ms) in &groups {
        let live = ms.iter().filter(|m| current(m)).count();
        let newest = ms.iter().max_by_key(|m| (m.recorded_at, m.rid)).unwrap();
        let ok = match g.0 {
            '~' | '*' => live == 1,
            '>' => live == 1 && current(newest),
            '!' => live == 2 && flagged(*g),
            _ => live == 1,
        };
        let e = done.entry(g.0).or_default();
        e.0 += u32::from(ok);
        e.1 += 1;
        if g.0 == '!' && live < 2 {
            lost.push(format!("one side of a conflict closed: {}", newest.text));
        }
        if live == 0 {
            lost.push(format!("nothing current is left of: {}", newest.text));
        }
    }
    let crossed: Vec<String> = links
        .iter()
        .filter(|(a, k, b)| a < b || *k == LinkType::Supersedes)
        .filter_map(|(a, k, b)| {
            if label(a)?.1 != label(b)?.1 {
                Some(format!("{k:?}: {} || {}", rows[a].text, rows[b].text))
            } else {
                None
            }
        })
        .collect();
    println!(
        "== {title}: {} memories, {} current",
        rows.len(),
        rows.values().filter(|m| current(m)).count()
    );
    for (k, (ok, of)) in &done {
        let what = match k {
            '~' => "same fact twice, one left",
            '>' => "outdated fact closed",
            '!' => "conflict flagged, both kept",
            '*' => "repeated fix, one left",
            _ => "other facts still current",
        };
        println!("   {what}: {ok}/{of}");
    }
    println!("   wrongly linked or closed pairs: {}", crossed.len());
    println!("   lost: {}", lost.len());
    if std::env::var_os("SHOW").is_some() {
        for l in crossed.iter().chain(&lost) {
            println!("     {l}");
        }
        for m in rows.values().filter(|m| !lines.contains_key(&m.text)) {
            println!("     new: {} {:?}", m.created_by, m.text);
        }
        for (g, ms) in groups.iter().filter(|(g, _)| g.0 != '-') {
            let live: Vec<bool> = ms.iter().map(|m| current(m)).collect();
            println!("     {} {live:?} {} {}", g.0, if flagged(*g) { "flagged" } else { "" }, ms[0].text);
        }
    }
}

#[test]
#[ignore = "requires AGENT_MEMORY_MODEL_DIR and AGENT_MEMORY_VERIFIER_DIR"]
fn a_growing_bank_is_kept_tidy() {
    let split = std::env::var("SPLIT").unwrap_or_else(|_| "dev".into());
    let data = load(&split);
    let clock = Arc::new(VirtualClock::new(T0));
    let mut cfg = EngineConfig::default();
    cfg.recall.verify_on_read = false;
    let mut engine = Engine::open(cfg, Arc::new(MemoryBackend::new()), clock.clone(), Arc::new(SeqIds::new(5)))
        .with_embedder(agent_memory_testkit::load_embedder().unwrap().expect("AGENT_MEMORY_MODEL_DIR"))
        .with_verifier(agent_memory_testkit::load_verifier().unwrap().expect("AGENT_MEMORY_VERIFIER_DIR"));
    if let Some(c) = agent_memory_testkit::load_curator().unwrap() {
        engine = engine.with_curator(c);
    }
    let _: AgentCreateOutput = call(
        &engine,
        &Caller::admin("adm"),
        "AgentCreate",
        AgentCreateInput {
            agent_id: Some(AGENT.into()),
            display_name: "Tidy".into(),
            ..Default::default()
        },
    );
    let agent = AGENT.to_string();
    let caller = Caller::agent(AGENT, "dev");
    let started = Instant::now();
    for l in &data {
        clock.advance(3_600_000).unwrap();
        let _: RememberOutput = call(
            &engine,
            &caller,
            "Remember",
            RememberInput {
                kind: Some(MemoryKind::Fact as i32),
                text: l.text.clone(),
                ..Default::default()
            },
        );
        agent_memory_core::pipeline::run_pending(&engine, &agent, true).unwrap();
    }
    let lines: HashMap<String, (char, usize)> = data.iter().map(|l| (l.text.clone(), (l.label, l.group))).collect();
    println!("{split}: wrote {} memories in {:.1} s", data.len(), started.elapsed().as_secs_f32());
    report("after writing", &lines, &engine, clock.now_ms());

    clock.advance(3_600_000).unwrap();
    let started = Instant::now();
    let (mut rounds, mut reviewed, mut merged, mut lessons) = (0, 0, 0, 0);
    let mut longest = 0.0f32;
    loop {
        let round = Instant::now();
        let r = rem::run_round(&engine, &agent, rem::ROUND_BUDGET).unwrap();
        longest = longest.max(round.elapsed().as_secs_f32());
        (rounds, reviewed) = (rounds + 1, reviewed + r.reviewed);
        (merged, lessons) = (merged + r.merged, lessons + r.procedures);
        agent_memory_core::pipeline::run_pending(&engine, &agent, true).unwrap();
        if !r.more && r.reviewed == 0 {
            break;
        }
    }
    println!(
        "reviewed {reviewed} memories in {rounds} rounds, {:.1} s (longest round {longest:.1} s): {merged} closed, {lessons} lessons",
        started.elapsed().as_secs_f32()
    );
    report("after review", &lines, &engine, clock.now_ms());
}
