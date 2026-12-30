//! What a life of some age is worth and what it costs, measured on a copy of its store by a fresh process:
//! `years-probe <root> <day> <seed>` prints one JSON object.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use agent_memory_core::pipeline::decay;
use agent_memory_core::ports::VirtualClock;
use agent_memory_core::runtime::side_effects;
use agent_memory_core::storage::{Direction, LinkType, MemRid, Memory};
use agent_memory_core::write::maintain::purge_agent;
use agent_memory_core::Engine;
use serde_json::{json, Value};

use super::judge::{judge, says, Found, Outcome, Says};
use super::live::{a_day, call, cpu, main_thread, open, settle, small, talk, AGENT};
use super::talk::{NOTES, SECRETS};
use super::words::STRANGERS;
use super::world::*;
use super::{models, reader};
use crate::scale::stats;
use crate::scale_use::memory;

/// Questions of one group at most.
const PER_GROUP: usize = 60;
/// How much is saved and learned to see what it costs: always the same texts, so that ages compare.
const SAVES: usize = 60;
const TALKS: usize = 6;
const LONG_TALKS: usize = 3;

/// The groups of questions, in the order of the report.
pub const GROUPS: &[(&str, &str)] = &[
    ("old", "told in the first month, still true"),
    ("recent", "told in the last month"),
    ("changed", "changed once or twice"),
    ("often", "changed three times or more"),
    ("back", "went back to an earlier value"),
    ("ended", "ended without a new value"),
    ("instructions", "instructions that replace each other"),
    ("while", "was different for a while"),
    ("disputed", "two people disagree"),
    ("settled", "two people disagreed until it was settled"),
    ("oneself", "said by a person of themselves, as \"I\""),
    ("past", "how it was at an earlier time"),
    ("untold", "never told"),
];

/// The group of a fact on `day`, if it is asked then.
fn group(f: &Fact, day: Day) -> Option<&'static str> {
    let heard = f.heard(day);
    let last = heard.last()?;
    let truth = f.truth(day);
    Some(match f.class {
        Class::Instruction => "instructions",
        Class::ForAWhile if last.way == Way::ForAWhile && matches!(last.until, Some(u) if u < day) => "while",
        Class::ForAWhile => return None,
        Class::Oneself => "oneself",
        _ if matches!(truth, Truth::Disputed(..)) => "disputed",
        _ if f.settled(day) => "settled",
        _ if truth == Truth::Ended => "ended",
        _ if f.came_back(day) => "back",
        _ => match f.changes(day) {
            0 if f.told[0].day < 30 => "old",
            0 if f.told[0].day > day - 30 => "recent",
            0 => return None,
            1 | 2 => "changed",
            _ => "often",
        },
    })
}

pub struct Question<'a> {
    pub id: &'a str,
    pub group: &'static str,
    pub text: &'a str,
    /// `None`: nobody ever told it.
    pub fact: Option<&'a Fact>,
    /// The day it is about.
    pub of: Day,
}

pub fn questions(world: &World, day: Day) -> Vec<Question<'_>> {
    let mut all: Vec<Question> = Vec::new();
    for f in &world.facts {
        let ask = |group, of| Question {
            id: &f.id,
            group,
            text: &f.question,
            fact: Some(f),
            of,
        };
        all.extend(group(f, day).map(|g| ask(g, day)));
        // In the middle between two changes, where the value was another one than today.
        let heard = f.heard(day);
        let changes: Vec<&Telling> = heard.iter().filter(|t| t.way != Way::Again).collect();
        if f.class == Class::Plain && changes.len() > 1 && changes.iter().all(|t| t.value.is_some() && t.way != Way::Disputed) {
            let i = Rng::of(world.seed, &format!("past {}", f.id)).below(changes.len() - 1);
            let of = (changes[i].day + changes[i + 1].day) / 2;
            if f.truth(of) != f.truth(day) {
                all.push(ask("past", of));
            }
        }
    }
    all.extend(
        world
            .untold
            .iter()
            .filter(|(_, from, _)| *from <= day)
            .map(|(id, _, text)| Question {
                id,
                group: "untold",
                text,
                fact: None,
                of: day,
            }),
    );
    // The same ones at every age, as far as they are still in their group.
    all.sort_by_key(|q| Rng::of(world.seed, &format!("ask {}", q.id)).below(usize::MAX));
    let mut taken: BTreeMap<&str, usize> = BTreeMap::new();
    all.retain(|q| {
        let n = taken.entry(q.group).or_default();
        *n += 1;
        *n <= PER_GROUP
    });
    all
}

fn texts<'a>(reply: &'a Value, list: &str) -> Vec<&'a str> {
    reply["data"][list]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| m["text"].as_str())
        .collect()
}

/// What came back in a list of a reply. Who said an excerpt is only given as a reference, which an agent has to
/// look up when it matters, so this looks it up too.
fn found(engine: &Engine, reply: &Value, list: &str, who_matters: bool) -> Result<Vec<Found>, String> {
    let mut all = Vec::new();
    for m in reply["data"][list].as_array().into_iter().flatten() {
        let mentions = m["mentions"].as_array().into_iter().flatten();
        let mut names: Vec<String> = mentions.filter_map(|a| a["name"].as_str().map(str::to_string)).collect();
        if let Some(author) = m["author"].as_str().filter(|_| who_matters) {
            let node = call(engine, &Value::Null, "Get", json!({"refs": [author]}))?;
            names.extend(node["data"]["nodes"][0]["name"].as_str().map(str::to_string));
        }
        all.push(Found {
            text: m["text"].as_str().unwrap_or_default().to_string(),
            names,
            at: m["at"].as_str().unwrap_or_default().to_string(),
        });
    }
    Ok(all)
}

fn answers(engine: &Engine, world: &World, day: Day, out: &mut Value) -> Result<(), String> {
    let show = std::env::var_os("SHOW").is_some();
    let (mut ms, mut asked, mut unchecked) = (Vec::new(), Vec::new(), 0);
    let mut spent = 0.0;
    for q in questions(world, day) {
        let mut input = json!({"query": q.text});
        if q.of != day {
            input["as_of"] = super::live::iso(q.of).into();
        }
        let (before, started) = (cpu(), Instant::now());
        let reply = call(engine, &Value::Null, "Recall", input)?;
        ms.push(started.elapsed().as_secs_f64() * 1_000.0);
        // What a Recall leaves to be written: which memories were used.
        side_effects::apply_all(engine);
        spent += cpu() - before;
        let who = q.fact.is_some_and(|f| f.class == Class::Oneself);
        let got = found(engine, &reply, "memories", who)?;
        let excerpts = found(engine, &reply, "evidence", who)?;
        let status = &reply["data"]["answer_status"];
        unchecked += usize::from(status.is_null());
        let outcome = match q.fact {
            Some(f) => judge(f, q.of, day, &got, &excerpts),
            None if got.is_empty() && excerpts.is_empty() => Outcome::Right,
            None => Outcome::Unfounded,
        };
        // Whether the memories alone would have given it.
        let by_excerpt = outcome == Outcome::Right && q.fact.is_some_and(|f| judge(f, q.of, day, &got, &[]) != Outcome::Right);
        if show && outcome != Outcome::Right {
            eprintln!("{day} {} {}: {} [{status}]", q.group, outcome.word(), q.text);
            if let Some(f) = q.fact {
                eprintln!(
                    "     truth {:?}, told {:?}",
                    f.truth(q.of),
                    f.heard(day).iter().map(|t| (t.day, t.door, &t.text)).collect::<Vec<_>>()
                );
            }
            let first = |of: &[Found]| of.iter().take(5).map(|f| f.text.clone()).collect::<Vec<_>>();
            eprintln!("     got {:?}, excerpts {:?}", first(&got), first(&excerpts));
        }
        let last = q.fact.and_then(|f| f.heard(q.of).last());
        asked.push(json!({
            "id": q.id,
            "group": q.group,
            "outcome": outcome.word(),
            "by_excerpt": by_excerpt,
            "status": status,
            "way": last.map(|t| t.way.word()),
            "door": last.map(|t| if t.door == Door::Talk { "conversation" } else { "saved" }),
        }));
    }
    let n = ms.len() as f64;
    let (p50, p95, p99) = stats(ms);
    out["recall"] = json!({"p50_ms": p50, "p95_ms": p95, "p99_ms": p99, "cpu_ms": spent * 1_000.0 / n, "unchecked": unchecked});
    out["questions"] = asked.into();
    Ok(())
}

/// What was forgotten on request and still comes back, by recall or by looking the word up.
fn forgotten(engine: &Engine, world: &World, day: Day, out: &mut Value) -> Result<(), String> {
    let gone: Vec<&Secret> = world.secrets.iter().filter(|s| s.forgotten <= day).collect();
    let (mut memories, mut excerpts) = (0, 0);
    for s in &gone {
        let input = json!({"query": s.question, "deep": true, "k": 60, "include": {"episodes": true, "memories": true}});
        let reply = call(engine, &Value::Null, "Recall", input)?;
        let listed = call(engine, &Value::Null, "List", json!({"text": s.word, "mode": "timeline"}))?;
        let hit = |t: &str| t.contains(&s.word);
        memories += usize::from(texts(&reply, "memories").into_iter().chain(texts(&listed, "memories")).any(hit));
        excerpts += usize::from(texts(&reply, "evidence").into_iter().any(hit));
    }
    out["forgotten"] = json!({"asked": gone.len(), "in_memories": memories, "in_excerpts": excerpts});
    Ok(())
}

/// The whole bank next to the truth: what is still current that should not be, and the reverse.
fn bank(engine: &Engine, world: &World, day: Day, now: i64, out: &mut Value) -> Result<(), String> {
    let e = |e: agent_memory_core::storage::StoreError| e.to_string();
    let store = engine.store(AGENT).map_err(|e| e.to_string())?.ok_or("no store")?;
    let txn = store.read().map_err(e)?;
    let mut rows: Vec<Memory> = Vec::new();
    // Ids are given in order. A gap can only be as long as what was deleted at once.
    for from in (1..).step_by(1_000) {
        let got = txn.memories(&(from..from + 1_000).map(MemRid).collect::<Vec<_>>()).map_err(e)?;
        if got.is_empty() {
            break;
        }
        rows.extend(got);
    }
    let current: Vec<&Memory> = rows.iter().filter(|m| m.valid_at(now) && m.retired_at.is_none()).collect();
    let mut tiers: BTreeMap<String, usize> = BTreeMap::new();
    for m in &current {
        *tiers.entry(format!("{:?}", m.tier).to_lowercase()).or_default() += 1;
    }
    let rids: Vec<MemRid> = current.iter().map(|m| m.rid).collect();
    // Some of these links go both ways.
    let mut conflicts: BTreeSet<(MemRid, MemRid)> = BTreeSet::new();
    for some in rids.chunks(500) {
        let links = txn
            .links(some, Direction::Out, Some(&[LinkType::Contradicts]), 100_000)
            .map_err(e)?;
        let both = links.iter().filter(|l| rids.binary_search(&l.to).is_ok());
        conflicts.extend(both.map(|l| (l.from.min(l.to), l.from.max(l.to))));
    }

    let (mut known, mut lost, mut never, mut repeated) = (0, 0, 0, 0);
    let (mut replaced, mut stale) = (0, 0);
    // By how the last change was told: how many, and how many of them left the old value current.
    let mut ways: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for f in world.facts.iter().filter(|f| matches!(f.class, Class::Plain | Class::Instruction)) {
        let about = |m: &&&Memory| f.class == Class::Instruction || m.text.contains(&f.subject);
        let said: Vec<Says> = current.iter().filter(about).map(|m| says(f, day, &plainly(m))).collect();
        let old = |v: Option<&str>| said.iter().any(|s| matches!(s, Says::Value(x) if Some(*x) != v));
        let truth = match f.truth(day) {
            Truth::Is(v) => Some(v),
            Truth::Ended => None,
            _ => continue,
        };
        if let Some(v) = truth {
            known += 1;
            let times = said.iter().filter(|s| **s == Says::Value(v)).count();
            repeated += times.saturating_sub(1);
            if times == 0 {
                // An older row with this value may have been closed rightly, before the value came back.
                let since = T0 + f.since(day) * DAY_MS;
                let ever = rows
                    .iter()
                    .any(|m| m.valid_from >= since && says(f, day, &plainly(m)) == Says::Value(v));
                *(if ever { &mut lost } else { &mut never }) += 1;
            }
        }
        if let Some(last) = f.heard(day).iter().rev().find(|t| !matches!(t.way, Way::First | Way::Again)) {
            let w = ways
                .entry(format!(
                    "{}, {}",
                    last.way.word(),
                    if last.door == Door::Talk { "conversation" } else { "saved" }
                ))
                .or_default();
            (replaced, w.0) = (replaced + 1, w.0 + 1);
            if old(truth) {
                (stale, w.1) = (stale + 1, w.1 + 1);
            }
        }
    }
    out["bank"] = json!({
        "memories": rows.len(), "current": current.len(), "tiers": tiers, "conflicts": conflicts.len(),
        "known": known, "closed_though_true": lost, "never_learned": never, "said_again": repeated,
        "changed": replaced, "old_value_current": stale,
        "by_way": ways.into_iter().map(|(k, (n, old))| (k, json!([old, n]))).collect::<serde_json::Map<_, _>>(),
    });
    Ok(())
}

fn plainly(m: &Memory) -> Found {
    Found {
        text: m.text.clone(),
        ..Found::default()
    }
}

/// The same work at every age: notes and facts saved, and conversations learned from.
fn work(engine: &Engine, out: &mut Value) -> Result<(), String> {
    let rng = &mut Rng::of(0, "the same work at every age");
    let session = main_thread();
    settle(engine)?;
    let per = |from: f64, n: usize| (cpu() - from) * 1_000.0 / n as f64;

    let before = cpu();
    for i in 0..SAVES {
        let (kind, note) = NOTES[i % NOTES.len()];
        let (mut kind, mut text) = (kind, small(note, 0, rng));
        if i % 3 == 0 {
            (kind, text) = (
                "fact",
                match STRANGERS.get(i / 3) {
                    Some((_, who)) => format!("{who} keeps spare keys in drawer {}.", 100 + i),
                    None => format!("{} has locker {}.", STRANGERS[i / 3 - STRANGERS.len()].1, 100 + i),
                },
            );
        }
        call(engine, &session, "Remember", json!({"kind": kind, "text": text}))?;
        settle(engine)?;
    }
    let saved = per(before, SAVES);
    let mut learned = Vec::new();
    for (long, n) in [(false, TALKS), (true, LONG_TALKS)] {
        let before = cpu();
        for i in 0..n {
            let fact = SECRETS[i % SECRETS.len()].0.replace("{v}", "unknown to everybody here");
            let messages = talk(&[(&fact, None)], long, 0, rng);
            call(
                engine,
                &session,
                "Capture",
                json!({"events": [{"episode": {"messages": messages}}]}),
            )?;
            settle(engine)?;
        }
        learned.push(per(before, n));
    }
    out["work"] = json!({"save_cpu_ms": saved, "short_talk_cpu_s": learned[0] / 1_000.0, "long_talk_cpu_s": learned[1] / 1_000.0});
    Ok(())
}

/// The bytes of everything under `root`.
fn size(root: &Path) -> u64 {
    crate::scale::walk(root)
        .iter()
        .filter_map(|f| f.metadata().ok())
        .map(|m| m.len())
        .sum()
}

/// `years-probe <root> <day> <seed>`: asks and measures at the end of `day`, and changes the store.
pub fn run(mut it: std::slice::Iter<'_, String>) -> Result<(), String> {
    let (Some(root), Some(day), Some(seed)) = (it.next(), it.next(), it.next()) else {
        return Err("years-probe <root> <day> <seed>".into());
    };
    let root = Path::new(root);
    let day: Day = day.parse().map_err(|_| "the day is a number")?;
    let world = World::new(seed.parse().map_err(|_| "the seed is a number")?);
    let now = T0 + (day + 1) * DAY_MS;
    let mut out = json!({"day": day, "disk_mib": size(root) as f64 / 1_048_576.0});

    let loaded = models(None)?;
    let clock = Arc::new(VirtualClock::new(now));
    let empty = memory("VmRSS");
    let started = Instant::now();
    let engine = open(root, clock.clone(), 1_000 + day as u64, models_again(&loaded), true)?;
    call(&engine, &Value::Null, "Recall", json!({"query": "What do you know about Harbor?"}))?;
    out["start"] = json!({"first_answer_ms": started.elapsed().as_secs_f64() * 1_000.0});
    out["memory"] = json!({"models_mib": empty, "first_answer_mib": memory("VmRSS")});

    answers(&engine, &world, day, &mut out)?;
    out["memory"]["asked_mib"] = memory("VmRSS").into();
    forgotten(&engine, &world, day, &mut out)?;

    out["memory"]["peak_mib"] = memory("VmHWM").into();
    bank(&engine, &world, day, now, &mut out)?;

    // What a server does for this agent in the background of a day on which it is used: a sleep cycle every
    // half hour and a purge every hour.
    let before = cpu();
    for half_hour in 0..48 {
        decay::sleep_cycle(&engine, &AGENT.to_string()).map_err(|e| e.to_string())?;
        if half_hour % 2 == 0 {
            purge_agent(&engine, &AGENT.to_string(), engine.now()).map_err(|e| e.to_string())?;
        }
        clock.advance(30 * 60_000)?;
    }
    out["upkeep_cpu_s_per_day"] = (cpu() - before).into();
    drop(engine);

    let mut again = models_again(&loaded);
    // Starts the peak anew, where the system allows it.
    let anew = std::fs::write("/proc/self/clear_refs", "5").is_ok();
    let before = cpu();
    again.curator = reader::plain()?;
    if again.curator.is_some() {
        let load = cpu() - before;
        let engine = open(root, clock, 5_000 + day as u64, again, true)?;
        work(&engine, &mut out)?;
        out["work"]["curator_load_cpu_s"] = load.into();
        if anew {
            out["memory"]["learning_peak_mib"] = memory("VmHWM").into();
        }
        out["working_day_cpu_s"] = a_day(&out).into();
    }
    println!("{out}");
    Ok(())
}

fn models_again(m: &super::live::Models) -> super::live::Models {
    super::live::Models {
        embedder: m.embedder.clone(),
        verifier: m.verifier.clone(),
        curator: m.curator.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_group_is_asked_after_a_year_and_no_question_twice_in_a_group() {
        let world = World::new(1);
        for day in [364, 1_094] {
            let asked = questions(&world, day);
            for (g, _) in GROUPS {
                assert!(asked.iter().filter(|q| q.group == *g).count() >= 3, "{g} on day {day}");
            }
            let mut ids: Vec<_> = asked.iter().map(|q| (q.group, q.id)).collect();
            let n = ids.len();
            ids.sort();
            ids.dedup();
            assert_eq!(ids.len(), n);
        }
    }
}
