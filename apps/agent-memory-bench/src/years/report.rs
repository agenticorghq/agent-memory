//! The run as tables: a column for each age.

use serde_json::Value;

use super::judge::Outcome;
use super::probe::GROUPS;

fn age(days: i64) -> String {
    match days {
        d if d % 365 == 0 => format!("{} year{}", d / 365, if d == 365 { "" } else { "s" }),
        d if d >= 28 => format!("{} month{}", (d as f64 / 30.4).round(), if d < 46 { "" } else { "s" }),
        d => format!("{d} days"),
    }
}

struct Table<'a> {
    ages: &'a [Value],
    text: String,
}

impl Table<'_> {
    fn head(&mut self, title: &str) {
        let names: Vec<String> = self.ages.iter().map(|a| age(a["age"].as_i64().unwrap_or(0))).collect();
        self.text += &format!("\n| {title} | {} |\n| --- |{}\n", names.join(" | "), " ---: |".repeat(names.len()));
    }

    fn row(&mut self, name: &str, cell: impl Fn(&Value) -> Option<String>) {
        let cells: Vec<String> = self.ages.iter().map(|a| cell(a).unwrap_or_else(|| "–".into())).collect();
        self.text += &format!("| {name} | {} |\n", cells.join(" | "));
    }

    fn number(&mut self, name: &str, path: &str, digits: usize) {
        self.row(name, |a| a.pointer(path)?.as_f64().map(|x| format!("{x:.digits$}")));
    }

    fn of(&mut self, name: &str, part: &str, whole: &str) {
        self.row(name, |a| Some(format!("{} of {}", a.pointer(part)?, a.pointer(whole)?)));
    }
}

/// How many of the questions that `pick` takes ended as `outcome`, and how many it takes.
fn count(age: &Value, pick: impl Fn(&Value) -> bool, outcome: Outcome) -> (usize, usize) {
    let asked = age["questions"].as_array().map(Vec::as_slice).unwrap_or_default();
    let mine = asked.iter().filter(|q| pick(q));
    mine.fold((0, 0), |(hit, n), q| (hit + usize::from(q["outcome"] == outcome.word()), n + 1))
}

pub fn markdown(all: &Value) -> String {
    let ages = all["ages"].as_array().map(Vec::as_slice).unwrap_or_default();
    let mut t = Table {
        ages,
        text: format!("# One agent over years of use\n\nSeed {}, pace {}.\n", all["seed"], all["pace"]),
    };

    t.head("Right answers, in %");
    let percent = |(hit, n): (usize, usize)| (n > 0).then(|| format!("{:.0} ({hit} of {n})", 100.0 * hit as f64 / n as f64));
    t.row("**all that memory was told**", |a| {
        percent(count(a, |q| q["group"] != "untold", Outcome::Right))
    });
    for (key, name) in GROUPS {
        t.row(name, |a| percent(count(a, |q| q["group"] == *key, Outcome::Right)));
    }

    t.head("How it went, questions");
    for (outcome, name) in [
        (Outcome::Both, "the right value and an outdated one"),
        (Outcome::Outdated, "only an outdated or disputed value"),
        (Outcome::Missed, "something without the answer"),
        (Outcome::Declined, "nothing, although it was told"),
    ] {
        t.row(name, |a| {
            let (hit, n) = count(a, |q| q["group"] != "untold", outcome);
            (n > 0).then(|| format!("{hit} of {n}"))
        });
    }
    t.row("right only thanks to an excerpt of a conversation", |a| {
        let told = |q: &Value| q["group"] != "untold";
        let (hit, _) = count(a, |q| told(q) && q["by_excerpt"] == true, Outcome::Right);
        let (_, n) = count(a, told, Outcome::Right);
        (n > 0).then(|| format!("{hit} of {n}"))
    });
    t.row("something for a question that nobody ever answered", |a| {
        let (hit, n) = count(a, |q| q["group"] == "untold", Outcome::Unfounded);
        (n > 0).then(|| format!("{hit} of {n}"))
    });
    t.of("asked to forget, still in a memory", "/forgotten/in_memories", "/forgotten/asked");
    t.of(
        "asked to forget, still in an excerpt of a conversation",
        "/forgotten/in_excerpts",
        "/forgotten/asked",
    );

    t.head("What it costs");
    t.number("Recall, ms p50", "/recall/p50_ms", 0);
    t.number("Recall, ms p95", "/recall/p95_ms", 0);
    t.number("processor time of a Recall, ms", "/recall/cpu_ms", 0);
    t.number("processor time of saving one memory, ms", "/work/save_cpu_ms", 0);
    t.number("processor time of learning from a short talk, s", "/work/short_talk_cpu_s", 1);
    t.number("processor time of learning from a long agent turn, s", "/work/long_talk_cpu_s", 1);
    t.number("processor time of loading the curator, s", "/work/curator_load_cpu_s", 1);
    t.number("processor time of a day's upkeep in the background, s", "/upkeep_cpu_s_per_day", 1);
    t.number(
        "**processor time of a working day** (2 conversations, 6 saved memories, 2 Recalls), s",
        "/working_day_cpu_s",
        1,
    );
    t.number("start to first answer (models loaded), ms", "/start/first_answer_ms", 0);
    t.number("memory of the process after all questions, MiB", "/memory/asked_mib", 0);
    t.number("its peak, MiB", "/memory/peak_mib", 0);
    t.number("its peak while it learns from conversations, MiB", "/memory/learning_peak_mib", 0);
    t.number("disk, MiB", "/disk_mib", 1);

    t.head("What is in memory");
    t.number("conversations so far", "/lived/conversations", 0);
    t.number("threads opened so far", "/lived/threads", 0);
    t.number("conversations that could not be read", "/lived/failed_conversations", 0);
    t.number("memories that the agent saved itself", "/lived/saved", 0);
    t.number("all memories", "/bank/memories", 0);
    t.number("current ones", "/bank/current", 0);
    for tier in ["hot", "warm", "cold"] {
        t.number(&format!("&nbsp;&nbsp;{tier}"), &format!("/bank/tiers/{tier}"), 0);
    }
    t.of(
        "changed facts whose old value still counts as current",
        "/bank/old_value_current",
        "/bank/changed",
    );
    let mut ways: Vec<String> = Vec::new();
    for a in ages {
        for k in a["bank"]["by_way"].as_object().into_iter().flat_map(|o| o.keys()) {
            if !ways.contains(k) {
                ways.push(k.clone());
            }
        }
    }
    ways.sort();
    for way in ways {
        t.row(&format!("&nbsp;&nbsp;{way}"), |a| {
            let w = &a["bank"]["by_way"][&way];
            w.is_array().then(|| format!("{} of {}", w[0], w[1]))
        });
    }
    t.of("true facts that memory closed", "/bank/closed_though_true", "/bank/known");
    t.of("true facts that it never learned", "/bank/never_learned", "/bank/known");
    t.number("current memories that repeat another", "/bank/said_again", 0);
    t.number("pairs of current memories that it calls a conflict", "/bank/conflicts", 0);

    t.text
}
