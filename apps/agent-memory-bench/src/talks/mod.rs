//! `agent-memory-bench memora` and `beam`: public tests of memory over many conversations.
//!
//! Every invented person of a test gets a store of their own. The conversations go in through `Capture` one by one
//! and are learned from in the background as on a server. Then every question is asked as an agent asks by default, with a
//! large recall for reading, and in the ways that `--recalls` names, and all memories are listed. What came back is written
//! to a file for each person. The two tests count only from these files, so a change in counting needs no new run.
//! A run that was cut off goes on after the last sitting that it finished.
//!
//! No model answers or judges: the numbers say what an agent would have had in front of it, and are not
//! comparable with published ones, where a language model wrote an answer and another one judged it.
//! `external-results/beam-and-memora/README.md` has the steps and the results.

mod beam;
mod memora;
mod words;

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use agent_memory_core::ports::{Embedder, MemoryCurator, Verifier, VirtualClock};
use agent_memory_core::proto::time::{days_from_civil, format_ms, parse_ms};
use agent_memory_core::Engine;
use agent_memory_embed::curator::{LocalSlmCurator, CANDLE_THREADS_ENV, CURATOR_DIR_ENV, DEFAULT_MAX_NEW_TOKENS};
use serde_json::{json, Value};

use crate::years::live::{call, cpu, open, settle, Models, AGENT};

pub use beam::run as beam;
pub use memora::run as memora;

pub const MINUTE: i64 = 60_000;
pub const DAY: i64 = 24 * 60 * MINUTE;
/// A memory holds no more; longer messages are saved in pieces when nothing is learned.
const PIECE: usize = 2_000;
/// Memories in one page of a list, at most.
const PAGE: usize = 1_000;
/// Conversations between two places where a run that was cut off can go on. The engine starts anew for each such
/// sitting, so that a run that went on gives what one that was never cut off gives.
const SITTING: usize = 5;
/// A recall for reading: the most memories and tokens that there can be.
const LARGE: Way = (200, 32_000, None);

/// A way to ask: the most memories, the most tokens, and the least share of the best score that a memory needs, if it is
/// not to be the usual one.
type Way = (u32, u32, Option<f64>);

fn way(s: &str) -> Option<Way> {
    let mut parts = s.split(':');
    let (k, tokens) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    let share = parts.next().map(str::parse).transpose().ok()?;
    parts.next().is_none().then_some((k, tokens, share))
}

struct Options {
    data: PathBuf,
    out: PathBuf,
    /// The parts of the test: periods or lengths.
    parts: Vec<String>,
    /// Off: the messages are saved as they are, and nothing is learned from them.
    learn: bool,
    /// How many people or chats of each part.
    limit: usize,
    workers: usize,
    /// Asks the stores of an earlier run again.
    asked_again: bool,
    /// More ways to ask.
    recalls: Vec<Way>,
    /// Recall doesn't check whether a memory answers.
    unchecked: bool,
}

fn options(mut it: std::slice::Iter<'_, String>, usage: &str, part: &str) -> Result<Options, String> {
    let mut o = Options {
        data: PathBuf::new(),
        out: PathBuf::new(),
        parts: vec![part.to_string()],
        learn: true,
        limit: usize::MAX,
        workers: 2,
        asked_again: false,
        recalls: Vec::new(),
        unchecked: false,
    };
    while let Some(a) = it.next() {
        let mut val = || it.next().cloned().ok_or_else(|| usage.to_string());
        let bad = |_| usage.to_string();
        match a.as_str() {
            "--data" => o.data = val()?.into(),
            "--out" => o.out = val()?.into(),
            "--parts" => o.parts = val()?.split(',').map(str::to_string).collect(),
            "--raw" => o.learn = false,
            "--limit" => o.limit = val()?.parse().map_err(bad)?,
            "--workers" => o.workers = val()?.parse().map_err(bad)?,
            "--ask-again" => o.asked_again = true,
            "--recalls" => {
                let all: Option<Vec<Way>> = val()?.split(',').map(way).collect();
                o.recalls = all.ok_or_else(|| usage.to_string())?;
            }
            "--unchecked" => o.unchecked = true,
            _ => return Err(usage.to_string()),
        }
    }
    if o.data.as_os_str().is_empty() || o.out.as_os_str().is_empty() || o.workers == 0 {
        return Err(usage.to_string());
    }
    Ok(o)
}

struct Message {
    role: &'static str,
    text: String,
    /// Whether it is saved when nothing is learned.
    saved: bool,
}

/// One conversation, or one exchange of a long one.
struct Talk {
    at: i64,
    messages: Vec<Message>,
}

struct Question {
    at: i64,
    text: String,
}

/// One person of a test, with everything that is said and asked.
struct Person {
    name: String,
    talks: Vec<Talk>,
    questions: Vec<Question>,
}

/// Something that a recall returned.
struct Passage {
    text: String,
    /// The conversations that it comes from, as positions in [`Person::talks`].
    from: Vec<usize>,
    /// It says itself that it no longer holds.
    ended: bool,
}

/// What one way of asking gave, or all that memory holds.
#[derive(Default)]
struct Found {
    passages: Vec<Passage>,
    status: String,
    ms: f64,
    /// How much a model has to read, as memory estimates it.
    tokens: f64,
}

/// A question with everything that was found for it: by a default recall, by those of `--recalls`, by a large one, and
/// all that memory holds. What is lost on the way was not learned, not found, or not given.
struct Answer {
    question: String,
    found: Vec<Arc<Found>>,
}

impl Answer {
    fn default(&self) -> &Found {
        &self.found[0]
    }
}

fn read_json(path: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

fn write_json(path: &Path, v: &Value) -> Result<(), String> {
    std::fs::write(path, format!("{v}\n")).map_err(|e| format!("{}: {e}", path.display()))
}

fn list(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

/// The folders in `dir`, by number where they are numbers.
fn folders(dir: &Path) -> Result<Vec<String>, String> {
    let all = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut names: Vec<String> = all
        .filter_map(Result::ok)
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names.sort_by_key(|n| (n.parse().unwrap_or(u64::MAX), n.clone()));
    Ok(names)
}

fn pieces(text: &str) -> Vec<&str> {
    let (mut out, mut rest) = (Vec::new(), text.trim());
    while rest.len() > PIECE {
        let end = (0..=PIECE).rev().find(|i| rest.is_char_boundary(*i)).unwrap_or(rest.len());
        let cut = rest[..end].rfind(char::is_whitespace).filter(|c| *c > PIECE / 2).unwrap_or(end);
        out.push(rest[..cut].trim_end());
        rest = rest[cut..].trim_start();
    }
    out.push(rest);
    out.retain(|p| !p.is_empty());
    out
}

fn session(talk: usize) -> Value {
    json!({"id": format!("talk-{talk}"), "kind": "main"})
}

/// Tells the engine every conversation, in order. Returns which episode came from which conversation, and what
/// could not be read or saved. After each sitting the store is kept aside, and a run that was cut off goes on there.
fn tell(store: &Path, p: &Person, o: &Options, models: &Models) -> Result<Value, String> {
    let (kept, part) = (beside(store, "kept"), store.join("part.json"));
    let _ = std::fs::remove_dir_all(store);
    mend(&kept);
    let mut life = if kept.is_dir() {
        let life = read_json(&kept.join("part.json"))?;
        // Before the rest is told: it would be for nothing.
        same_filling(&life, o)?;
        replace(&kept, store)?;
        life
    } else {
        std::fs::create_dir_all(store).map_err(|e| e.to_string())?;
        json!({"next": 0, "episodes": {}, "failed": 0, "seconds": 0.0, "learned": o.learn})
    };
    loop {
        let from = life["next"].as_u64().unwrap_or(0) as usize;
        let to = p.talks.len().min(from + SITTING);
        sit(store, p, from..to, o, models, &mut life)?;
        if to == p.talks.len() {
            return Ok(life);
        }
        life["next"] = to.into();
        write_json(&part, &life)?;
        replace(store, &kept)?;
        eprintln!("  {}: {to} of {} conversations", p.name, p.talks.len());
    }
}

/// A store is filled by learning or, with `--raw`, without: never both.
fn same_filling(life: &Value, o: &Options) -> Result<(), String> {
    match life["learned"] == o.learn {
        true => Ok(()),
        false => Err("this store was filled the other way, with or without --raw: use another --out".into()),
    }
}

/// The folder next to `of` that has `.kind` added to its name.
fn beside(of: &Path, kind: &str) -> PathBuf {
    let mut name = of.as_os_str().to_owned();
    name.push(".");
    name.push(kind);
    name.into()
}

/// Brings back what a [`replace`] had moved away, if it was cut off before the new folder had the name.
fn mend(to: &Path) {
    if !to.exists() {
        // There is nothing to bring back unless it was cut off there.
        let _ = std::fs::rename(beside(to, "old"), to);
    }
}

/// Puts a copy of the folder `from` where `to` is. A copy that was cut off never has the name `to`, and what was
/// there is moved away before it is removed, so that `to` is never a part of a folder.
fn replace(from: &Path, to: &Path) -> Result<(), String> {
    fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
        std::fs::create_dir(to)?;
        std::fs::set_permissions(to, std::fs::metadata(from)?.permissions())?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            let (from, to) = (entry.path(), to.join(entry.file_name()));
            if entry.file_type()?.is_dir() {
                copy(&from, &to)?;
            } else {
                std::fs::copy(from, to)?;
            }
        }
        Ok(())
    }
    let (half, old) = (beside(to, "half"), beside(to, "old"));
    let _ = std::fs::remove_dir_all(&half);
    copy(from, &half).map_err(|e| format!("{}: {e}", from.display()))?;
    let failed = |e| format!("{}: {e}", to.display());
    let _ = std::fs::remove_dir_all(&old);
    if to.exists() {
        std::fs::rename(to, &old).map_err(failed)?;
    }
    std::fs::rename(&half, to).map_err(failed)?;
    let _ = std::fs::remove_dir_all(&old);
    Ok(())
}

/// Tells the engine these conversations, and after the last one reads what still waits.
fn sit(store: &Path, p: &Person, these: Range<usize>, o: &Options, models: &Models, life: &mut Value) -> Result<(), String> {
    let started = Instant::now();
    let before = these.start.checked_sub(1).map(|i| p.talks[i].at);
    let begin = p.talks.first().map_or(0, |t| t.at);
    let clock = Arc::new(VirtualClock::new(before.unwrap_or(begin - MINUTE)));
    // Each sitting draws its ids from elsewhere, or they would repeat.
    let engine = open(store, clock.clone(), 7 + these.start as u64, models.clone(), !o.unchecked)?;
    if these.start == 0 {
        call(
            &engine,
            &Value::Null,
            "AgentCreate",
            json!({"agent_id": AGENT, "display_name": "Reader"}),
        )?;
    }
    let (mut episodes, mut failed) = (serde_json::Map::new(), 0);
    let mut today = before.map(|at| at / DAY);
    for i in these.clone() {
        let t = &p.talks[i];
        clock.set(t.at)?;
        // The server's daily upkeep.
        if today.replace(t.at / DAY).is_some_and(|d| d != t.at / DAY) {
            upkeep(&engine)?;
        }
        if o.learn {
            let said: Vec<Value> = t.messages.iter().map(|m| json!({"role": m.role, "text": m.text})).collect();
            let input = json!({"events": [{"at": format_ms(t.at), "episode": {"messages": said}}]});
            // One exchange of BEAM is longer than memory takes at once.
            match call(&engine, &session(i), "Capture", input) {
                Ok(reply) => {
                    let accepted = list(&reply["data"]["accepted"]);
                    episodes.extend(accepted.map(|a| (text(&a["episode"]), i.into())));
                }
                Err(e) => {
                    eprintln!("  {}, conversation {i} was not saved: {e}", p.name);
                    failed += 1;
                }
            }
        } else {
            for piece in t.messages.iter().filter(|m| m.saved).flat_map(|m| pieces(&m.text)) {
                let input = json!({"text": piece, "kind": "event", "valid_from": format_ms(t.at)});
                if let Err(e) = call(&engine, &session(i), "Remember", input) {
                    eprintln!("  {}, a message of conversation {i} was not saved: {e}", p.name);
                    failed += 1;
                }
            }
        }
        failed += settle(&engine)?;
    }
    if these.end == p.talks.len() {
        // What waited for more of the same conversation is read an hour later.
        clock.advance(2 * 60 * MINUTE)?;
        failed += settle(&engine)?;
        upkeep(&engine)?;
    }
    if let Some(all) = life["episodes"].as_object_mut() {
        all.extend(episodes);
    }
    life["failed"] = (life["failed"].as_u64().unwrap_or(0) + failed).into();
    life["seconds"] = (life["seconds"].as_f64().unwrap_or(0.0) + started.elapsed().as_secs_f64()).into();
    Ok(())
}

fn upkeep(engine: &Engine) -> Result<(), String> {
    let ran = engine.scheduler().run_due();
    match ran.into_iter().find_map(|r| r.error.map(|e| format!("{}: {e}", r.name))) {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// Something that came back, with the conversations that it comes from.
fn passage(kind: &str, m: &Value, episodes: &Value, now: i64) -> Value {
    let named = m["session"].as_str().and_then(|s| s.strip_prefix("talk-")?.parse::<u64>().ok());
    let told = list(&m["evidence"])
        .chain([m])
        .filter_map(|e| episodes[e["episode"].as_str()?].as_u64());
    let mut from: Vec<u64> = named.into_iter().chain(told).collect();
    from.sort_unstable();
    from.dedup();
    let ended = m["valid_to"].as_str().is_some_and(|t| parse_ms(t).is_ok_and(|t| t <= now));
    json!({"kind": kind, "text": m["text"], "from": from, "ended": ended})
}

/// An excerpt, and apart from it each sentence that it marks as over.
fn parts(whole: Value) -> Vec<Value> {
    let (mut rest, mut out) = (text(&whole["text"]), Vec::new());
    while let Some((at, end)) = rest.find("[over since ").and_then(|at| Some((at, at + closing(&rest[at..])?))) {
        let mut part = whole.clone();
        part["text"] = rest[at + 1..end].split_once(": ").map_or("", |(_, said)| said).into();
        part["ended"] = true.into();
        part["marked"] = true.into();
        out.push(part);
        rest.replace_range(at..=end, "[…]");
    }
    let mut whole = whole;
    whole["text"] = rest.into();
    out.insert(0, whole);
    out
}

/// Where the bracket that a text begins with is closed. A sentence may have brackets of its own.
fn closing(text: &str) -> Option<usize> {
    let mut open = 0;
    text.char_indices().find_map(|(i, c)| {
        open += i32::from(c == '[') - i32::from(c == ']');
        (c == ']' && open == 0).then_some(i)
    })
}

fn recall(engine: &Engine, episodes: &Value, now: i64, input: Value) -> Result<Value, String> {
    let started = Instant::now();
    let reply = call(engine, &Value::Null, "Recall", input)?;
    let ms = started.elapsed().as_secs_f64() * 1_000.0;
    let data = &reply["data"];
    let kinds = ["rules", "memories", "evidence"].into_iter();
    let passages: Vec<Value> = kinds
        .flat_map(|kind| list(&data[kind]).flat_map(move |m| parts(passage(kind, m, episodes, now))))
        .collect();
    let tokens = &reply["meta"]["tokens"];
    Ok(json!({"passages": passages, "status": data["answer_status"], "ms": ms, "tokens": tokens, "text": data["text"]}))
}

/// Every memory of the store.
fn kept(engine: &Engine, episodes: &Value, now: i64) -> Result<Vec<Value>, String> {
    let mut all = Vec::new();
    loop {
        let input = json!({"mode": "timeline", "limit": PAGE, "cursor": format!("o:{}", all.len())});
        let reply = call(engine, &Value::Null, "List", input)?;
        let before = all.len();
        all.extend(list(&reply["data"]["memories"]).map(|m| passage("memories", m, episodes, now)));
        if all.len() < before + PAGE {
            return Ok(all);
        }
    }
}

fn found(v: &Value) -> Found {
    Found {
        passages: list(&v["passages"])
            .map(|p| Passage {
                text: text(&p["text"]),
                from: list(&p["from"]).filter_map(Value::as_u64).map(|i| i as usize).collect(),
                ended: p["ended"] == true,
            })
            .collect(),
        status: text(&v["status"]),
        ms: v["ms"].as_f64().unwrap_or(0.0),
        tokens: v["tokens"].as_f64().unwrap_or(0.0),
    }
}

/// The models of this machine: the embedder is shared, the others are one for each worker.
fn models(embedder: &Arc<dyn Embedder>, learn: bool) -> Result<Models, String> {
    let curator = match learn {
        true => {
            let dir = std::env::var_os(CURATOR_DIR_ENV).ok_or("a curator is required (AGENT_MEMORY_CURATOR_DIR), or --raw")?;
            let c = LocalSlmCurator::load(Path::new(&dir), DEFAULT_MAX_NEW_TOKENS, 1).map_err(|e| e.to_string())?;
            Some(Arc::new(c) as Arc<dyn MemoryCurator>)
        }
        false => None,
    };
    Ok(Models {
        embedder: embedder.clone(),
        verifier: verifier()?,
        curator,
    })
}

fn verifier() -> Result<Arc<dyn Verifier>, String> {
    agent_memory_testkit::load_verifier()?.ok_or("a verifier is required (AGENT_MEMORY_VERIFIER_DIR)".into())
}

/// The ways to ask, by what they are called.
fn ways(o: &Options) -> Vec<(String, Value)> {
    let mut all = vec![("Default recall".to_string(), json!({}))];
    all.extend(o.recalls.iter().chain([&LARGE]).map(|(k, tokens, share)| {
        let mut how = format!("Recall of up to {k} memories and {tokens} tokens");
        let mut way = json!({"k": k, "max_tokens": tokens});
        if let Some(share) = share {
            how += &format!(", from {share} of the best score");
            way["min_score_ratio"] = (*share).into();
        }
        (how, way)
    }));
    all
}

/// Tells and asks one person, unless an earlier run did.
fn ask(p: &Person, o: &Options, models: Models) -> Result<(), String> {
    let store = o.out.join("stores").join(&p.name);
    let (told, answers) = (store.join("told.json"), o.out.join(format!("{}.json", p.name)));
    if answers.is_file() && !o.asked_again {
        return Ok(());
    }
    let begin = p.talks.first().ok_or("nobody said anything")?.at;
    let fresh = |models: Models| {
        let clock = Arc::new(VirtualClock::new(begin - MINUTE));
        Ok::<_, String>((open(&store, clock.clone(), 7, models, !o.unchecked)?, clock))
    };
    let started = Instant::now();
    let life = if told.is_file() {
        read_json(&told)?
    } else {
        let life = tell(&store, p, o, &models)?;
        write_json(&told, &life)?;
        let _ = std::fs::remove_dir_all(beside(&store, "kept"));
        life
    };
    same_filling(&life, o)?;
    let mut asked = vec![Vec::new(); p.questions.len()];
    for (_, way) in ways(o) {
        // The engine and the verifier remember what they have read. Starting anew, no way of asking profits from the one before.
        let verifier = verifier()?;
        let (engine, clock) = fresh(Models {
            verifier,
            ..models.clone()
        })?;
        for (q, asked) in p.questions.iter().zip(&mut asked) {
            clock.set(q.at)?;
            let mut input = way.clone();
            input["query"] = q.text.as_str().into();
            asked.push(recall(&engine, &life["episodes"], q.at, input)?);
        }
    }
    let all = p
        .questions
        .iter()
        .zip(asked)
        .map(|(q, found)| json!({"question": q.text, "found": found}));
    let all: Vec<Value> = all.collect();
    let end = p.questions.last().map_or(begin, |q| q.at);
    let (engine, clock) = fresh(models)?;
    clock.set(end)?;
    let kept = kept(&engine, &life["episodes"], end)?;
    let failed = &life["failed"];
    eprintln!(
        "  {}: {} conversations, {failed} failed, {} memories, {:.0} s",
        p.name,
        p.talks.len(),
        kept.len(),
        started.elapsed().as_secs_f64()
    );
    let kept = json!({"passages": kept});
    write_json(
        &answers,
        &json!({"options": options_of(o), "failed": failed, "seconds": life["seconds"], "kept": kept, "answers": all}),
    )
}

/// What an answer depends on besides the store: answers with other options don't belong in one report.
fn options_of(o: &Options) -> Value {
    json!({"learned": o.learn, "checked": !o.unchecked, "ways": ways(o).into_iter().map(|(how, _)| how).collect::<Vec<_>>()})
}

const KEPT: &str = "All that memory holds, without the excerpts of conversations";

fn median(mut all: Vec<f64>) -> f64 {
    all.sort_by(f64::total_cmp);
    all.get(all.len() / 2).copied().unwrap_or(0.0)
}

/// What each way of asking cost.
fn costs(ran: &Ran) -> String {
    let all: Vec<&Answer> = ran.answers.values().flatten().collect();
    let mut out = "\n| | tokens (median) | time (median) |\n| --- | ---: | ---: |\n".to_string();
    // The last one is what memory holds, which nobody asked for.
    for (i, how) in ran.ways.iter().enumerate().take(ran.ways.len() - 1) {
        let of = |f: fn(&Found) -> f64| median(all.iter().map(|a| f(&a.found[i])).collect());
        out += &format!("| {how} | {:.0} | {:.0} ms |\n", of(|f| f.tokens), of(|f| f.ms));
    }
    out
}

/// What a run took, for the report.
struct Ran {
    answers: HashMap<String, Vec<Answer>>,
    /// The ways to ask, and what memory holds, in the order of [`Answer::found`].
    ways: Vec<String>,
    about: String,
}

/// Tells and asks everybody, several at once.
fn run_all(people: &[Person], o: &Options) -> Result<Ran, String> {
    // As a server does: otherwise a pool of the model's library takes every core. Nothing else runs yet.
    std::env::set_var(CANDLE_THREADS_ENV, "1");
    std::fs::create_dir_all(&o.out).map_err(|e| e.to_string())?;
    let embedder = agent_memory_testkit::load_embedder()?.ok_or("the embedder is required (AGENT_MEMORY_MODEL_DIR)")?;
    let (next, broken) = (AtomicUsize::new(0), Mutex::new(None));
    let work = || -> Result<(), String> {
        let models = models(&embedder, o.learn)?;
        while let Some(p) = people.get(next.fetch_add(1, Ordering::Relaxed)) {
            if let Err(e) = ask(p, o, models.clone()) {
                eprintln!("  {}: {e}", p.name);
                *broken.lock().unwrap_or_else(|e| e.into_inner()) = Some(format!("{}: {e}", p.name));
            }
        }
        Ok(())
    };
    std::thread::scope(|s| {
        for _ in 0..o.workers {
            s.spawn(|| {
                if let Err(e) = work() {
                    *broken.lock().unwrap_or_else(|e| e.into_inner()) = Some(e);
                }
            });
        }
    });
    if let Some(e) = broken.into_inner().unwrap_or_else(|e| e.into_inner()) {
        return Err(e);
    }
    eprintln!("  {:.0} s of processor time in this run", cpu());
    let (mut answers, mut failed, mut questions) = (HashMap::new(), 0, 0);
    for p in people {
        let v = read_json(&o.out.join(format!("{}.json", p.name)))?;
        failed += v["failed"].as_u64().unwrap_or(0);
        let kept = Arc::new(found(&v["kept"]));
        let all: Vec<Answer> = list(&v["answers"])
            .map(|a| Answer {
                question: text(&a["question"]),
                found: list(&a["found"]).map(|f| Arc::new(found(f))).chain([kept.clone()]).collect(),
            })
            .collect();
        let same = all.iter().map(|a| &a.question).eq(p.questions.iter().map(|q| &q.text));
        if !same || v["options"] != options_of(o) {
            return Err(format!("{} was asked otherwise: use --ask-again or another --out", p.name));
        }
        questions += all.len();
        answers.insert(p.name.clone(), all);
    }
    let about = format!(
        "{} people, {} conversations, {questions} questions. {}{}. {failed} conversations or messages could not be read.",
        people.len(),
        people.iter().map(|p| p.talks.len()).sum::<usize>(),
        if o.learn {
            "Learned in the background"
        } else {
            "Messages saved as they are"
        },
        if o.unchecked { ", answers not checked" } else { "" },
    );
    let ways = ways(o).into_iter().map(|(how, _)| how).chain([KEPT.to_string()]).collect();
    Ok(Ran { answers, ways, about })
}

/// Mean of shares, as a percentage; nothing when there was nothing to count.
#[derive(Default, Clone, Copy)]
struct Mean(f64, usize);

impl Mean {
    fn add(&mut self, share: f64) {
        self.0 += share;
        self.1 += 1;
    }

    fn show(self) -> String {
        match self.1 {
            0 => "–".into(),
            n => format!("{:.0} %", 100.0 * self.0 / n as f64),
        }
    }
}

/// The start of a day like `2025-06-01` or `March-15-2024`.
fn date(s: &str) -> Option<i64> {
    const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
    let [a, b, c] = s.trim().split('-').collect::<Vec<_>>().try_into().ok()?;
    let (y, m, d): (i64, u32, u32) = match a.parse() {
        Ok(y) => (y, b.parse().ok()?, c.parse().ok()?),
        Err(_) => {
            let short = a.get(..3)?.to_ascii_lowercase();
            let m = MONTHS.iter().position(|m| *m == short)? as u32 + 1;
            (c.parse().ok()?, m, b.parse().ok()?)
        }
    };
    Some(days_from_civil(y, m, d) * DAY)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_in_both_forms() {
        assert_eq!(date("1970-01-02"), Some(DAY));
        assert_eq!(date("2024-03-15"), date("March-15-2024"));
        assert_eq!(date("2025-01-01").zip(date("2024-12-31")).map(|(a, b)| a - b), Some(DAY));
        assert_eq!(date(""), None);
    }

    #[test]
    fn ways_to_ask() {
        assert_eq!(way("50:4000"), Some((50, 4_000, None)));
        assert_eq!(way("50:4000:0.1"), Some((50, 4_000, Some(0.1))));
        assert!(["", "50", "50:x", "50:1:2:3"].iter().all(|s| way(s).is_none()));
    }

    #[test]
    fn a_marked_sentence_is_a_passage_of_its_own() {
        let said = "Hi! [over since 2024-03-15, see m-1: I live in Graz [AT].] I like tea. [over since 2024-03-16: I own a c]...";
        let all = parts(json!({"text": said, "ended": false}));
        let texts: Vec<&str> = all.iter().filter_map(|p| p["text"].as_str()).collect();
        assert_eq!(texts, ["Hi! […] I like tea. […]...", "I live in Graz [AT].", "I own a c"]);
        assert_eq!(all.iter().map(|p| p["ended"] == true).collect::<Vec<_>>(), [false, true, true]);
        assert_eq!(
            parts(json!({"text": "I like tea [green]."})),
            [json!({"text": "I like tea [green]."})]
        );
    }

    #[test]
    fn a_passage_comes_from_its_session_and_its_episodes() {
        let episodes = json!({"e-1": 4, "e-2": 7});
        let m = json!({"text": "t", "session": "talk-7", "valid_to": "2024-03-15T00:00:00Z",
            "evidence": [{"episode": "e-1"}, {"episode": "e-2"}, {"episode": "e-9"}]});
        let day = date("2024-03-15").unwrap_or(0);
        assert_eq!(passage("memories", &m, &episodes, day)["from"], json!([4, 7]));
        assert_eq!(passage("memories", &m, &episodes, day)["ended"], true);
        assert_eq!(passage("memories", &m, &episodes, day - 1)["ended"], false);
        let excerpt = json!({"text": "t", "episode": "e-1"});
        assert_eq!(passage("evidence", &excerpt, &episodes, day)["from"], json!([4]));
    }

    #[test]
    fn answers_with_other_options_are_told_apart() {
        let of = |more: &[&str]| {
            let all: Vec<String> = ["--data", "d", "--out", "o"].iter().chain(more).map(|s| s.to_string()).collect();
            options(all.iter(), "usage", "part").map(|o| options_of(&o))
        };
        let plain = of(&[]);
        assert!(plain.is_ok() && plain == of(&["--workers", "4", "--limit", "2", "--ask-again"]));
        for other in [&["--raw"][..], &["--unchecked"], &["--recalls", "50:4000"]] {
            assert!(of(other).is_ok() && of(other) != plain);
        }
    }

    #[test]
    fn a_kept_folder_replaces_what_was_there() {
        let dir = std::env::temp_dir().join(format!("talks-kept-{}", std::process::id()));
        let (from, to) = (dir.join("person"), dir.join("person.kept"));
        std::fs::create_dir_all(from.join("agents")).unwrap();
        std::fs::write(from.join("agents/store.db"), "new").unwrap();
        std::fs::create_dir_all(&to).unwrap();
        std::fs::write(to.join("left-over"), "old").unwrap();
        replace(&from, &to).unwrap();
        assert_eq!(std::fs::read_to_string(to.join("agents/store.db")).unwrap(), "new");
        assert!(!to.join("left-over").exists() && from.join("agents/store.db").is_file());
        assert!(!beside(&to, "old").exists() && !beside(&to, "half").exists());
        // Cut off after the old folder was moved away and before the new one had its name.
        std::fs::rename(&to, beside(&to, "old")).unwrap();
        mend(&to);
        assert_eq!(std::fs::read_to_string(to.join("agents/store.db")).unwrap(), "new");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn long_messages_are_cut_between_words() {
        let long = "wörter und mehr ".repeat(400);
        let cut = pieces(&long);
        assert!(cut.len() > 1 && cut.iter().all(|p| p.len() <= PIECE));
        assert_eq!(cut.join(" "), long.trim());
        assert_eq!(pieces(&"x".repeat(PIECE + 1)).len(), 2);
        assert!(pieces("  ").is_empty());
    }
}
