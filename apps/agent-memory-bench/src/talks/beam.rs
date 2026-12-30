//! BEAM (arXiv:2510.27246): long chats of a person with an assistant, with questions of ten kinds. For each question the
//! test lists the messages that hold the answer. The data is CC BY-SA 4.0: it is for measuring only, and none of it may go
//! into this repository or into training.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::Path;

use serde_json::Value;

use super::*;

struct Asked {
    kind: String,
    /// What the answer needs: from each of these groups at least one exchange.
    needs: Vec<Vec<usize>>,
    /// What held before, for a question about the newest state.
    before: Vec<usize>,
}

fn messages(v: &Value, out: &mut Vec<(i64, i64, Message)>) {
    if let (Some(id), Some(role), Some(content)) = (v["id"].as_i64(), v["role"].as_str(), v["content"].as_str()) {
        let at = v["time_anchor"].as_str().and_then(date).unwrap_or(i64::MIN);
        let role = if role == "user" { "user" } else { "assistant" };
        let text = content.trim().to_string();
        out.push((id, at, Message { role, text, saved: true }));
        return;
    }
    list(v).for_each(|v| messages(v, out));
}

fn numbers(v: &Value, out: &mut Vec<i64>) {
    out.extend(v.as_i64());
    list(v).for_each(|v| numbers(v, out));
}

/// The exchanges of the messages that `v` lists.
fn places(v: &Value, order: &HashMap<i64, usize>) -> Vec<usize> {
    let mut ids = Vec::new();
    numbers(v, &mut ids);
    let mut all: Vec<usize> = ids.iter().filter_map(|id| order.get(id).copied()).collect();
    all.sort_unstable();
    all.dedup();
    all
}

fn question(kind: &str, q: &Value, order: &HashMap<i64, usize>) -> Asked {
    let source = &q["source_chat_ids"];
    let (mut needs, mut before) = (Vec::new(), Vec::new());
    match source.as_object() {
        // Two statements or two events: each of them, told once or more.
        Some(parts) => {
            for (name, ids) in parts {
                match name.as_str() {
                    "original_info" => before = places(ids, order),
                    _ => needs.push(places(ids, order)),
                }
            }
        }
        None => needs.extend(places(source, order).into_iter().map(|i| vec![i])),
    }
    needs.retain(|n| !n.is_empty());
    before.retain(|b| !needs.iter().flatten().any(|n| n == b));
    Asked {
        kind: kind.to_string(),
        needs,
        before,
    }
}

/// The chat as exchanges, each a message with its reply, and the exchange of each message.
fn exchanges(chat: &Value) -> (Vec<Talk>, HashMap<i64, usize>) {
    let mut said = Vec::new();
    messages(chat, &mut said);
    said.sort_by_key(|(id, ..)| *id);
    let (mut talks, mut order): (Vec<Talk>, _) = (Vec::new(), HashMap::new());
    for (id, at, m) in said {
        if m.role == "user" || talks.is_empty() {
            // Only some messages have a date: the others follow a minute later.
            let at = match talks.last() {
                Some(before) => at.max(before.at + MINUTE),
                None if at == i64::MIN => date("2024-01-01").unwrap_or(0),
                None => at,
            };
            talks.push(Talk { at, messages: Vec::new() });
        }
        order.insert(id, talks.len() - 1);
        if let Some(t) = talks.last_mut() {
            t.messages.push(m);
        }
    }
    (talks, order)
}

fn load(dir: &Path, name: String) -> Result<(Person, Vec<Asked>), String> {
    let (talks, order) = exchanges(&read_json(&dir.join("chat.json"))?);
    let (mut questions, mut all) = (Vec::new(), Vec::new());
    let asked = read_json(&dir.join("probing_questions/probing_questions.json"))?;
    for (kind, qs) in asked.as_object().into_iter().flatten() {
        for q in list(qs) {
            questions.push(Question {
                at: talks.last().map_or(0, |t| t.at) + DAY,
                text: text(&q["question"]),
            });
            all.push(question(kind, q, &order));
        }
    }
    Ok((Person { name, talks, questions }, all))
}

#[derive(Default, Clone, Copy)]
struct Count {
    questions: usize,
    any: Mean,
    share: Mean,
    all: Mean,
    declined: Mean,
    old_only: Mean,
}

fn count(c: &mut Count, a: &Asked, found: &Found) {
    let has = |i: &usize| found.passages.iter().any(|p| p.from.contains(i));
    c.questions += 1;
    c.declined
        .add(f64::from(u8::from(found.passages.is_empty() || found.status == "abstain")));
    if a.needs.is_empty() {
        return;
    }
    let n = a.needs.iter().filter(|g| g.iter().any(has)).count();
    c.any.add(f64::from(u8::from(n > 0)));
    c.share.add(n as f64 / a.needs.len() as f64);
    c.all.add(f64::from(u8::from(n == a.needs.len())));
    if !a.before.is_empty() {
        c.old_only.add(f64::from(u8::from(n == 0 && a.before.iter().any(has))));
    }
}

fn table(rows: &BTreeMap<(u8, String), Vec<Count>>, ran: &Ran, out: &mut String) {
    for (i, how) in ran.ways.iter().enumerate() {
        let _ = writeln!(
            out,
            "\n{how}:\n\n| kind of question | questions | some of what the answer needs | share of it | all of it \
             | only the old value | declined |\n| --- | ---: | ---: | ---: | ---: | ---: | ---: |"
        );
        for ((_, name), c) in rows {
            let c = c.get(i).copied().unwrap_or_default();
            let _ = writeln!(
                out,
                "| {} | {} | {} | {} | {} | {} | {} |",
                name.replace('_', " "),
                c.questions,
                c.any.show(),
                c.share.show(),
                c.all.show(),
                c.old_only.show(),
                c.declined.show()
            );
        }
    }
}

/// What went wrong, with the texts: for reading on this machine only.
fn wrong(name: &str, a: &Asked, q: &Answer, p: &Person, out: &mut String) {
    let has = |f: &Found, i: &usize| f.passages.iter().any(|p| p.from.contains(i));
    let lost: Vec<&Vec<usize>> = a.needs.iter().filter(|g| !g.iter().any(|i| has(q.default(), i))).collect();
    if lost.is_empty() && !(a.needs.is_empty() && !q.default().passages.is_empty()) {
        return;
    }
    let _ = writeln!(out, "{name} · {} · {} [{}]", a.kind, q.question, q.default().status);
    for g in lost {
        let large = g.iter().any(|i| has(&q.found[q.found.len() - 2], i));
        let said = p.talks[g[0]].messages[0].text.chars().take(400).collect::<String>();
        let _ = writeln!(out, "  missing {g:?} (large recall: {large}): {said}");
    }
    for p in q.default().passages.iter().take(8) {
        let _ = writeln!(out, "     {:?} {}", p.from, p.text);
    }
}

pub fn run(it: std::slice::Iter<'_, String>, usage: &str) -> Result<(), String> {
    let o = options(it, usage, "100K")?;
    let (mut people, mut asked) = (Vec::new(), Vec::new());
    for part in &o.parts {
        let dir = o.data.join("chats").join(part);
        for chat in folders(&dir)?.into_iter().take(o.limit) {
            let (p, a) = load(&dir.join(&chat), format!("{part}-{chat}"))?;
            people.push(p);
            asked.push(a);
        }
    }
    let Some(ran) = run_all(&people, &o)? else {
        return Ok(());
    };
    let (mut rows, mut errors) = (BTreeMap::new(), String::new());
    for (p, asked) in people.iter().zip(&asked) {
        for (a, q) in asked.iter().zip(&ran.answers[&p.name]) {
            for (i, found) in q.found.iter().enumerate() {
                let sum = (!a.needs.is_empty()).then_some((0, "all that have an answer"));
                for (place, name) in sum.into_iter().chain([(1, a.kind.as_str())]) {
                    let row: &mut Vec<Count> = rows.entry((place, name.to_string())).or_default();
                    row.resize(q.found.len(), Count::default());
                    count(&mut row[i], a, found);
                }
            }
            wrong(&p.name, a, q, p, &mut errors);
        }
    }
    let mut out = format!("# BEAM, {}\n\n{}\n", o.parts.join(", "), ran.about);
    table(&rows, &ran, &mut out);
    out += &costs(&ran);
    std::fs::write(o.out.join("wrong.txt"), errors).map_err(|e| e.to_string())?;
    std::fs::write(o.out.join("report.md"), &out).map_err(|e| e.to_string())?;
    print!("{out}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order() -> HashMap<i64, usize> {
        // Two messages in each exchange.
        (0..20).map(|id| (id, id as usize / 2)).collect()
    }

    fn got(from: &[usize]) -> Found {
        Found {
            passages: from
                .iter()
                .map(|i| Passage {
                    text: String::new(),
                    from: vec![*i],
                    ended: false,
                })
                .collect(),
            ..Found::default()
        }
    }

    #[test]
    fn a_chat_is_told_exchange_by_exchange() {
        let m = |id: i64, role: &str, at: Value| json!({"id": id, "role": role, "content": "x", "time_anchor": at});
        let none = Value::Null;
        let chat = json!([
            [m(0, "user", json!("November-05-2023")), m(1, "assistant", none.clone())],
            [
                m(2, "user", none.clone()),
                m(3, "assistant", none.clone()),
                m(4, "user", json!("March-15-2024"))
            ]
        ]);
        let (talks, order) = exchanges(&chat);
        let first = date("2023-11-05").unwrap_or(0);
        let at: Vec<i64> = talks.iter().map(|t| t.at).collect();
        assert_eq!(at, [first, first + MINUTE, date("2024-03-15").unwrap_or(0)]);
        assert_eq!([0, 1, 2, 3, 4].map(|id| order[&id]), [0, 0, 1, 1, 2]);
        assert_eq!(Some(exchanges(&json!([m(0, "user", none)])).0[0].at), date("2024-01-01"));
    }

    #[test]
    fn a_list_needs_every_exchange() {
        let a = question("summarization", &json!({"source_chat_ids": [0, 1, [4, 6]]}), &order());
        assert_eq!(a.needs, [vec![0], vec![2], vec![3]]);
        let mut c = Count::default();
        count(&mut c, &a, &got(&[2, 3]));
        assert_eq!((c.any.0, c.all.0), (1.0, 0.0));
        assert!((c.share.0 - 2.0 / 3.0).abs() < 1e-9);
    }

    #[test]
    fn the_newest_state_needs_only_the_update() {
        let source = json!({"source_chat_ids": {"original_info": [2, 9], "updated_info": [8]}});
        let a = question("knowledge_update", &source, &order());
        assert_eq!((a.needs.clone(), a.before.clone()), (vec![vec![4]], vec![1]));
        let look = |from: &[usize]| {
            let mut c = Count::default();
            count(&mut c, &a, &got(from));
            (c.all.0, c.old_only.0)
        };
        assert_eq!(look(&[4]), (1.0, 0.0));
        assert_eq!(look(&[1]), (0.0, 1.0));
        assert_eq!(look(&[]), (0.0, 0.0));
    }
}
