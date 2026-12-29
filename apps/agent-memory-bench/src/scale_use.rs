//! The second half of `agent-memory-bench scale` (`--messages <n>`): the 1M store as an agent in use
//! has it, with the conversations its memories came from. The first half holds memories only, which is
//! what every run before v2.2 measured; its rows stay comparable. Here:
//!
//! - **recall** with the captured messages in the store, without and with the answer check
//!   (`verify_on_read`), and how often the check is skipped for lack of time; then by several clients at once,
//!   each asking its next question as soon as it has an answer;
//! - **saving**: `Remember` and `Capture` to their durable acknowledgement, and the background work
//!   of one memory until it is encoded, linked and consolidated, on a copy of the store;
//! - **startup**: a fresh process to its first full answer, from a cold and a warm page cache;
//! - **memory use** of that process, after its first answer and after the questions.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;

use agent_memory_core::model::enums::Trust;
use agent_memory_core::ports::{Embedder, IdSource, SeqIds};
use agent_memory_core::storage::*;
use agent_memory_core::{pipeline, Caller, Engine, EngineConfig};
use serde_json::{json, Value};

use crate::corpus::jsonl;
use crate::scale::{ask, cpu_ms, engine_with, ms, questions, recalls, stats, unchecked, walk, Options, Timed, AGENT, BATCH, RECALL_HEAD};

/// Messages per captured conversation.
pub(crate) const PER_EPISODE: usize = 10;
/// Memories saved, and conversations captured.
const SAVES: usize = 200;
const CAPTURES: usize = 100;

/// Stores `texts` as captured conversations of [`PER_EPISODE`] messages.
pub(crate) fn put_messages(store: &dyn Store, texts: &[String]) -> Result<(), String> {
    let ids = SeqIds::new(6);
    for (b, batch) in texts.chunks(BATCH).enumerate() {
        let mut w = store.write(WriteOpts { background: true }).map_err(|e| e.to_string())?;
        for (i, said) in batch.chunks(PER_EPISODE).enumerate() {
            let id = ids.uuid_v7(1_000);
            let at = 1_000 + (b * BATCH + i * PER_EPISODE) as i64;
            let episode = Episode {
                rid: EpisodeRid(0),
                id,
                r#ref: format!("e-{}", id.tail10()),
                session: None,
                trajectory: None,
                created_by: "dev_scale".into(),
                min_trust: Trust::Person,
                bytes: said.iter().map(|m| m.len() as u64).sum(),
                occurred_at: at,
                recorded_at: at,
                state: EpisodeState::Done,
                extracted_at: Some(at),
            };
            let messages = said
                .iter()
                .enumerate()
                .map(|(seq, text)| EpisodeMessage {
                    seq: seq as u32,
                    role: if seq % 2 == 0 { "user" } else { "assistant" }.into(),
                    source: if seq % 2 == 0 { Trust::Person } else { Trust::Agent },
                    name: None,
                    text: text.clone(),
                    memories: vec![],
                    injected: false,
                })
                .collect();
            w.put_episode(&NewEpisode { episode, messages }).map_err(|e| e.to_string())?;
        }
        w.commit().map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The memories' own sentences as messages: what the agent heard is about as much text as what it
/// kept.
fn add_messages(o: &Options, texts: &[String], out: &mut String) -> Result<(), String> {
    let marker = o.root.join(format!("messages-{}", o.messages));
    if marker.exists() {
        return Ok(());
    }
    let t = Instant::now();
    let eng = engine_with(&o.root, None, unchecked())?;
    let store = eng.store(AGENT).map_err(|e| e.to_string())?.ok_or("no store")?;
    let texts = &texts[..o.messages.min(texts.len())];
    put_messages(store.as_ref(), texts)?;
    drop(store);
    drop(eng);
    out.push_str(&format!(
        "\n- {} captured messages added in {:.0} s\n",
        texts.len(),
        t.elapsed().as_secs_f64()
    ));
    std::fs::write(marker, "ok").map_err(|e| e.to_string())
}

fn open(root: &Path, embedder: &Arc<dyn Embedder>, check: bool, deadline_ms: Option<u64>) -> Result<Engine, String> {
    let mut config = EngineConfig::default();
    config.recall.verify_on_read = check;
    config.recall.deadline_ms = deadline_ms.unwrap_or(config.recall.deadline_ms);
    let eng = engine_with(root, Some(embedder.clone()), config)?;
    Ok(match agent_memory_testkit::load_verifier()? {
        Some(v) => eng.with_verifier(v),
        None => eng,
    })
}

/// The rows of recall alone (`--recall-only`), on the store that an earlier run built.
pub(crate) fn recall_only(o: &Options) -> Result<(), String> {
    if !o.root.join(format!("messages-{}", o.messages)).exists() {
        return Err("--recall-only needs a store that an earlier run built with --messages".into());
    }
    let embedder = agent_memory_testkit::load_embedder()?.ok_or("the model is required (AGENT_MEMORY_MODEL_DIR)")?;
    let (mut out, mut answers) = (String::new(), String::new());
    recall_rows(o, &questions(o)?, &embedder, &mut out, &mut Vec::new(), &mut answers)?;
    print!("{out}");
    match &o.answers {
        Some(p) => std::fs::write(p, &answers).map_err(|e| e.to_string()),
        None => Ok(()),
    }
}

fn recall_rows(
    o: &Options,
    nq: &[String],
    embedder: &Arc<dyn Embedder>,
    out: &mut String,
    gates: &mut Vec<(String, String, bool)>,
    answers: &mut String,
) -> Result<(), String> {
    // With their question mark: that is what sends a question to the answer check.
    let asked: Vec<String> = nq.iter().map(|q| format!("{q}?")).collect();
    let checks = std::env::var_os("AGENT_MEMORY_VERIFIER_DIR").is_some();
    out.push_str(&format!("\nWith {} captured messages in the store:\n\n{RECALL_HEAD}", o.messages));
    for (name, check) in [("with messages, no answer check", false), ("with messages, answer check", true)] {
        if check && !checks {
            continue;
        }
        let eng = open(&o.root, embedder, check, o.deadline_ms)?;
        let t = recalls(&eng, &asked, &json!({}))?;
        out.push_str(&t.rows(name));
        t.keep_answers(name, answers);
        let p95 = stats(t.ms).1;
        gates.push((format!("recall, {name}"), format!("p95 {p95:.1} ms (<= 100)"), p95 <= 100.0));
        for &clients in &o.clients {
            // A fresh engine, which remembers no question.
            let eng = open(&o.root, embedder, check, o.deadline_ms)?;
            let (t, refused) = crowd(&eng, &asked, clients)?;
            out.push_str(&t.rows(&format!("{name}, {clients} clients at once ({refused} calls refused)")));
        }
    }
    Ok(())
}

pub(crate) fn measure(
    o: &Options,
    texts: &[String],
    nq: &[String],
    embedder: &Arc<dyn Embedder>,
    out: &mut String,
    gates: &mut Vec<(String, String, bool)>,
    answers: &mut String,
) -> Result<(), String> {
    add_messages(o, texts, out)?;
    recall_rows(o, nq, embedder, out, gates, answers)?;
    saving(o, embedder, out)?;
    startup(o, out)
}

/// Several clients share `qs`. Each one's answers are left out: their order says nothing. Also counts the
/// calls that the store refused as busy; their times are left out.
fn crowd(eng: &Engine, qs: &[String], clients: usize) -> Result<(Timed, usize), String> {
    let none = json!({});
    for q in qs.iter().take(5) {
        ask(eng, q, &none)?;
    }
    let cpu = cpu_ms();
    let next = AtomicUsize::new(5);
    let client = || -> Result<Vec<_>, String> {
        let mine = std::iter::from_fn(|| qs.get(next.fetch_add(1, Ordering::Relaxed)));
        mine.map(|q| match ask(eng, q, &none) {
            Err(e) if e.contains("code: Busy") => Ok(None),
            other => other.map(Some),
        })
        .collect()
    };
    let calls = std::thread::scope(|s| {
        let threads: Vec<_> = (0..clients).map(|_| s.spawn(client)).collect();
        let mut calls = Vec::new();
        for t in threads {
            calls.extend(t.join().map_err(|_| "a client panicked")??);
        }
        Ok::<_, String>(calls)
    })?;
    let asked = calls.len();
    let calls: Vec<_> = calls.into_iter().flatten().collect();
    let timed = Timed {
        ms: calls.iter().map(|c| c.0).collect(),
        late: calls.iter().filter(|c| c.1).count(),
        unchecked: calls.iter().filter(|c| c.2).count(),
        branches: Vec::new(),
        answers: Vec::new(),
        cpu: cpu_ms() - cpu,
    };
    Ok((timed, asked - calls.len()))
}

fn call(eng: &Engine, method: &str, input: Value) -> Result<f64, String> {
    let body = json!({"meta": {"agent": AGENT}, "input": input}).to_string();
    let t = Instant::now();
    let r = eng.handle_json(&Caller::agent(AGENT, "dev_scale"), method, &body);
    let took = ms(t.elapsed());
    if r.ok() {
        Ok(took)
    } else {
        Err(format!("{method}: {:?}", r.raw().error))
    }
}

/// Saves on a copy, so that every run measures the same store.
fn saving(o: &Options, embedder: &Arc<dyn Embedder>, out: &mut String) -> Result<(), String> {
    let copy = o.root.with_extension("saves");
    let _ = std::fs::remove_dir_all(&copy);
    for f in walk(&o.root) {
        let to = copy.join(f.strip_prefix(&o.root).map_err(|e| e.to_string())?);
        std::fs::create_dir_all(to.parent().ok_or("no parent")?).map_err(|e| e.to_string())?;
        std::fs::copy(&f, &to).map_err(|e| e.to_string())?;
    }
    // Sentences that are in no store: the scale set's held-out queries.
    let new: Vec<String> = jsonl(&o.corpora.join("wiki/queries.jsonl"))?
        .iter()
        .filter_map(|r| r.get("text").and_then(Value::as_str).map(str::to_string))
        .collect();
    let agent = AgentId::from(AGENT);
    let eng = open(&copy, embedder, false, None)?;
    let work = |eng: &Engine| pipeline::run_pending(eng, &agent, true).map_err(|e| e.to_string());
    work(&eng)?;
    call(&eng, "Recall", json!({"query": "warm the code index"}))?;
    let (mut ack, mut background, mut capture) = (Vec::new(), Vec::new(), Vec::new());
    for text in new.iter().take(SAVES) {
        ack.push(call(&eng, "Remember", json!({"text": text}))?);
        let t = Instant::now();
        work(&eng)?;
        background.push(ms(t.elapsed()));
    }
    for said in new[SAVES..].chunks(4).take(CAPTURES) {
        let messages: Vec<Value> = said
            .iter()
            .enumerate()
            .map(|(i, text)| json!({"role": if i % 2 == 0 { "user" } else { "assistant" }, "text": text}))
            .collect();
        capture.push(call(&eng, "Capture", json!({"events": [{"episode": {"messages": messages}}]}))?);
    }
    out.push_str("\n| saving | calls | p50 ms | p95 ms | p99 ms |\n| --- | ---: | ---: | ---: | ---: |\n");
    for (name, v) in [
        ("Remember, to its acknowledgement", ack),
        ("background work of one memory", background),
        ("Capture of 4 messages, to its acknowledgement", capture),
    ] {
        let n = v.len();
        let (p50, p95, p99) = stats(v);
        out.push_str(&format!("| {name} | {n} | {p50:.1} | {p95:.1} | {p99:.1} |\n"));
    }
    drop(eng);
    std::fs::remove_dir_all(&copy).map_err(|e| e.to_string())
}

/// `VmRSS` or `VmHWM` of this process, in MiB.
pub(crate) fn memory(field: &str) -> f64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status.lines().find_map(|l| l.strip_prefix(field)).unwrap_or_default();
    let kib = line
        .trim_start_matches(':')
        .trim()
        .split(' ')
        .next()
        .and_then(|n| n.parse::<f64>().ok());
    kib.unwrap_or(0.0) / 1024.0
}

/// A child process per row: this one's memory still holds what the bench read.
fn startup(o: &Options, out: &mut String) -> Result<(), String> {
    out.push_str("\n| a fresh process | store open, ms | first answer, ms | second answer, ms | MiB after the first | MiB after 100 questions | peak MiB |\n| --- | ---: | ---: | ---: | ---: | ---: | ---: |\n");
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    for (name, cold) in [("cold page cache", true), ("warm page cache", false)] {
        if cold {
            for f in walk(&o.root) {
                agent_memory_platform::fadvise_dontneed(&f);
            }
        }
        let r = std::process::Command::new(&exe)
            .args(["scale-start".as_ref(), o.root.as_os_str(), o.corpora.as_os_str()])
            .output()
            .map_err(|e| e.to_string())?;
        if !r.status.success() {
            return Err(format!("scale-start: {}", String::from_utf8_lossy(&r.stderr)));
        }
        out.push_str(&format!("| {name} | {} |\n", String::from_utf8_lossy(&r.stdout).trim()));
    }
    Ok(())
}

/// `scale-start <root> <corpora>`: the child of [`startup`]; prints the row's cells. The embedder is
/// loaded before the clock starts, and no verifier is.
pub(crate) fn start(mut it: std::slice::Iter<'_, String>) -> Result<(), String> {
    let (Some(root), Some(corpora)) = (it.next(), it.next()) else {
        return Err("scale-start <root> <corpora>".into());
    };
    let embedder = agent_memory_testkit::load_embedder()?.ok_or("the model is required (AGENT_MEMORY_MODEL_DIR)")?;
    let nq: Vec<String> = jsonl(&Path::new(corpora).join("nq/queries.jsonl"))?
        .iter()
        .filter_map(|q| q.get("text").and_then(Value::as_str).map(str::to_string))
        .take(102)
        .collect();
    let t = Instant::now();
    let eng = engine_with(Path::new(root), Some(embedder), unchecked())?;
    eng.store(AGENT).map_err(|e| e.to_string())?.ok_or("no store")?;
    let opened = ms(t.elapsed());
    let ask = |q: &String| call(&eng, "Recall", json!({"query": q}));
    let (first, second) = (ask(&nq[0])?, ask(&nq[1])?);
    let after_first = memory("VmRSS");
    for q in &nq[2..] {
        ask(q)?;
    }
    println!(
        "{opened:.0} | {first:.0} | {second:.0} | {after_first:.0} | {:.0} | {:.0}",
        memory("VmRSS"),
        memory("VmHWM")
    );
    Ok(())
}
