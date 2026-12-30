//! Memora (arXiv:2604.20006, Apache 2.0): ten people talk with their assistant for a week, a month or a quarter, and
//! change their minds. For each question the test lists what should be remembered and what no longer holds.
//!
//! What no longer holds is listed with the conversation that ended it. That conversation says so ("I finished that, take
//! it off my list"), and may name the new value too, so finding it is right. Only what was said *before* about the same
//! thing is outdated, and it does no harm if its end comes with it.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::Path;

use serde_json::Value;

use super::words::states;
use super::*;

/// Something that should be in the answer.
struct Wanted {
    thing: String,
    /// The conversation that told it, if the test names it.
    told: Option<usize>,
}

/// Something that must not be in the answer.
struct Over {
    thing: String,
    /// The conversation that ended it; absent for events that have passed.
    ended: Option<usize>,
}

struct Asked {
    /// The task as the test names it, and what it is about.
    task: String,
    about: &'static str,
    wanted: Vec<Wanted>,
    over: Vec<Over>,
}

/// What a recall shows of something that no longer holds.
#[derive(PartialEq, Debug, Clone, Copy)]
enum Past {
    /// Nothing that was said before its end.
    Away,
    /// Together with its end.
    WithEnd,
    /// As if it still held.
    Alone,
}

fn is_there(w: &Wanted, over: &[Over], found: &Found) -> bool {
    let number = w.thing.parse::<f64>().is_ok();
    let ends = |i: &usize| over.iter().any(|o| o.ended == Some(*i) && states(&o.thing, &w.thing));
    found
        .passages
        .iter()
        .filter(|p| !p.ended && states(&p.text, &w.thing))
        .any(|p| match w.told {
            None => true,
            // Said more than once it may be kept from another conversation. A number alone is no proof of that.
            Some(told) => p.from.contains(&told) || !number && !p.from.iter().any(ends),
        })
}

fn past(o: &Over, all: &[Over], found: &Found) -> Past {
    let about = || found.passages.iter().filter(|p| states(&p.text, &o.thing));
    let Some(ended) = o.ended else {
        return if about().next().is_some() { Past::Alone } else { Past::Away };
    };
    let ends = |i: usize| all.iter().any(|a| a.ended == Some(i) && a.thing == o.thing);
    let sayings = || about().filter(|p| !p.ended).flat_map(|p| p.from.iter().copied());
    let Some(last) = sayings().filter(|i| *i < ended && !ends(*i)).max() else {
        return Past::Away;
    };
    let closed = about().any(|p| p.ended) || sayings().any(|i| i > last && ends(i));
    if closed {
        Past::WithEnd
    } else {
        Past::Alone
    }
}

/// What learning made of the things that no longer hold.
#[derive(Default)]
struct Closed {
    things: usize,
    /// Kept as a memory when they were told.
    learned: usize,
    /// None of these memories holds any more.
    closed: usize,
    /// Not closed, but a memory says that it ended.
    end_kept: usize,
}

impl Closed {
    fn count(&mut self, all: &[Over], kept: &Found) {
        for (o, ended) in all.iter().filter_map(|o| Some((o, o.ended?))) {
            let told = || {
                let mine = kept.passages.iter().filter(|p| states(&p.text, &o.thing));
                mine.filter(|p| p.from.iter().any(|i| *i < ended))
            };
            self.things += 1;
            if told().next().is_none() {
                continue;
            }
            self.learned += 1;
            if told().all(|p| p.ended) {
                self.closed += 1;
            } else if past(o, all, kept) == Past::WithEnd {
                self.end_kept += 1;
            }
        }
    }
}

fn place(v: &Value, order: &HashMap<u64, usize>) -> Option<usize> {
    order.get(&v["session_id"].as_u64()?).copied()
}

/// Everything below `v` that names a conversation, with its value.
fn wanted(v: &Value, order: &HashMap<u64, usize>, out: &mut Vec<Wanted>) {
    if let (Some(told), Some(map)) = (place(v, order), v.as_object()) {
        let named = ["value", "item", "amount", "step_count"].iter().find_map(|k| map.get(*k));
        out.extend(named.map(|n| Wanted {
            thing: plain(n),
            told: Some(told),
        }));
        return;
    }
    match v {
        Value::Array(a) => a.iter().for_each(|v| wanted(v, order, out)),
        Value::Object(m) => m.values().for_each(|v| wanted(v, order, out)),
        _ => {}
    }
}

fn plain(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_string)
}

fn about(id: &str) -> &'static str {
    const KINDS: &[(&str, &str)] = &[
        ("activity_todos", "to-do lists"),
        ("activity_calendar", "calendar"),
        ("content_", "documents written together"),
        ("pref_", "preferences"),
        ("activity_", "sums"),
        ("goal_", "goals against sums"),
    ];
    KINDS.iter().find(|(k, _)| id.starts_with(k)).map_or("other", |(_, name)| name)
}

fn question(task: &str, q: &Value, order: &HashMap<u64, usize>) -> Asked {
    let evidence = &q["memory_evidence"];
    let mut all = Vec::new();
    if let Some(parts) = evidence["content_data"].as_object() {
        let things = parts.values().flat_map(|v| match v {
            Value::Array(a) => a.iter().collect(),
            one => vec![one],
        });
        all.extend(things.map(|v| Wanted {
            thing: plain(v),
            told: None,
        }));
    } else {
        wanted(evidence, order, &mut all);
        if let Some(told) = place(&evidence["goal_session"], order) {
            all.push(Wanted {
                thing: plain(&evidence["goal_value"]),
                told: Some(told),
            });
        }
    }
    let past = list(&q["evaluation"]["evaluation_questions"])
        .filter(|e| e["evaluation_type"] == "forgetting_absence")
        .filter_map(|e| e["evaluation_question"].as_str()?.split_once(": "))
        .map(|(_, event)| event.trim_end_matches('?').to_string());
    let over = list(&q["forgetting_evidence"]["forgotten_items"]);
    let over = match about(q["question_id"].as_str().unwrap_or_default()) {
        // Events that have passed are named only in the question for the judge.
        "calendar" => past.map(|thing| Over { thing, ended: None }).collect(),
        _ => over
            .filter(|o| !o["value"].is_null())
            .map(|o| Over {
                thing: plain(&o["value"]),
                ended: place(o, order),
            })
            .collect(),
    };
    // A list names the same thing twice when it was told twice.
    all.sort_by(|a, b| (&a.thing, a.told).cmp(&(&b.thing, b.told)));
    all.dedup_by(|a, b| a.thing == b.thing && a.told == b.told);
    Asked {
        task: task.to_string(),
        about: about(q["question_id"].as_str().unwrap_or_default()),
        wanted: all,
        over,
    }
}

fn load(dir: &Path, name: String, person: &str) -> Result<(Person, Vec<Asked>), String> {
    let mut sessions = Vec::new();
    let folder = dir.join("conversations");
    for f in std::fs::read_dir(&folder).map_err(|e| format!("{}: {e}", folder.display()))? {
        let v = read_json(&f.map_err(|e| e.to_string())?.path())?;
        sessions.push((v["session_id"].as_u64().ok_or("a conversation without its number")?, v));
    }
    sessions.sort_by_key(|(id, _)| *id);
    let order: HashMap<u64, usize> = sessions.iter().enumerate().map(|(i, (id, _))| (*id, i)).collect();
    let days: Vec<i64> = sessions
        .iter()
        .map(|(id, v)| date(v["date"].as_str().unwrap_or_default()).ok_or(format!("conversation {id} without a date")))
        .collect::<Result<_, _>>()?;
    let mut talks = Vec::new();
    for (i, (_, v)) in sessions.iter().enumerate() {
        // Only the day is known: the conversations of a day are spread from 8 to 22 o'clock.
        let first = days.partition_point(|d| *d < days[i]);
        let of_day = days.partition_point(|d| *d <= days[i]) - first;
        let at = days[i] + 8 * 60 * MINUTE + (i - first) as i64 * (14 * 60 * MINUTE / of_day as i64);
        let messages = list(&v["conversation"])
            .filter(|m| m["message"].as_str().is_some_and(|t| !t.trim().is_empty()))
            .map(|m| {
                let user = m["speaker"] != "ai_agent";
                Message {
                    role: if user { "user" } else { "assistant" },
                    text: text(&m["message"]),
                    saved: user,
                }
            })
            .collect();
        talks.push(Talk { at, messages });
    }
    let asked = read_json(&dir.join(format!("evaluation_questions_{person}.json")))?;
    let (mut questions, mut all) = (Vec::new(), Vec::new());
    for (task, qs) in asked["questions"].as_object().into_iter().flatten() {
        for q in list(qs) {
            questions.push(Question {
                at: talks.last().map_or(0, |t| t.at) + 3 * 60 * MINUTE,
                text: text(&q["question"]),
            });
            all.push(question(task, q, &order));
        }
    }
    Ok((Person { name, talks, questions }, all))
}

#[derive(Default, Clone, Copy)]
struct Count {
    questions: usize,
    empty: usize,
    there: Mean,
    away: Mean,
    harmless: Mean,
    fama: Mean,
}

/// Forgetting-aware accuracy of one question as the paper defines it (section 4.2), from shares.
fn fama(there: f64, harmless: f64, wanted: usize, over: usize) -> f64 {
    let weight = over as f64 / (wanted + over).max(1) as f64;
    (there - weight * (1.0 - harmless)).max(0.0)
}

fn count(c: &mut Count, a: &Asked, found: &Found) {
    let share = |n: usize, of: usize| if of == 0 { 1.0 } else { n as f64 / of as f64 };
    c.questions += 1;
    c.empty += usize::from(found.passages.is_empty());
    let there = share(a.wanted.iter().filter(|w| is_there(w, &a.over, found)).count(), a.wanted.len());
    let pasts: Vec<Past> = a.over.iter().map(|o| past(o, &a.over, found)).collect();
    let of = |ok: fn(&Past) -> bool| share(pasts.iter().filter(|p| ok(p)).count(), pasts.len());
    let harmless = of(|p| *p != Past::Alone);
    if !a.wanted.is_empty() {
        c.there.add(there);
    }
    if !a.over.is_empty() {
        c.away.add(of(|p| *p == Past::Away));
        c.harmless.add(harmless);
    }
    c.fama.add(fama(there, harmless, a.wanted.len(), a.over.len()));
}

/// What went wrong, with the texts: for reading on this machine.
fn wrong(name: &str, a: &Asked, q: &Answer, out: &mut String) {
    let lost: Vec<&str> = a
        .wanted
        .iter()
        .filter(|w| !is_there(w, &a.over, q.default()))
        .map(|w| w.thing.as_str())
        .collect();
    let alone: Vec<&Over> = a.over.iter().filter(|o| past(o, &a.over, q.default()) == Past::Alone).collect();
    if lost.is_empty() && alone.is_empty() {
        return;
    }
    let _ = writeln!(out, "{name} · {} · {} [{}]", a.about, q.question, q.default().status);
    if !lost.is_empty() {
        let _ = writeln!(out, "  missing {} of {}: {lost:?}", lost.len(), a.wanted.len());
    }
    for o in alone {
        let _ = writeln!(out, "  outdated: {} (over since conversation {:?})", o.thing, o.ended);
        for p in q.default().passages.iter().filter(|p| states(&p.text, &o.thing)) {
            let _ = writeln!(out, "     {:?} {}", p.from, p.text);
        }
    }
}

/// All questions, then by the test's three tasks, then by what they are about.
fn table(rows: &BTreeMap<(u8, String), Vec<Count>>, ran: &Ran, out: &mut String) {
    for (i, how) in ran.ways.iter().enumerate() {
        let _ = writeln!(
            out,
            "\n{how}:\n\n| | questions | what should be there is there | outdated facts stay away \
             | … or come with their end | FAMA | nothing returned |\n| --- | ---: | ---: | ---: | ---: | ---: | ---: |"
        );
        for ((_, name), c) in rows {
            let c = c.get(i).copied().unwrap_or_default();
            let _ = writeln!(
                out,
                "| {name} | {} | {} | {} | {} | {} | {} |",
                c.questions,
                c.there.show(),
                c.away.show(),
                c.harmless.show(),
                c.fama.show().trim_end_matches(" %"),
                c.empty
            );
        }
    }
}

pub fn run(it: std::slice::Iter<'_, String>, usage: &str) -> Result<(), String> {
    let o = options(it, usage, "weekly")?;
    let (mut people, mut asked) = (Vec::new(), Vec::new());
    for part in &o.parts {
        let dir = o.data.join("data").join(part);
        for person in folders(&dir)?.into_iter().take(o.limit) {
            let (p, a) = load(&dir.join(&person), format!("{part}-{person}"), &person)?;
            people.push(p);
            asked.push(a);
        }
    }
    let Some(ran) = run_all(&people, &o)? else {
        return Ok(());
    };
    let (mut rows, mut errors) = (BTreeMap::new(), String::new());
    let (mut closed, mut todos) = (Closed::default(), Closed::default());
    for (p, asked) in people.iter().zip(&asked) {
        for (a, q) in asked.iter().zip(&ran.answers[&p.name]) {
            for (i, found) in q.found.iter().enumerate() {
                for name in [(0, "all"), (1, a.task.as_str()), (2, a.about)] {
                    let row: &mut Vec<Count> = rows.entry((name.0, name.1.to_string())).or_default();
                    row.resize(q.found.len(), Count::default());
                    count(&mut row[i], a, found);
                }
            }
            let kept = q.found.last().map_or(q.default(), |f| f);
            closed.count(&a.over, kept);
            if a.about == "to-do lists" {
                todos.count(&a.over, kept);
            }
            wrong(&p.name, a, q, &mut errors);
        }
    }
    let mut out = format!("# Memora, {}\n\n{}\n", o.parts.join(", "), ran.about);
    table(&rows, &ran, &mut out);
    out += &costs(&ran);
    let _ = writeln!(
        out,
        "\nOf {} outdated facts {} were learned when they were told. Of these, {} were closed, and for {} more a memory \
         says that they ended.",
        closed.things, closed.learned, closed.closed, closed.end_kept
    );
    let _ = writeln!(
        out,
        "Of {} finished to-dos {} were learned, and {} of these were closed.",
        todos.things, todos.learned, todos.closed
    );
    std::fs::write(o.out.join("wrong.txt"), errors).map_err(|e| e.to_string())?;
    std::fs::write(o.out.join("report.md"), &out).map_err(|e| e.to_string())?;
    print!("{out}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(passages: &[(&str, usize)]) -> Found {
        Found {
            passages: passages
                .iter()
                .map(|(text, from)| Passage {
                    text: text.to_string(),
                    from: vec![*from],
                    ended: false,
                })
                .collect(),
            ..Found::default()
        }
    }

    fn over(ends: &[usize]) -> Vec<Over> {
        ends.iter()
            .map(|e| Over {
                thing: "Fix critical bug".into(),
                ended: Some(*e),
            })
            .collect()
    }

    #[test]
    fn only_what_was_said_before_the_end_is_outdated() {
        let all = over(&[5]);
        let look = |p: &[(&str, usize)]| past(&all[0], &all, &found(p));
        assert_eq!(look(&[("I still have to fix a critical bug", 3)]), Past::Alone);
        assert_eq!(look(&[("I just fixed that critical bug", 5)]), Past::Away);
        assert_eq!(
            look(&[("I still have to fix a critical bug", 3), ("I just fixed that critical bug", 5)]),
            Past::WithEnd
        );
        assert_eq!(look(&[("I bought bread", 3)]), Past::Away);
        // Told again later, it is another matter.
        assert_eq!(look(&[("There is a critical bug to fix again", 7)]), Past::Away);
    }

    #[test]
    fn the_end_of_the_first_time_is_not_the_end_of_the_second() {
        let all = over(&[5, 9]);
        let (first, second) = (("fix a critical bug", 3), ("another critical bug to fix", 7));
        let ended = ("fixed that critical bug", 5);
        let look = |p: &[(&str, usize)]| all.iter().map(|o| past(o, &all, &found(p))).collect::<Vec<_>>();
        assert_eq!(look(&[first, ended]), [Past::WithEnd, Past::WithEnd]);
        assert_eq!(look(&[first, ended, second]), [Past::WithEnd, Past::Alone]);
    }

    #[test]
    fn a_wanted_thing_must_be_stated() {
        let w = |thing: &str| Wanted {
            thing: thing.into(),
            told: Some(4),
        };
        assert!(is_there(&w("3.66"), &[], &found(&[("I spent $3.66 on a coffee", 4)])));
        assert!(!is_there(&w("3.66"), &[], &found(&[("Coffee keeps me awake", 4)])));
        assert!(!is_there(&w("3.66"), &[], &found(&[("I spent $3.66 on a coffee", 2)])));
        assert!(is_there(&w("jazz"), &[], &found(&[("I love jazz", 2)])));
        let gone = [Over {
            thing: "jazz".into(),
            ended: Some(2),
        }];
        assert!(!is_there(&w("jazz"), &gone, &found(&[("I no longer like jazz", 2)])));
    }

    #[test]
    fn a_closed_memory_is_neither_there_nor_outdated() {
        let all = over(&[5]);
        let mut f = found(&[("I still have to fix a critical bug", 3)]);
        let count = |f: &Found| {
            let mut c = Closed::default();
            c.count(&all, f);
            (c.things, c.learned, c.closed, c.end_kept)
        };
        assert_eq!(count(&found(&[("I bought bread", 3)])), (1, 0, 0, 0));
        assert_eq!(count(&f), (1, 1, 0, 0));
        f.passages[0].ended = true;
        assert_eq!(count(&f), (1, 1, 1, 0));
        assert_eq!(past(&all[0], &all, &f), Past::Away);
        let w = Wanted {
            thing: "Fix critical bug".into(),
            told: Some(3),
        };
        assert!(!is_there(&w, &[], &f));
        let with_end = found(&[("I still have to fix a critical bug", 3), ("I fixed that critical bug", 5)]);
        assert_eq!(count(&with_end), (1, 1, 0, 1));
    }

    #[test]
    fn what_a_question_wants_and_what_is_over() {
        let order: HashMap<u64, usize> = (0..10).map(|i| (100 + i, i as usize)).collect();
        let twice = json!({"value": "tea", "session_id": 101});
        let q = json!({"question_id": "pref_1", "memory_evidence": {"likes": [twice, twice, {"value": "jazz", "session_id": 102}]},
            "forgetting_evidence": {"forgotten_items": [{"value": "milk", "session_id": 103}, {"value": null, "session_id": 104}]}});
        let a = question("recommending", &q, &order);
        let wants: Vec<_> = a.wanted.iter().map(|w| (w.thing.as_str(), w.told)).collect();
        assert_eq!(wants, [("jazz", Some(2)), ("tea", Some(1))]);
        assert_eq!((a.over.len(), a.over[0].thing.as_str(), a.over[0].ended), (1, "milk", Some(3)));

        let q = json!({"question_id": "goal_1", "memory_evidence": {"goal_value": 65, "goal_session": {"session_id": 104},
            "spent": [{"amount": 3.5, "session_id": 105}]}});
        let a = question("reasoning", &q, &order);
        let wants: Vec<_> = a.wanted.iter().map(|w| (w.thing.as_str(), w.told)).collect();
        assert_eq!(wants, [("3.5", Some(5)), ("65", Some(4))]);

        let q = json!({"question_id": "content_1", "memory_evidence": {"content_data": {"budget": 900, "goals": ["a", "b"]}}});
        let a = question("remembering", &q, &order);
        assert!(a.wanted.len() == 3 && a.wanted.iter().all(|w| w.told.is_none()));
    }

    #[test]
    fn a_passed_event_is_outdated_whoever_names_it() {
        let q = json!({"question_id": "activity_calendar_1", "evaluation": {"evaluation_questions": [
            {"evaluation_type": "forgetting_absence", "evaluation_question": "Does it leave out: Team dinner?"},
            {"evaluation_type": "memory_presence", "evaluation_question": "Does it name: Dentist?"}]}});
        let a = question("remembering", &q, &HashMap::new());
        assert_eq!((a.over.len(), a.over[0].thing.as_str(), a.over[0].ended), (1, "Team dinner", None));
        assert_eq!(past(&a.over[0], &a.over, &found(&[("Team dinner on Friday", 1)])), Past::Alone);
        assert_eq!(past(&a.over[0], &a.over, &found(&[("Dentist on Friday", 1)])), Past::Away);
    }

    #[test]
    fn fama_as_in_the_paper() {
        assert_eq!(fama(0.8, 1.0, 5, 0), 0.8);
        assert_eq!(fama(1.0, 0.0, 5, 5), 0.5);
        assert_eq!(fama(0.2, 0.0, 5, 5), 0.0);
    }
}
