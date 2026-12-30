//! Lives the life: every day the agent talks, saves notes, asks its memory and leaves the background work
//! to do what a server does, on a clock that jumps from one event to the next.

use std::path::Path;
use std::sync::Arc;

use agent_memory_core::pipeline::{distill, run_pending};
use agent_memory_core::ports::{Embedder, MemoryCurator, SeqIds, Verifier, VirtualClock};
use agent_memory_core::{Caller, Engine, EngineConfig};
use serde_json::{json, Value};

use super::talk::*;
use super::words::*;
use super::world::*;

pub const AGENT: &str = "agt_years";
const MINUTE: i64 = 60_000;
/// New threads on a working day: about 200 in three years.
const THREADS: f64 = 0.256;
/// Conversations and notes on a working day.
const TALKS: f64 = 2.0;
const NOTES_A_DAY: f64 = 4.0;
/// The share of the conversations that are long turns of the agent.
const LONG: f64 = 0.125;

/// The models that a server with the recommended setup loads.
#[derive(Clone)]
pub struct Models {
    pub embedder: Arc<dyn Embedder>,
    pub verifier: Arc<dyn Verifier>,
    pub curator: Option<Arc<dyn MemoryCurator>>,
}

/// Processor time of this process so far, all threads, in seconds.
pub fn cpu() -> f64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    // The name in parentheses may hold spaces. After it, user and system time are fields 12 and 13, in
    // hundredths of a second on every Linux.
    let after = stat.rsplit(')').next().unwrap_or_default();
    let ticks: f64 = after
        .split_whitespace()
        .skip(11)
        .take(2)
        .filter_map(|t| t.parse::<f64>().ok())
        .sum();
    ticks / 100.0
}

/// Facts that the agent saves on a working day, beside its notes; counted in lives of three years.
const FACTS_A_DAY: f64 = 2.2;

/// Seconds of processor time that a working day like those of the life takes at the measured costs.
pub fn a_day(measured: &Value) -> f64 {
    let cost = |path: &str| measured.pointer(path).and_then(Value::as_f64).unwrap_or(0.0);
    // A server lets the curator go after a quarter of an hour without work, so each conversation loads it.
    let talk = cost("/work/curator_load_cpu_s") + (1.0 - LONG) * cost("/work/short_talk_cpu_s") + LONG * cost("/work/long_talk_cpu_s");
    // One Recall for each conversation.
    let recall = cost("/recall/cpu_ms") / 1_000.0;
    let saves = (NOTES_A_DAY + FACTS_A_DAY) * cost("/work/save_cpu_ms") / 1_000.0;
    TALKS * (talk + recall) + saves + cost("/upkeep_cpu_s_per_day")
}

/// An agent's engine on `root`, set up as the deployment guide's profile B: Recall checks its answers, and
/// conversations are learned from in the background. Without `checked`, Recall leaves the check out.
pub fn open(root: &Path, clock: Arc<VirtualClock>, ids: u64, models: Models, checked: bool) -> Result<Engine, String> {
    let mut cfg = agent_memory_store_sqlite::SqliteConfig::new(root.to_path_buf());
    cfg.durability = agent_memory_store_sqlite::Durability::Normal;
    let backend = agent_memory_store_sqlite::SqliteBackend::open(cfg).map_err(|e| e.to_string())?;
    let mut config = EngineConfig {
        extract_jobs: true,
        ..EngineConfig::default()
    };
    config.recall.verify_on_read = checked;
    let engine = Engine::open(config, Arc::new(backend), clock, Arc::new(SeqIds::new(ids)))
        .with_embedder(models.embedder)
        .with_verifier(models.verifier);
    Ok(match models.curator {
        Some(c) => engine.with_curator(c),
        None => engine,
    })
}

/// One call of the agent, as its data and the metadata of the reply.
pub fn call(engine: &Engine, session: &Value, method: &str, input: Value) -> Result<Value, String> {
    let caller = match method {
        "AgentCreate" => Caller::admin("adm_years"),
        _ => Caller::agent(AGENT, "dev_years"),
    };
    let meta = match method {
        "AgentCreate" => json!({}),
        // Long enough for every check, so that answers don't depend on the machine.
        "Recall" => json!({"agent": AGENT, "session": session, "deadline_ms": 5_000, "render": "text"}),
        _ => json!({"agent": AGENT, "session": session}),
    };
    let body = json!({"meta": meta, "input": input}).to_string();
    let reply = engine.handle_json(&caller, method, &body);
    if !reply.ok() {
        let start: String = body.chars().take(300).collect();
        return Err(format!("{method}: {:?} for {start}", reply.raw().error));
    }
    Ok(reply.to_amp_json().to_value())
}

/// All background work of the agent until nothing is left. Returns how many conversations could not be read.
pub fn settle(engine: &Engine) -> Result<u64, String> {
    let agent = AGENT.to_string();
    let run = || run_pending(engine, &agent, true).map_err(|e| e.to_string());
    run()?;
    let mut failed = 0;
    loop {
        let round = distill::run_round(engine, &agent, 1).map_err(|e| e.to_string())?;
        if let Some(e) = round.broken {
            return Err(format!("learning broke off: {e}"));
        }
        failed += round.failed;
        if round.jobs == 0 {
            return Ok(failed);
        }
        run()?;
    }
}

/// The sentences of the day that nobody asks about.
pub fn small(text: &str, day: Day, rng: &mut Rng) -> String {
    // About as many as the agent has heard of by then.
    let known = |all: &[&'static str], rng: &mut Rng| {
        let n = all.len().div_ceil(3) + (all.len() * day.min(1_000) as usize) * 2 / 3_000;
        all[rng.below(n.min(all.len()))]
    };
    text.replace("{p}", known(PROJECTS, rng))
        .replace("{c}", known(CUSTOMERS, rng))
        .replace("{h}", known(SERVERS, rng))
        .replace("{w}", known(PEOPLE, rng))
        .replace("{n}", &(1_000 + rng.below(8_999)).to_string())
        .replace("{x}", rng.pick(CAUSES))
        .replace("{y}", rng.pick(WORKS))
}

fn said(role: &str, text: String) -> Value {
    json!({"role": role, "text": text})
}

/// A sentence worth keeping, and who says it if that is not the user.
pub type Said<'a> = (&'a str, Option<&'a str>);

/// A conversation that also tells `facts`. A long one is an agent's turn with reports and tool output.
pub fn talk(facts: &[Said], long: bool, day: Day, rng: &mut Rng) -> Vec<Value> {
    let mut out = Vec::new();
    let chat = |out: &mut Vec<Value>, rng: &mut Rng| {
        let (user, agent) = rng.pick(TALK);
        // Both sides speak of the same things.
        let both = small(&format!("{user}\n{agent}"), day, rng);
        let (user, agent) = both.split_once('\n').unwrap_or((&both, ""));
        out.push(said("user", user.to_string()));
        if long {
            let log = (0..40).map(|_| small("{h} worker {n}: {x} while running {y} of {p}", day, rng));
            out.push(said("tool", log.collect::<Vec<_>>().join("\n")));
            let report = (0..3).map(|_| small(rng.pick(NOTES).1, day, rng));
            out.push(said("assistant", format!("{agent} {}", report.collect::<Vec<_>>().join(" "))));
        } else {
            out.push(said("assistant", agent.to_string()));
        }
    };
    chat(&mut out, rng);
    for (fact, who) in facts {
        let mut message = said("user", format!("{} {fact}", rng.pick(BY_THE_WAY)));
        if let Some(name) = who {
            message["author"] = json!({"name": name, "kind": "person"});
        }
        out.push(message);
        out.push(said("assistant", "Good to know, thanks.".into()));
    }
    chat(&mut out, rng);
    out
}

pub fn main_thread() -> Value {
    json!({"id": "main", "kind": "main", "title": "Main conversation"})
}

fn forked(n: usize) -> Value {
    json!({"id": format!("thread-{n}"), "kind": "thread", "title": format!("Side topic {n}"), "fork_of": {"session": "main"}})
}

/// The state of a life between two days.
pub struct Life<'a> {
    world: &'a World,
    engine: &'a Engine,
    clock: Arc<VirtualClock>,
    /// How many times as many notes and conversations without facts as usual.
    pace: f64,
    /// The thread that is open, whether something was said in it, and how many there were.
    thread: Option<(usize, bool)>,
    pub threads: usize,
    /// The last conversation in the main thread, which a new thread copies.
    last: Vec<Value>,
    pub conversations: usize,
    /// Memories that the agent saved itself.
    pub saved: usize,
    /// Conversations that the curator could not read.
    pub failed: u64,
}

impl<'a> Life<'a> {
    pub fn begin(world: &'a World, engine: &'a Engine, clock: Arc<VirtualClock>, pace: f64) -> Result<Self, String> {
        call(
            engine,
            &Value::Null,
            "AgentCreate",
            json!({"agent_id": AGENT, "display_name": "Years"}),
        )?;
        Ok(Life {
            world,
            engine,
            clock,
            pace,
            thread: None,
            threads: 0,
            last: Vec::new(),
            conversations: 0,
            saved: 0,
            failed: 0,
        })
    }

    fn pass(&self, minutes: i64) -> Result<(), String> {
        self.clock.advance(minutes * MINUTE)
    }

    fn work(&mut self) -> Result<(), String> {
        self.failed += settle(self.engine)?;
        self.upkeep()
    }

    /// The server's scheduled tasks that are due by now.
    fn upkeep(&mut self) -> Result<(), String> {
        let ran = self.engine.scheduler().run_due();
        match ran.into_iter().find_map(|r| r.error.map(|e| format!("{}: {e}", r.name))) {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    fn save(&mut self, session: &Value, input: Value) -> Result<(), String> {
        call(self.engine, session, "Remember", input)?;
        self.saved += 1;
        Ok(())
    }

    /// Lives one day, until midnight.
    pub fn day(&mut self, day: Day) -> Result<(), String> {
        let midnight = T0 + day * DAY_MS;
        self.clock.set(midnight + 8 * 60 * MINUTE)?;
        if day.rem_euclid(7) < 5 {
            self.working_day(day)?;
        }
        self.clock.set(midnight + DAY_MS - MINUTE)?;
        self.work()
    }

    fn working_day(&mut self, day: Day) -> Result<(), String> {
        let rng = &mut Rng::of(self.world.seed, &format!("day {day}"));
        let world = self.world;
        let today = world
            .facts
            .iter()
            .flat_map(|f| f.told.iter().filter(|t| t.day == day).map(move |t| (f, t)));
        let (talked, saved): (Vec<_>, Vec<_>) = today.partition(|(_, t)| t.door == Door::Talk);
        let who = |f: &'a Fact| (f.class == Class::Oneself).then_some(f.subject.as_str());
        let mut heard: Vec<Said> = talked.iter().map(|(f, t)| (t.text.as_str(), who(f))).collect();
        heard.extend(world.secrets.iter().filter(|s| s.told == day).map(|s| (s.text.as_str(), None)));
        if rng.chance(THREADS) {
            self.threads += 1;
            self.thread = Some((self.threads, false));
        }

        // Conversations, each with its share of what is told today.
        let talks = ((TALKS * self.pace) as usize).max(1);
        for i in 0..talks {
            let facts: Vec<Said> = heard.iter().skip(i).step_by(talks).copied().collect();
            let mut messages = talk(&facts, rng.chance(LONG), day, rng);
            let session = match &mut self.thread {
                Some((n, begun)) if rng.chance(0.4) => {
                    if !*begun {
                        // A fork starts with a copy of what was said in the main conversation.
                        let new = std::mem::replace(&mut messages, self.last.clone());
                        messages.extend(new);
                        *begun = true;
                    }
                    forked(*n)
                }
                _ => {
                    self.last = messages.clone();
                    main_thread()
                }
            };
            self.ask(&session, day, rng)?;
            let input = json!({"events": [{"episode": {"messages": messages}}]});
            call(self.engine, &session, "Capture", input)?;
            self.conversations += 1;
            self.pass(45)?;
            self.work()?;
        }

        // What the agent saves itself, between its notes on the day's work.
        let notes = (NOTES_A_DAY * self.pace) as usize;
        for i in 0..notes.max(saved.len()) {
            if let Some((fact, telling)) = saved.get(i) {
                let mut input = json!({"kind": fact.kind, "text": telling.text});
                if fact.class == Class::Instruction {
                    input["text"] = format!("{OWNER}'s instruction: {}", telling.text).into();
                }
                if rng.chance(0.6) && !fact.subject.is_empty() {
                    input["about"] = json!([fact.subject]);
                    // As a careful host does, so that memory can tell who is meant when somebody says "I".
                    if PEOPLE.contains(&fact.subject.as_str()) {
                        input["entity_kinds"] = json!({ &fact.subject: "person" });
                    }
                }
                if let Some(until) = telling.until.filter(|_| rng.chance(0.5)) {
                    input["valid_to"] = iso(until + 1).into();
                }
                self.save(&main_thread(), input)?;
            }
            if i < notes {
                let (kind, text) = rng.pick(NOTES);
                self.save(&main_thread(), json!({"kind": kind, "text": small(text, day, rng)}))?;
            }
            self.pass(20)?;
        }
        for s in &world.secrets {
            if s.told == day {
                self.save(&main_thread(), json!({"text": s.text}))?;
            }
            if s.forgotten == day {
                self.forget(&s.word)?;
            }
        }
        self.work()
    }

    /// The agent asks for something that it was told before, as its work needs it.
    fn ask(&mut self, session: &Value, day: Day, rng: &mut Rng) -> Result<(), String> {
        let known = |f: &&Fact| f.told[0].day < day;
        let facts: Vec<&Fact> = self.world.facts.iter().filter(known).collect();
        if facts.is_empty() {
            return Ok(());
        }
        call(self.engine, session, "Recall", json!({"query": rng.pick(&facts).question}))?;
        Ok(())
    }

    /// Everything the agent can do when it is told to forget: it looks up the memories that hold the word
    /// and has them deleted.
    fn forget(&mut self, word: &str) -> Result<(), String> {
        let session = main_thread();
        let found = call(self.engine, &session, "List", json!({"text": word, "mode": "timeline"}))?;
        let refs: Vec<&Value> = found["data"]["memories"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|m| &m["ref"])
            .collect();
        if refs.is_empty() {
            return Err(format!("nothing to forget: no memory holds {word}: {found}"));
        }
        call(
            self.engine,
            &session,
            "Forget",
            json!({"refs": {"refs": refs}, "purge": true, "reason": "asked to"}),
        )?;
        Ok(())
    }
}

/// Midnight at the start of `day`, as the protocol writes times.
pub fn iso(day: Day) -> String {
    let words = date(day);
    let mut parts = words.split(' ');
    let (d, m, y) = (parts.next(), parts.next(), parts.next());
    let month = m.and_then(|m| MONTHS.iter().position(|(name, _)| *name == m)).unwrap_or(0) + 1;
    format!("{}-{month:02}-{:0>2}T00:00:00Z", y.unwrap_or_default(), d.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    #[test]
    fn times_are_written_as_the_protocol_wants_them() {
        assert_eq!(iso(0), "2027-01-04T00:00:00Z");
        assert_eq!(iso(361), "2027-12-31T00:00:00Z");
    }

    #[test]
    fn processor_time_is_counted() {
        let before = cpu();
        let started = Instant::now();
        while started.elapsed().as_millis() < 100 {
            std::hint::black_box(0);
        }
        assert!((0.05..5.0).contains(&(cpu() - before)));
    }

    #[test]
    fn talk_holds_its_facts_word_for_word() {
        for long in [false, true] {
            let messages = talk(&[("Ines lives in Graz.", None)], long, 10, &mut Rng::of(1, "t"));
            let hit = |m: &&Value| m["text"].as_str().is_some_and(|t| t.ends_with(" Ines lives in Graz."));
            assert_eq!(messages.iter().filter(hit).count(), 1);
            let open = |m: &Value| m["text"].as_str().is_none_or(|t| t.contains(['{', '}']));
            assert!(!messages.iter().any(open), "something is left to fill in");
        }
    }
}
