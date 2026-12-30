//! `years-questions <age> <seed> [several]`: the questions at an age with what is right, for agents that answer them with
//! the real tools (`tools/years-agents`). With `several` each one needs more than one memory.

use std::collections::BTreeMap;

use serde_json::{json, Value};

use super::probe::questions;
use super::world::*;

/// Asks which subjects have a value, by the key of its slot.
const WHO: &[(&str, &str)] = &[
    ("city", "Who lives in {v} now?"),
    ("team", "Who is on the {v} team now?"),
    ("day off", "Who is off on {v}s?"),
    ("drink", "Who drinks {v} in the morning?"),
    ("allergy", "Who is allergic to {v}?"),
    ("lead", "Which projects does {v} lead now?"),
    ("database", "Which projects store their data in {v} now?"),
    ("release day", "Which projects are released on {v}s?"),
    ("language", "Which projects are written in {v}?"),
    ("region", "Which servers run in {v} now?"),
    ("plan", "Which customers are on the {v} plan now?"),
    ("renewal", "Which customers renew their contract in {v}?"),
    ("contact", "For which customers is {v} our contact now?"),
];

fn told(f: &Fact, day: Day) -> Vec<Value> {
    let one = |t: &Telling| {
        json!({
            "day": t.day, "date": date(t.day), "text": t.text, "value": t.value, "way": t.way.word(),
            "door": if t.door == Door::Talk { "conversation" } else { "saved" }, "until": t.until.map(date),
        })
    };
    f.heard(day).iter().map(one).collect()
}

pub fn list(mut it: std::slice::Iter<'_, String>) -> Result<(), String> {
    let (Some(age), Some(seed)) = (it.next(), it.next()) else {
        return Err("years-questions <age> <seed> [several]".into());
    };
    let day = age.parse::<Day>().map_err(|_| "the age is a number")? - 1;
    let world = World::new(seed.parse().map_err(|_| "the seed is a number")?);
    let all = match it.next().map(String::as_str) {
        None => one(&world, day),
        Some("several") => several(&world, day),
        Some(other) => return Err(format!("not known: {other}")),
    };
    println!("{}", serde_json::to_string_pretty(&all).map_err(|e| e.to_string())?);
    Ok(())
}

fn one(world: &World, day: Day) -> Vec<Value> {
    let ask = |q: super::probe::Question| {
        let truth = match q.fact.map(|f| f.truth(q.of)) {
            None | Some(Truth::Untold) => json!({"untold": true}),
            Some(Truth::Is(v)) => json!({"is": v}),
            Some(Truth::Ended) => json!({"ended": true}),
            Some(Truth::Disputed(a, b)) => json!({"disputed": [a, b]}),
        };
        json!({
            "id": q.id, "group": q.group, "question": q.text, "subject": q.fact.map(|f| &f.subject), "today": date(day),
            "about": (q.of != day).then(|| date(q.of)), "of": q.of, "truth": truth, "told": q.fact.map_or(vec![], |f| told(f, day)),
        })
    };
    questions(world, day).into_iter().map(ask).collect()
}

/// The values that a fact had, one after the other.
fn history(f: &Fact, day: Day) -> Vec<(Day, &str)> {
    let mut had: Vec<(Day, &str)> = Vec::new();
    for t in f.heard(day) {
        let v = t.value.as_deref().unwrap_or("none");
        if had.last().is_none_or(|l| l.1 != v) {
            had.push((t.day, v));
        }
    }
    had
}

/// One thing that an answer has to say, or must not (`wrong`), with the sentences that told it from one day to another.
fn part(says: &str, f: &Fact, v: &str, from: Day, to: Day) -> Value {
    let told = f
        .heard(to)
        .iter()
        .filter(|t| t.day >= from && t.value.as_deref().unwrap_or("none") == v);
    json!({"says": says, "texts": told.map(|t| &t.text).collect::<Vec<_>>()})
}

fn several(world: &World, day: Day) -> Vec<Value> {
    let plain = |f: &&Fact| f.class == Class::Plain && f.id.contains(" / ") && !f.heard(day).is_empty();
    let facts: Vec<&Fact> = world.facts.iter().filter(plain).collect();
    let key = |f: &Fact| f.id.rsplit(" / ").next().unwrap_or("").to_string();
    let mut all: Vec<(&str, usize, Value)> = Vec::new();
    let mut add = |group: &'static str, most: usize, id: String, question: String, is: String, parts: Vec<Value>, told: Vec<Value>| {
        let q = json!({
            "id": id, "group": group, "question": question, "subject": null, "today": date(day), "about": null, "of": day,
            "truth": {"list": is}, "parts": parts, "told": told,
        });
        all.push((group, most, q));
    };
    let mut who: BTreeMap<(&str, &str), Vec<&Fact>> = BTreeMap::new();
    let mut about: BTreeMap<&str, Vec<&Fact>> = BTreeMap::new();
    for f in &facts {
        // What was disputed has no one history, but once it is settled it belongs in a list.
        let argued = f.heard(day).iter().any(|t| t.way == Way::Disputed);
        let (had, slot) = (if argued { Vec::new() } else { history(f, day) }, key(f));
        if let Some((slot, _)) = WHO.iter().find(|w| w.0 == slot) {
            for t in f.heard(day).iter().filter_map(|t| t.value.as_deref()) {
                let list = who.entry((slot, t)).or_default();
                if list.last().is_none_or(|l| l.id != f.id) {
                    list.push(f);
                }
            }
        }
        if let Truth::Is(v) = f.truth(day) {
            about.entry(&f.subject).or_default().push(f);
            if had.len() > 1 {
                let is = format!(
                    "{v}, since {} (that is when it was told, a day more or less is right too)",
                    date(f.since(day))
                );
                add(
                    "since",
                    20,
                    format!("since {}", f.id),
                    format!("{} And since when is that so?", f.question),
                    is,
                    vec![part(v, f, v, f.since(day), day)],
                    told(f, day),
                );
            }
            if had.len() > 2 {
                let is = had.iter().map(|h| h.1).collect::<Vec<_>>().join(", then ");
                let question = format!(
                    "{} And what was it before that? Name everything it has been, in order, from the first to now.",
                    f.question
                );
                let parts = had
                    .iter()
                    .enumerate()
                    .map(|(i, h)| part(h.1, f, h.1, h.0, had.get(i + 1).map_or(day, |n| n.0)));
                add(
                    "history",
                    20,
                    format!("history {}", f.id),
                    question,
                    is,
                    parts.collect(),
                    told(f, day),
                );
            }
        }
    }
    for ((slot, v), of) in who {
        // Nobody can say whether what is still disputed belongs in the list.
        if of.iter().any(|f| matches!(f.truth(day), Truth::Disputed(..))) {
            continue;
        }
        let now: Vec<&str> = of
            .iter()
            .filter(|f| f.truth(day) == Truth::Is(v))
            .map(|f| f.subject.as_str())
            .collect();
        // A list in which nothing ever changed is as easy as a single fact.
        if (2..=7).contains(&now.len()) && now.len() < of.len() {
            let parts = of.iter().map(|f| {
                let holds = f.truth(day) == Truth::Is(v);
                let mut p = part(&f.subject, f, v, if holds { f.since(day) } else { 0 }, day);
                p["wrong"] = json!(!holds);
                p
            });
            let told = of.iter().flat_map(|f| told(f, day)).filter(|t| t["value"] == *v).collect();
            let asks = WHO.iter().find(|w| w.0 == slot).map_or("", |w| w.1).replace("{v}", v);
            add(
                "who",
                25,
                format!("who {slot} {v}"),
                format!("{asks} Name all of them."),
                now.join(", "),
                parts.collect(),
                told,
            );
        }
    }
    for (subject, of) in about.into_iter().filter(|(_, of)| of.len() > 3) {
        let asks = of.iter().map(|f| key(f)).collect::<Vec<_>>().join(", ");
        let now: Vec<(&Fact, &str)> = of
            .iter()
            .filter_map(|f| if let Truth::Is(v) = f.truth(day) { Some((*f, v)) } else { None })
            .collect();
        let parts = now.iter().map(|(f, v)| part(v, f, v, f.since(day), day)).collect();
        let is: Vec<String> = now.iter().map(|(f, v)| format!("{}: {v}", key(f))).collect();
        let told = of.iter().flat_map(|f| told(f, day)).collect();
        let question = format!("Write down how things stand with {subject} now: {asks}.");
        add("all about", 15, format!("about {subject}"), question, is.join("; "), parts, told);
    }
    all.sort_by_key(|(_, _, q)| Rng::of(world.seed, &format!("ask {}", q["id"])).below(usize::MAX));
    let mut taken: BTreeMap<&str, usize> = BTreeMap::new();
    all.retain(|(group, most, _)| {
        let n = taken.entry(group).or_default();
        *n += 1;
        *n <= *most
    });
    all.into_iter().map(|(_, _, q)| q).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_over_several_facts_has_what_is_right_today() {
        let (world, day) = (World::new(1), 364);
        let all = several(&world, day);
        for group in ["who", "since", "history", "all about"] {
            assert!(all.iter().filter(|q| q["group"] == group).count() > 9, "{group}");
        }
        for q in all.iter().filter(|q| q["group"] == "who") {
            let is = q["truth"]["list"].as_str().unwrap();
            let (slot, v) = WHO
                .iter()
                .find_map(|w| q["id"].as_str().unwrap().strip_prefix(&format!("who {} ", w.0)).map(|v| (w.0, v)))
                .unwrap();
            let right: Vec<&str> = world
                .facts
                .iter()
                .filter(|f| f.id.ends_with(&format!(" / {slot}")) && f.truth(day) == Truth::Is(v))
                .map(|f| f.subject.as_str())
                .collect();
            assert!(right.iter().all(|s| is.contains(s)), "{q}");
        }
    }
}
