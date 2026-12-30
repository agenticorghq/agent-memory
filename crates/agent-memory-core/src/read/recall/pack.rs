//! Packing and rendering of `recall` (recall §10, interfaces §9): RULES outside the fence, never
//! dropped; inside the fence CONFLICTS (never dropped), then memories in retrieval or event comparison order
//! up to `k`, packed greedily within `max_tokens`, whole lines only, grouped for display (FACTS,
//! EVENTS, LESSONS, PREFERENCES, STALE, SUSPECT, UNTRUSTED), and a last `NOT IN MEMORY` line;
//! under the fence what the memories are worth ([`Verdict`]).
//! The typed result is exactly this selection, whatever `render` is.

use std::collections::HashSet;

use agent_memory_proto::time::format_day;
use agent_memory_proto::v1 as wire;

use super::episodes::{preview_chars, Snippet, BUDGET_SHARE, GENERATOR, MAX_SNIPPETS_ONELINE, ONELINE_PREVIEW_CHARS};
use super::verdict::Verdict;
use crate::model::enums::{Kind, Status, Trust};
use crate::read::walk::{self, Delivery};
use crate::render::{memory_line, rule_line, Text, SECTIONS};
use crate::sanitize::{for_render, FENCE_CLOSE, FENCE_OPEN};
use crate::storage::*;
use crate::text::estimate_tokens;

/// A gist longer than this is cut at a character boundary with `... (get <ref>)`.
pub const GIST_MAX: usize = 400;

/// What packing selected.
#[derive(Debug, Default)]
pub struct Packed {
    pub memories: Vec<(Memory, f64)>,
    /// The episode snippets packed as EVIDENCE (recall §10 step 4).
    pub evidence: Vec<Snippet>,
    pub text: String,
    pub tokens: u32,
    pub truncated: bool,
    pub dropped: u32,
    pub rules_over_budget: bool,
}

// SPEC: interfaces §9 lists FACTS, EVENTS, LESSONS and PREFERENCES but no section for
// observations; E1b renders them under FACTS.
/// The display section of a memory.
pub fn section(m: &Memory) -> &'static str {
    if m.stale {
        "STALE"
    } else if m.status == Status::Suspect {
        "SUSPECT"
    } else if m.trust == Trust::External {
        "UNTRUSTED"
    } else {
        match m.kind() {
            Kind::Event => "EVENTS",
            Kind::Lesson => "LESSONS",
            Kind::Preference => "PREFERENCES",
            _ => "FACTS",
        }
    }
}

/// A gist cut at a character boundary within 400 bytes, with the ref to get the rest.
pub fn cut_gist(text: &str, r#ref: &str) -> String {
    if text.len() <= GIST_MAX {
        return text.to_string();
    }
    let mut end = GIST_MAX;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}... (get {})", &text[..end], r#ref)
}

/// How long before `now` a time is, in whole UTC days, as an agent reads it.
pub fn age(ms: Millis, now: Millis) -> String {
    const DAY: i64 = 86_400_000;
    match now.div_euclid(DAY) - ms.div_euclid(DAY) {
        0 => "today".into(),
        1 => "yesterday".into(),
        -1 => "tomorrow".into(),
        d if d > 1 => format!("{d} days ago"),
        d => format!("in {} days", -d),
    }
}

/// The claim a memory states, for the newest / older marks: its subject (node, or name key before
/// the link stage) and predicate.
fn claim_of(m: &Memory) -> Option<(String, String)> {
    let t = m.triple.as_ref()?;
    let subject = match m.subject_rid {
        Some(n) => format!("n:{}", n.0),
        None => format!("k:{}", crate::text::name_key(&t.subject)),
    };
    Some((subject, t.predicate.clone()))
}

/// Marks for memories that state the same claim (subject and predicate) as another candidate:
/// `newest of N` for the one that became true last, `older` for the rest, so a reader takes the
/// current value of something that changed (round 25). Single-valued claims are already collapsed
/// (§3.3); these are the multi-valued ones and claims the registry does not know.
pub fn claim_marks(ranked: &[(Memory, f64)]) -> std::collections::HashMap<MemRid, String> {
    let mut groups: std::collections::HashMap<(String, String), Vec<&Memory>> = std::collections::HashMap::new();
    for (m, _) in ranked {
        if let Some(k) = claim_of(m) {
            groups.entry(k).or_default().push(m);
        }
    }
    let mut out = std::collections::HashMap::new();
    for ms in groups.values().filter(|g| g.len() > 1) {
        let newest = ms.iter().max_by_key(|m| (m.valid_from, m.rid)).map(|m| m.rid);
        for m in ms {
            let mark = if Some(m.rid) == newest {
                format!("newest of {}", ms.len())
            } else {
                "older".to_string()
            };
            out.insert(m.rid, mark);
        }
    }
    out
}

/// One memory's line at `now`: an event carries its day and how long ago it was; a claim carries
/// since when it holds, and its mark when another candidate states the same claim (round 25:
/// relative dates spare the reader date arithmetic, the marks tell it which value is current).
pub fn line_of(m: &Memory, now: Millis, mark: Option<&str>) -> String {
    let gist = cut_gist(&m.text, &m.r#ref);
    if m.kind() == Kind::Event {
        let date = format!("{}, {}", format_day(m.valid_from), age(m.valid_from, now));
        let text = match mark {
            Some(k) => format!("{gist} ({k})"),
            None => gist,
        };
        return memory_line(&m.r#ref, Some(&date), &text, m.trust);
    }
    let text = match (m.triple.is_some(), mark) {
        (true, Some(k)) => format!("{gist} (since {}, {}; {k})", format_day(m.valid_from), age(m.valid_from, now)),
        (true, None) => format!("{gist} (since {}, {})", format_day(m.valid_from), age(m.valid_from, now)),
        (false, Some(k)) => format!("{gist} ({k})"),
        (false, None) => gist,
    };
    memory_line(&m.r#ref, None, &text, m.trust)
}

// SPEC: recall §8 delivers proposed rules as `PROPOSED RULE (unconfirmed)` in `recall` and
// `context` deltas; E1b delivers a matched proposed rule (P2 suggestions) typed with
// `proposed: true` and that label, and `context`'s pinned block holds active always-rules only.
/// A delivered rule's RULES line; a rule reached by the walk names its path.
pub fn delivered_line(d: &Delivery) -> String {
    let r = &d.rule;
    let mut line = rule_line(
        &r.rule.r#ref,
        r.rule.polarity,
        &r.target_name,
        r.applies_name.as_deref(),
        &r.rule.text,
    );
    if r.rule.status == Status::Proposed {
        line = line.replacen(" FORBID ", " PROPOSED RULE (unconfirmed) FORBID ", 1).replacen(
            " REQUIRE ",
            " PROPOSED RULE (unconfirmed) REQUIRE ",
            1,
        );
    }
    if !d.path.is_empty() {
        line.push_str(&format!(" (via {})", walk::path_text(&d.path)));
    }
    line
}

fn cost(line: &str) -> u32 {
    estimate_tokens(line) + estimate_tokens("\n")
}

/// One memory's compact `--oneline` line: provenance, `get` drill-down ref, and opening ~120 chars.
pub fn oneline_of(m: &Memory) -> String {
    let preview = preview_chars(&m.text, ONELINE_PREVIEW_CHARS);
    let untrusted = if m.trust == Trust::External { " [untrusted]" } else { "" };
    format!(
        "- {} {} {}{untrusted} [get {}] \"{}\"",
        m.r#ref,
        format_day(m.valid_from),
        m.kind().word(),
        m.r#ref,
        for_render(&preview).replace('"', "'"),
    )
}

/// Packs the ranked memories within `max_tokens` and `k`, supporting compact `--oneline` mode
/// and deduplicated exchange framing on full episode hits. `indexing` is the line that says the newest
/// memories are still being indexed, or empty: like the verdict it takes the room of further memories,
/// never of the best one, and is left out when it does not fit.
#[allow(clippy::too_many_arguments)]
pub fn pack_with_mode(
    rules: &[Delivery],
    conflicts: &[wire::Conflict],
    reminders: &[String],
    ranked: Vec<(Memory, f64)>,
    unmatched: &[String],
    k: usize,
    max_tokens: u32,
    relationship: &[String],
    evidence: &[Snippet],
    now: Millis,
    notes: &std::collections::HashMap<MemRid, String>,
    verdict: Verdict<'_>,
    oneline: bool,
    indexing: &str,
) -> Packed {
    // Marks among what can be packed: a memory is never marked older than one the reader cannot see.
    let marks = claim_marks(&ranked[..ranked.len().min(k)]);
    let mut text = Text::new();
    for d in rules {
        text.rule(delivered_line(d));
    }
    for c in conflicts {
        text.line("CONFLICTS", format!("- {}", walk::conflict_line(c)));
    }
    // REMINDERS (fired watchpoints, at most 5) are never dropped (recall §10 step 2).
    for r in reminders {
        text.line("REMINDERS", r.clone());
    }
    if !unmatched.is_empty() {
        let words: Vec<String> = unmatched.iter().map(|w| for_render(w)).collect();
        text.line("_NOT_IN_MEMORY", format!("NOT IN MEMORY: {}", words.join(", ")));
    }
    // SPEC: recall §8 warns `rules_over_budget` when rules exceed `max_tokens`; E1b counts the
    // never-dropped part (rules, conflicts and the NOT IN MEMORY line) against it.
    let base = estimate_tokens(&text.render());
    let fence = if conflicts.is_empty() && unmatched.is_empty() && reminders.is_empty() {
        cost(FENCE_OPEN) + cost(FENCE_CLOSE)
    } else {
        0
    };
    let mut out = Packed {
        rules_over_budget: base > max_tokens,
        ..Default::default()
    };
    let mut used = base;
    // RELATIONSHIP lines for spotted people and agents (recall §10 step 3): at most 2, from the
    // remaining budget first (skipped in compact `--oneline` scan mode).
    let mut fence = fence;
    let mut rel_open = false;
    if !oneline {
        for l in relationship.iter().take(2) {
            let mut c = cost(l);
            if !rel_open {
                c += cost("RELATIONSHIP") + fence;
            }
            if used + c > max_tokens {
                continue;
            }
            used += c;
            if !rel_open {
                rel_open = true;
                fence = 0;
            }
            text.line("RELATIONSHIP", l.clone());
        }
    }
    // EVIDENCE (recall §10 step 4): in full mode as many snippets as fit into 30 % of the remaining
    // budget (one that answers may take more), with deduplicated exchange framing attached when
    // space remains; in `--oneline` mode up to 8 compact one-line hits within 50 % of remaining
    // budget for cheap scanning.
    let ev_cap = if oneline { MAX_SNIPPETS_ONELINE } else { GENERATOR as usize };
    let ev_share = if oneline { 0.5 } else { BUDGET_SHARE };
    let written = |m: &Memory| {
        let mut line = if oneline {
            oneline_of(m)
        } else {
            line_of(m, now, marks.get(&m.rid).map(String::as_str))
        };
        // F1: a memory demoted by a feedback mark says so (model::feedback::note).
        if let Some(n) = notes.get(&m.rid) {
            line.push(' ');
            line.push_str(n);
        }
        line
    };
    // What answers comes first, and only it may take more than the share, with what was said around it.
    let answers: u32 = ranked
        .iter()
        .take(k)
        .filter(|(m, _)| verdict.is_about(m.rid))
        .map(|(m, _)| cost(section(m)) + cost(&written(m)))
        .sum();
    let room = max_tokens.saturating_sub(used + answers);
    let share = (f64::from(room) * ev_share) as u32;
    let above = !(rules.is_empty() && conflicts.is_empty() && reminders.is_empty());
    let named = verdict.line(&verdict.refs(&ranked, evidence), true, above).map_or(0, |l| cost(&l));
    let about = |s: &&Snippet| verdict.is_about_message(s);
    let mut found: Vec<&Snippet> = evidence.iter().collect();
    found.sort_by_key(|s| !about(s));
    found.truncate(ev_cap);
    let mut spent = 0;
    // Framing never repeats a message that is in the same reply.
    let mut emitted: HashSet<(EpisodeRid, u32)> = HashSet::new();
    let mut lines: Vec<(Snippet, String)> = Vec::new();
    for s in found {
        let line = if oneline { s.oneline() } else { s.line() };
        let mut c = cost(&line);
        if spent == 0 {
            c += cost("EVIDENCE") + fence;
        }
        if spent + c > if about(&s) { room } else { share } {
            continue;
        }
        spent += c;
        fence = 0;
        emitted.insert(s.place());
        lines.push((s.clone(), line));
    }
    for (mut s, line) in lines {
        text.line("EVIDENCE", line);
        let limit = if about(&&s) { share.max(room.saturating_sub(named)) } else { share };
        for f in std::mem::take(&mut s.framing) {
            let fline = s.format_framing_line(&f);
            let fc = cost(&fline);
            if oneline || spent + fc > limit || !emitted.insert((s.hit.episode, f.seq)) {
                continue;
            }
            spent += fc;
            text.line("EVIDENCE", fline);
            s.framing.push(f);
        }
        out.evidence.push(s);
    }
    used += spent;
    // The verdict's line takes the room of memories that are only related, or that nothing judged.
    let found = !ranked.is_empty() || !evidence.is_empty();
    let reserved = verdict
        .line(&verdict.refs(&ranked, &out.evidence), true, above)
        .map_or(0, |l| cost(&l))
        + if indexing.is_empty() { 0 } else { cost(indexing.trim_end()) };
    // An answer is worth more than what it was about, and so is the line that names it.
    let mut waiting = answers + reserved;
    let mut opened: Vec<&str> = Vec::new();
    for (m, score) in ranked {
        if out.memories.len() >= k {
            break;
        }
        let sec = section(&m);
        let mut line = written(&m);
        let mut head = 0;
        if !opened.contains(&sec) {
            head += cost(sec);
            if opened.is_empty() {
                head += fence;
            }
        }
        // The best memory stays, unless a message has the answer.
        let first = out.memories.is_empty() && !out.evidence.iter().any(|s| verdict.is_about_message(s));
        let room = if first || verdict.is_about(m.rid) {
            max_tokens
        } else {
            max_tokens.saturating_sub(reserved)
        };
        if verdict.is_about(m.rid) {
            waiting = waiting.saturating_sub(cost(sec) + cost(&line));
        }
        if let Some(asked) = verdict.asked.get(&m.rid).filter(|_| !oneline) {
            let longer = format!("{line} {asked}");
            if used + head + cost(&longer) + waiting <= max_tokens {
                line = longer;
            }
        }
        let c = head + cost(&line);
        if used + c > room {
            out.truncated = true;
            out.dropped += 1;
            continue;
        }
        used += c;
        if !opened.contains(&sec) {
            opened.push(sec);
        }
        debug_assert!(SECTIONS.contains(&sec));
        text.line(sec, line);
        out.memories.push((m, score));
    }
    let verdict = if out.memories.is_empty() && out.evidence.is_empty() {
        verdict.without_memories(found)
    } else {
        verdict
    };
    let refs = verdict.refs(&out.memories, &out.evidence);
    let others = out.memories.iter().any(|(m, _)| !verdict.is_about(m.rid)) || out.evidence.iter().any(|s| !verdict.is_about_message(s));
    if let Some(line) = verdict.line(&refs, others, above).filter(|l| used + cost(l) <= max_tokens) {
        used += cost(&line);
        text.after(line);
    }
    if !indexing.is_empty() && used + cost(indexing.trim_end()) <= max_tokens {
        text.after(indexing.trim_end().to_string());
    }
    out.text = text.render();
    out.tokens = estimate_tokens(&out.text);
    out
}

#[cfg(test)]
mod line_tests {
    use super::*;

    const DAY: i64 = 86_400_000;

    #[test]
    fn ages_read_as_an_agent_would() {
        let now = 100 * DAY + 5_000;
        assert_eq!(age(now - 1_000, now), "today");
        assert_eq!(age(now - DAY, now), "yesterday");
        assert_eq!(age(now - 35 * DAY, now), "35 days ago");
        assert_eq!(age(now + DAY, now), "tomorrow");
        assert_eq!(age(now + 3 * DAY, now), "in 3 days");
    }
}
