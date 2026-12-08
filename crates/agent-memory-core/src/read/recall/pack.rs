//! Packing and rendering of `recall` (recall §10, interfaces §9): RULES outside the fence, never
//! dropped; inside the fence CONFLICTS (never dropped), then the memories in descending final score
//! up to `k`, packed greedily within `max_tokens`, whole lines only, grouped for display (FACTS,
//! EVENTS, LESSONS, PREFERENCES, STALE, SUSPECT, UNTRUSTED), and a last `NOT IN MEMORY` line.
//! The typed result is exactly this selection, whatever `render` is.

use agent_memory_proto::time::format_day;
use agent_memory_proto::v1 as wire;

use super::episodes::{Snippet, BUDGET_SHARE, MAX_SNIPPETS};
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

/// One memory's line: events carry their date.
pub fn line_of(m: &Memory) -> String {
    let date = (m.kind() == Kind::Event).then(|| format_day(m.valid_from));
    memory_line(&m.r#ref, date.as_deref(), &cut_gist(&m.text, &m.r#ref), m.trust)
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

/// Packs the ranked memories within `max_tokens` and `k` after the never-dropped parts.
#[allow(clippy::too_many_arguments)]
pub fn pack(
    rules: &[Delivery],
    conflicts: &[wire::Conflict],
    reminders: &[String],
    ranked: Vec<(Memory, f64)>,
    unmatched: &[String],
    k: usize,
    max_tokens: u32,
    relationship: &[String],
    evidence: &[Snippet],
) -> Packed {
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
    // remaining budget first.
    let mut fence = fence;
    let mut rel_open = false;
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
    // EVIDENCE (recall §10 step 4): at most 3 snippets within 20 % of what the never-dropped parts
    // leave, before the memories; nothing changes when there are none.
    let share = (f64::from(max_tokens.saturating_sub(used)) * BUDGET_SHARE) as u32;
    let mut spent = 0;
    for s in evidence.iter().take(MAX_SNIPPETS) {
        let line = s.line();
        let mut c = cost(&line);
        if out.evidence.is_empty() {
            c += cost("EVIDENCE") + fence;
        }
        if spent + c > share {
            continue;
        }
        spent += c;
        if out.evidence.is_empty() {
            fence = 0;
        }
        text.line("EVIDENCE", line);
        out.evidence.push(s.clone());
    }
    used += spent;
    let mut opened: Vec<&str> = Vec::new();
    for (m, score) in ranked {
        if out.memories.len() >= k {
            break;
        }
        let sec = section(&m);
        let line = line_of(&m);
        let mut c = cost(&line);
        if !opened.contains(&sec) {
            c += cost(sec);
            if opened.is_empty() {
                c += fence;
            }
        }
        if used + c > max_tokens {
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
    out.text = text.render();
    out.tokens = estimate_tokens(&out.text);
    out
}
