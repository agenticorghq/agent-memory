//! What an excerpt says that no longer holds (AM-ADR-162). A message stays as it was said. When memory learns that something
//! in it has ended, it closes the memory that quotes the sentence, and the excerpt would go on as if nothing had happened. So
//! it says since when the sentence is over, and which memory ended it: `[over since 2026-03-02, see m-1a2b3c4d5e: I live in Graz.]`.

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

use agent_memory_proto::time::format_day;

use super::episodes::{self, Snippet, ONELINE_PREVIEW_CHARS, SNIPPET_BYTES};
use crate::model::enums::{RetiredReason, Status};
use crate::model::episode::EpisodeEvidenceScope;
use crate::model::graph::{Direction, LinkType};
use crate::model::memory::{MemRid, Memory};
use crate::model::query::{MemoryFilter, MemoryQuery, Standing, TimeSel};
use crate::pipeline::{listen, shorten};
use crate::read::lexical::query_terms;
use crate::read::privacy::Privacy;
use crate::read::said_by::SaidBy;
use crate::read::trace;
use crate::storage::{EpisodeRid, Evidence, ReadTxn, StoreError};

/// How a note begins. A message that has it in its own words gets a round bracket instead.
const NOTE: &str = "[over since ";
const NO_NOTE: &str = "(over since ";
/// Its start, before any space that the message may have more of.
const NOTE_WORD: &str = "[over";
/// How many memories in a row are followed that were merged into another one or told again: a wish has one for each telling.
const MERGES: usize = 64;

/// The number of a message in its conversation.
type Place = (EpisodeRid, u32);

/// A quote that is over.
struct Over {
    sentences: Vec<String>,
    /// Those of them that hold all the same, since another memory says them too.
    holds: HashSet<String>,
    note: String,
}

/// Marks what had ended at the time of `filter` in the excerpts and in what was said around them. Without a filter nothing is known
/// to be over. `found` are the memories that the recall gives beside them.
pub(super) fn mark<'a>(
    txn: &dyn ReadTxn,
    excerpts: &mut [Snippet],
    query: &str,
    filter: Option<&MemoryFilter>,
    found: impl Iterator<Item = &'a Memory>,
    scope: EpisodeEvidenceScope,
    privacy: &Privacy,
) -> Result<(), StoreError> {
    for s in excerpts.iter_mut() {
        let around = s.framing.iter_mut().map(|f| &mut f.text);
        for text in around.chain([&mut s.text]).filter(|text| text.contains(NOTE)) {
            *text = flat(text);
        }
        if s.hit.text.contains(NOTE_WORD) {
            let flat = flat(&s.hit.text);
            s.preview = Some(shown(&flat, opening(&flat), &[]));
        }
    }
    let over = match filter {
        Some(filter) => over(txn, excerpts, filter, found, privacy)?,
        None => return Ok(()),
    };
    if over.is_empty() {
        return Ok(());
    }
    let terms = query_terms(query);
    let mut talks = HashMap::new();
    for s in excerpts {
        if let Some(over) = over.get(&s.place()) {
            let flat = flat(&s.hit.text);
            let parts = parts(&s.hit.text, over);
            s.text = shown(&flat, episodes::window(&flat, &terms, SNIPPET_BYTES), &parts);
            s.preview = Some(shown(&flat, opening(&flat), &parts));
        }
        for f in &mut s.framing {
            let Some(over) = over.get(&(s.hit.episode, f.seq)) else {
                continue;
            };
            if let Entry::Vacant(talk) = talks.entry(s.hit.episode) {
                talk.insert(trace::eligible_episode(txn, s.hit.episode, scope)?.map_or(vec![], |(_, messages)| messages));
            }
            if let Some(message) = talks[&s.hit.episode].iter().find(|m| m.seq == f.seq) {
                let flat = flat(&message.text);
                f.text = shown(&flat, opening(&flat), &parts(&message.text, over));
            }
        }
    }
    Ok(())
}

/// What is over in the messages shown: the quotes of memories that have ended since the message, but for sentences that another
/// memory says now.
fn over<'a>(
    txn: &dyn ReadTxn,
    excerpts: &[Snippet],
    filter: &MemoryFilter,
    found: impl Iterator<Item = &'a Memory>,
    privacy: &Privacy,
) -> Result<HashMap<Place, Vec<Over>>, StoreError> {
    let (TimeSel::Current(at) | TimeSel::AsOf(at)) = filter.at else {
        return Ok(HashMap::new());
    };
    let ever = MemoryFilter {
        at: TimeSel::Any,
        ..filter.clone()
    };
    let said_at: BTreeMap<EpisodeRid, _> = excerpts.iter().map(|s| (s.hit.episode, s.hit.at)).collect();
    let around = |s: &Snippet| s.framing.iter().map(|f| (s.hit.episode, f.seq)).collect::<Vec<_>>();
    let places: HashSet<Place> = excerpts.iter().flat_map(|s| around(s).into_iter().chain([s.place()])).collect();
    let mut quotes: Vec<Evidence> = Vec::new();
    for episode in said_at.keys() {
        quotes.extend(
            txn.evidence_in(*episode)?
                .into_iter()
                .filter(|e| places.contains(&(e.episode, e.seq))),
        );
    }
    let mut rids: Vec<MemRid> = quotes.iter().map(|e| e.memory).collect();
    rids.sort_unstable();
    rids.dedup();
    let quoted: HashMap<MemRid, Memory> = txn.memories(&rids)?.into_iter().map(|m| (m.rid, m)).collect();
    let stands = merged_into(txn, &quoted)?;
    let now = |m: &'_ Memory| stands.get(&m.rid).cloned().unwrap_or_else(|| m.clone());

    let mut ended = Vec::new();
    for e in &quotes {
        let Some(m) = quoted.get(&e.memory) else { continue };
        let now = now(m);
        if let Some(end) = now
            .valid_to
            .filter(|end| *end <= at && *end >= said_at[&e.episode] && ever.admits(&now))
        {
            ended.push((end, (e.episode, e.seq), m, now.rid));
        }
    }
    if ended.is_empty() {
        return Ok(HashMap::new());
    }
    // The last end of a sentence that several memories quote counts.
    ended.sort_by_key(|(end, place, m, _)| (std::cmp::Reverse(*end), *place, m.rid));

    let mut current: HashMap<MemRid, Memory> = found.filter(|m| filter.admits(m)).map(|m| (m.rid, m.clone())).collect();
    let mut hashes: Vec<u64> = ended.iter().map(|(_, _, m, _)| m.text_hash).collect();
    hashes.sort_unstable();
    hashes.dedup();
    let mut same = Vec::new();
    for hash in hashes {
        same.extend(txn.by_text_hash(hash)?);
    }
    current.extend(txn.memories(&same)?.into_iter().filter(|m| filter.admits(m)).map(|m| (m.rid, m)));
    current.extend(quoted.values().filter(|m| filter.admits(&now(m))).map(|m| (m.rid, m.clone())));
    let mut says: HashMap<String, Vec<&Memory>> = HashMap::new();
    for m in current.values() {
        for said in sentences(&m.text) {
            says.entry(said).or_default().push(m);
        }
    }
    let speakers = SaidBy::load(
        txn,
        &current.keys().copied().chain(ended.iter().map(|e| e.2.rid)).collect::<Vec<_>>(),
    )?;

    let mut newer: HashMap<MemRid, Memory> = HashMap::new();
    for (_, _, _, old) in &ended {
        if let Entry::Vacant(by) = newer.entry(*old) {
            // What is left of a list says most about it.
            if let Some(m) = txn.memories(&[*old])?.pop() {
                let left = shorten::latest(txn, m)?;
                if left.rid != *old && filter.admits(&left) {
                    by.insert(left);
                    continue;
                }
            }
            let mut q = MemoryQuery::new(filter.clone());
            q.standing = Some(Standing::Replaces(*old));
            q.limit = 1;
            if let Some(m) = txn.query(&q)?.items.pop() {
                by.insert(m);
            }
        }
    }
    let mut asked: Vec<MemRid> = ended.iter().flat_map(|(_, _, m, old)| [m.rid, *old]).collect();
    asked.extend(newer.values().map(|m| m.rid));
    let hidden = privacy.hidden_memories(txn, &asked)?;

    let mut out: HashMap<Place, Vec<Over>> = HashMap::new();
    for (end, place, m, old) in ended {
        if hidden.contains(&m.rid) || hidden.contains(&old) {
            continue;
        }
        let by = newer.get(&old).filter(|by| !hidden.contains(&by.rid));
        let see = by.map_or(String::new(), |by| format!(", see {}", by.r#ref));
        let sentences: Vec<String> = sentences(&m.text).collect();
        let holds = |said: &&String| says.get(*said).is_some_and(|all| all.iter().any(|o| !speakers.differ(o, m)));
        out.entry(place).or_default().push(Over {
            holds: sentences.iter().filter(holds).cloned().collect(),
            sentences,
            note: format!("{NOTE}{}{see}: ", format_day(end)),
        });
    }
    Ok(out)
}

/// The memories that say today what quotes said: a merged memory has no end of its own, and the end of a wish that was told again
/// is only when it was.
fn merged_into(txn: &dyn ReadTxn, quoted: &HashMap<MemRid, Memory>) -> Result<HashMap<MemRid, Memory>, StoreError> {
    let merged = |m: &Memory| m.valid_to.is_some() || m.status == Status::Retired && m.retired_reason == Some(RetiredReason::Merged);
    let mut out: HashMap<MemRid, Memory> = HashMap::new();
    let mut open: Vec<(MemRid, MemRid)> = quoted.values().filter(|m| merged(m)).map(|m| (m.rid, m.rid)).collect();
    for _ in 0..MERGES {
        if open.is_empty() {
            break;
        }
        let from: Vec<MemRid> = open.iter().map(|(_, at)| *at).collect();
        let links = txn.links(&from, Direction::Out, Some(&[LinkType::SameEvent]), 1)?;
        let into: HashMap<MemRid, MemRid> = links.iter().map(|l| (l.from, l.to)).collect();
        let found: HashMap<MemRid, Memory> = txn
            .memories(&into.values().copied().collect::<Vec<_>>())?
            .into_iter()
            .map(|m| (m.rid, m))
            .collect();
        let step = |(quote, at): &(MemRid, MemRid)| Some((*quote, found.get(into.get(at)?)?));
        let next: Vec<(MemRid, &Memory)> = open.iter().filter_map(step).collect();
        out.extend(next.iter().map(|(quote, m)| (*quote, (*m).clone())));
        open = next.iter().filter(|(_, m)| merged(m)).map(|(quote, m)| (*quote, m.rid)).collect();
    }
    Ok(out)
}

/// A text on one line. What looks like a note in it gets another bracket.
fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").replace(NOTE, NO_NOTE)
}

/// A sentence as it is compared: a quote of several sentences puts a full stop after each.
fn said(sentence: &str) -> String {
    flat(sentence).trim_end_matches('.').to_string()
}

fn sentences(text: &str) -> impl Iterator<Item = String> + '_ {
    listen::parts(text).into_iter().map(|part| said(&text[part]))
}

/// Where quotes that are over stand in the flattened message. Of a quote of several sentences that is where most of them stand one
/// after the other. A piece of it whose words stand there twice is left out: "It takes an hour" may be said of something else as well.
fn parts<'a>(message: &str, over: &'a [Over]) -> Vec<(Range<usize>, &'a str)> {
    let at = listen::parts(message);
    let told: Vec<String> = at.iter().map(|part| said(&message[part.clone()])).collect();
    let mut notes: Vec<Option<&Over>> = vec![None; told.len()];
    for o in over {
        let from = |i: usize| {
            let run = |j: usize| told[i..].iter().zip(&o.sentences[j..]).take_while(|(a, b)| a == b).count();
            (0..o.sentences.len()).map(run).max().unwrap_or(0)
        };
        let runs: Vec<usize> = (0..told.len()).map(from).collect();
        let most = runs.iter().copied().max().unwrap_or(0);
        let mut places: Vec<usize> = (0..told.len()).filter(|i| most > 0 && runs[*i] == most).collect();
        if most < o.sentences.len() {
            let mut times: HashMap<&[String], usize> = HashMap::new();
            for i in &places {
                *times.entry(&told[*i..*i + most]).or_default() += 1;
            }
            places.retain(|i| times[&told[*i..*i + most]] == 1);
        }
        for part in places.into_iter().flat_map(|i| i..i + most) {
            if !o.holds.contains(&told[part]) {
                notes[part].get_or_insert(o);
            }
        }
    }
    let mut out: Vec<(Range<usize>, &str)> = Vec::new();
    // Up to where the message is read, and how long that is on one line.
    let (mut read, mut length) = (0, 0);
    let mut on_one_line = |to: usize| {
        let more = flat(&message[read..to]).len();
        length += more + usize::from(more > 0 && length > 0);
        read = to;
        length
    };
    let mut last: Option<&Over> = None;
    for (part, note) in at.into_iter().zip(notes) {
        let before = on_one_line(part.start);
        let start = before + usize::from(before > 0);
        let end = on_one_line(part.end);
        match (note, out.last_mut()) {
            // Sentences of one quote share a note.
            (Some(o), Some((range, _))) if last.is_some_and(|l| std::ptr::eq(l, o)) => range.end = end,
            (Some(o), _) => out.push((start..end, o.note.as_str())),
            (None, _) => {}
        }
        last = note;
    }
    out
}

/// The part of a message that a compact line or a turn around an excerpt shows.
fn opening(flat: &str) -> Range<usize> {
    0..flat.char_indices().nth(ONELINE_PREVIEW_CHARS).map_or(flat.len(), |(end, _)| end)
}

/// This part of the message, with `...` where it is cut and the notes on what is over in it.
fn shown(flat: &str, window: Range<usize>, over: &[(Range<usize>, &str)]) -> String {
    let mut out = String::from(if window.start > 0 { "..." } else { "" });
    let mut from = window.start;
    for (part, note) in over {
        let (start, end) = (part.start.max(from), part.end.min(window.end));
        if start < end && flat[start..end].contains(char::is_alphanumeric) {
            out.push_str(&format!("{}{note}{}]", &flat[from..start], &flat[start..end]));
            from = end;
        }
    }
    out.push_str(&flat[from..window.end]);
    if window.end < flat.len() {
        out.push_str("...");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn over(quotes: &[&str]) -> Vec<Over> {
        let one = |quote: &&str| Over {
            sentences: sentences(quote).collect(),
            holds: HashSet::new(),
            note: "[over: ".into(),
        };
        quotes.iter().map(one).collect()
    }

    fn marked(text: &str, quotes: &[&str]) -> String {
        let flat = flat(text);
        shown(&flat, 0..flat.len(), &parts(text, &over(quotes)))
    }

    #[test]
    fn only_whole_sentences_that_are_over_are_marked() {
        let text = "Hi! I live in Graz.\nI like  tea. I live in Graz and work in Linz. I live in Graz.";
        assert_eq!(
            marked(text, &["I live in Graz."]),
            "Hi! [over: I live in Graz.] I like tea. I live in Graz and work in Linz. [over: I live in Graz.]"
        );
        assert_eq!(marked(text, &["I like tea", "Hi!"]), {
            "[over: Hi!] I live in Graz. [over: I like tea.] I live in Graz and work in Linz. I live in Graz."
        });
        assert_eq!(marked(text, &["I live in Bern.", "in Graz."]), flat(text));
        // Lines without a full stop, as a list has them.
        assert_eq!(
            marked("Status:\n- The server is up\n- The server is up again", &["- The server is up."]),
            "Status: [over: - The server is up] - The server is up again"
        );
    }

    #[test]
    fn a_quote_of_several_sentences_is_marked_where_it_stands() {
        let text = "I work at the bakery.\nIt takes an hour. I ride a horse. It takes an hour.";
        let quote = "I work at the bakery. It takes an hour.";
        assert_eq!(
            marked(text, &[quote]),
            "[over: I work at the bakery. It takes an hour.] I ride a horse. It takes an hour."
        );
        // The first half was said by somebody before this message.
        assert_eq!(marked("It takes an hour. Bye.", &[quote]), "[over: It takes an hour.] Bye.");
        let mut over = over(&[quote]);
        over[0].holds.insert("I work at the bakery".into());
        let flat = flat(text);
        assert_eq!(
            shown(&flat, 0..flat.len(), &parts(text, &over)),
            "I work at the bakery. [over: It takes an hour.] I ride a horse. It takes an hour."
        );
    }

    #[test]
    fn a_piece_of_a_quote_is_marked_if_its_words_stand_there_once() {
        let quote = ["The backups run on Mondays. It takes an hour."];
        let other = "The restore test runs on Tuesdays. It takes an hour.";
        let apart = format!("The backups run on Mondays. Nice, no? It takes an hour. {other}");
        assert_eq!(
            marked(&apart, &quote),
            apart.replace("The backups run on Mondays.", "[over: The backups run on Mondays.]")
        );
        assert_eq!(
            marked("The backups run on Mondays. Nice, no? It takes an hour.", &quote),
            "[over: The backups run on Mondays.] Nice, no? [over: It takes an hour.]"
        );
        let second = format!("It takes an hour. {other}");
        assert_eq!(marked(&second, &quote), second);
    }

    /// A pasted log. The time must not grow with the square of its lines.
    #[test]
    fn a_long_message_that_repeats_itself_is_marked_in_no_time() {
        let text = "- The backups run on Mondays.\n--\nNoted\n".repeat(8_000);
        let started = std::time::Instant::now();
        let over = over(&["- The backups run on Mondays."]);
        let flat = flat(&text);
        let all = parts(&text, &over);
        assert_eq!(all.len(), 8_000);
        assert!(all.iter().all(|(part, _)| &flat[part.clone()] == "- The backups run on Mondays."));
        assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
    }

    #[test]
    fn a_sentence_that_the_excerpt_cuts_is_marked_as_far_as_it_is_there() {
        let text = "Hello. The office in São Paulo closes at six. Bye.";
        let over = over(&["The office in São Paulo closes at six."]);
        let parts = parts(text, &over);
        let end = text.find("closes").unwrap();
        assert_eq!(shown(text, 0..end + 2, &parts), "Hello. [over: The office in São Paulo cl]...");
        assert_eq!(shown(text, end..text.len(), &parts), "...[over: closes at six.] Bye.");
        assert_eq!(shown(text, end..end + 6, &parts), "...[over: closes]...");
        assert_eq!(shown(text, 0..6, &parts), "Hello....");
    }
}
