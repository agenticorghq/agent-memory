//! Lexical-semantic and bounded-span alignment helpers for chronology verification.
//!
//! All functions here operate strictly AFTER event eligibility, polarity/tentative
//! filtering, actor/role binding, and day-proof validation. They never fabricate
//! missing events, override denials or tentative claims, or bridge conflicting
//! sibling modifiers.

use std::collections::BTreeSet;

use super::{
    calendar_word, event_term, fts,
    occurrence::DayProof,
    source::{source_clauses, Assertion, Clause},
    terms, Memory,
};
use crate::read::recall::decision::{lexicon::semantic as lex, semantic::SpanAligner};

fn raw_words(text: &str) -> Vec<String> {
    fts::unicode61(text).into_iter().map(|t| t.text).collect()
}

/// True if `q_word` (raw or stemmed) matches any word in `event_raw` / `event_stems`
/// via exact stem equality or Princeton WordNet 3.0 `related` (synonym, `+` derivation,
/// or 1-2 hop specific hypernym/troponym).
pub(super) fn word_matches(q_raw: &str, event_raw: &[String], event_stems: &BTreeSet<String>) -> bool {
    let q_stem = event_term(q_raw);
    if event_stems.contains(&q_stem) || event_stems.contains(q_raw) {
        return true;
    }
    event_raw.iter().any(|w| lex::related(q_raw, w))
}

/// True when any content word in `query_raw` is a concrete mutually exclusive sibling
/// (e.g. different color, weekday, direction, or appliance) of an unmatched word in `event_raw`.
pub(super) fn has_sibling_conflict(query_raw: &[&str], event_raw: &[String]) -> bool {
    for &q in query_raw {
        if q.len() < 3 || event_raw.iter().any(|e| e == q || lex::related(q, e)) {
            continue;
        }
        if event_raw.iter().any(|e| lex::siblings_conflict(q, e)) {
            return true;
        }
    }
    false
}

/// True when a milestone clause represents an actual completed action rather than a
/// planning, stative, or discussion verb.
pub(super) fn is_completed_event(clause: &Clause, event_text: &str) -> bool {
    if clause.assertion != Assertion::Event {
        return false;
    }
    let has_verified_action = clause
        .actions
        .iter()
        .any(|(a, _)| a.date != DayProof::Unverified && !lex::is_stative_or_plan_verb(&a.predicate));
    if has_verified_action {
        return true;
    }
    clause.date != DayProof::Unverified
        && raw_words(event_text)
            .iter()
            .any(|w| super::occurrence::past_form(w) && !lex::is_stative_or_plan_verb(w))
}

fn local_topic_matches(
    non_actor_q: &[&str],
    local_stems: &BTreeSet<String>,
    ev_raw: &[String],
    event: &Memory,
    actor_terms: &BTreeSet<String>,
    all_events: &[&Memory],
    aligner: &SpanAligner<'_>,
) -> bool {
    if has_sibling_conflict(non_actor_q, ev_raw) {
        return false;
    }
    let local_raw: Vec<String> = ev_raw
        .iter()
        .filter(|w| local_stems.contains(&event_term(w)))
        .cloned()
        .collect();
    let mut unmatched = Vec::new();
    let mut matched_non_actor = 0usize;
    for &w in non_actor_q {
        if word_matches(w, &local_raw, local_stems) {
            matched_non_actor += 1;
        } else {
            unmatched.push(w);
        }
    }
    if unmatched.is_empty() {
        return matched_non_actor > 0 || actor_terms.len() >= 2;
    }
    // Allow at most one non-conflicting context modifier when >= 2 non-actor topic words
    // already match directly AND that modifier is attested on another event for the same
    // actor sharing >= 2 topic terms (e.g. "honey" from an earlier harvest step).
    if unmatched.len() == 1 && matched_non_actor >= 2 {
        let missing = unmatched[0];
        let missing_stem = event_term(missing);
        let shared_sibling = all_events.iter().any(|other| {
            if other.rid == event.rid {
                return false;
            }
            let other_raw = raw_words(&other.text);
            let other_stems = terms(other_raw.iter().map(String::as_str));
            actor_terms.is_subset(&other_stems)
                && (other_stems.contains(&missing_stem) || other_raw.iter().any(|w| lex::related(missing, w)))
                && non_actor_q
                    .iter()
                    .filter(|&&w| w != missing && word_matches(w, &other_raw, &other_stems))
                    .count()
                    >= 2
        });
        if shared_sibling {
            return true;
        }
        let q_span = non_actor_q.join(" ");
        if aligner.similar(&q_span, &event.text, 0.72) {
            return true;
        }
    }
    false
}

/// Checks whether a window-bounded event clause satisfies an open milestone / relative-date
/// query's topic using exact stems, WordNet semantic relatedness, and (for at most one
/// non-conflicting context modifier) shared same-actor event context. Always binds
/// `actor` to the local action's own actor so split/visitor clauses cannot leak.
#[allow(clippy::too_many_arguments)]
pub(super) fn window_topic_matches(
    subject_raw: &[&str],
    topic: &BTreeSet<String>,
    actor: Option<&BTreeSet<String>>,
    clause: &Clause,
    event: &Memory,
    all_events: &[&Memory],
    aligner: &SpanAligner<'_>,
) -> bool {
    if topic.is_empty() {
        return false;
    }
    let ev_raw = raw_words(&event.text);
    let q_raw: Vec<&str> = subject_raw
        .iter()
        .enumerate()
        .filter(|&(i, w)| !calendar_word(subject_raw, i) && topic.contains(&event_term(w)))
        .map(|(_, &w)| w)
        .collect();
    if q_raw.is_empty() {
        return false;
    }
    let actor_terms = actor.cloned().unwrap_or_default();
    let non_actor_q: Vec<&str> = q_raw
        .iter()
        .copied()
        .filter(|w| !actor_terms.contains(&event_term(w)))
        .collect();
    if !actor_terms.is_empty() {
        return clause.actions.iter().any(|(a, local)| {
            a.date != DayProof::Unverified
                && a.actor == actor_terms
                && !lex::is_stative_or_plan_verb(&a.predicate)
                && local_topic_matches(&non_actor_q, local, &ev_raw, event, &actor_terms, all_events, aligner)
        });
    }
    local_topic_matches(&non_actor_q, &clause.literal, &ev_raw, event, &actor_terms, all_events, aligner)
}

/// Handles single-state outage/closure duration questions like:
/// "For how many days was the cooperative freezer alarm offline while X checked it?"
/// Requires exactly two verified dated events for the same subject where the earlier
/// event marks shutdown/out-of-service/offline/close and the later restores/reopens it.
pub(super) fn state_duration_pair(words: &[&str], events: &[&Memory]) -> Option<[crate::model::memory::MemRid; 2]> {
    let asks_days = words.windows(2).any(|w| w == ["how", "many"]) && words.contains(&"days");
    let outage_word = words
        .iter()
        .any(|w| matches!(*w, "offline" | "down" | "closed" | "shut" | "out" | "inactive" | "suspended"));
    if !asks_days || !outage_word || events.len() < 2 {
        return None;
    }
    let q_terms = terms(
        words
            .iter()
            .copied()
            .filter(|w| !matches!(*w, "offline" | "down" | "closed" | "shut" | "out" | "inactive" | "suspended" | "while" | "when")),
    );
    if q_terms.len() < 2 {
        return None;
    }
    let is_start = |text: &str| {
        let lower = text.to_ascii_lowercase();
        lower.contains("offline")
            || lower.contains("out of service")
            || lower.contains("shut down")
            || lower.contains("shutdown")
            || lower.contains("closed")
            || lower.contains("suspended")
            || lower.contains("decommissioned")
    };
    let is_end = |text: &str| {
        let lower = text.to_ascii_lowercase();
        lower.contains("restored")
            || lower.contains("back in service")
            || lower.contains("back online")
            || lower.contains("reopened")
            || lower.contains("resumed")
            || lower.contains("returned to service")
    };
    let mut starts = Vec::new();
    let mut ends = Vec::new();
    for &ev in events {
        let clauses = source_clauses(ev);
        if !clauses
            .iter()
            .any(|c| c.assertion == Assertion::Event && c.actions.iter().any(|(a, _)| a.date != DayProof::Unverified))
        {
            continue;
        }
        let ev_raw = raw_words(&ev.text);
        let ev_stems = terms(ev_raw.iter().map(String::as_str));
        let hits = q_terms.iter().filter(|t| ev_stems.contains(*t)).count();
        if hits < 2 {
            continue;
        }
        if is_start(&ev.text) && !is_end(&ev.text) {
            starts.push(ev);
        } else if is_end(&ev.text) && !is_start(&ev.text) {
            ends.push(ev);
        }
    }
    if starts.len() == 1 && ends.len() == 1 && starts[0].rid != ends[0].rid && starts[0].valid_from < ends[0].valid_from {
        return Some([starts[0].rid, ends[0].rid]);
    }
    None
}

/// Forward-only explicit date inheritance for 2-sentence event records where sentence 1
/// explicitly proves `event.valid_from` as an intransitive/patient occurrence (e.g.
/// "Little Tern went back on the water on {date}. Nessa Wardle finished the first test row...").
/// Never propagates backward or copies verbs/actions across sentences.
pub(super) fn inherit_companion_date(event: &Memory, sentences: &[&str], clauses: &mut [Clause]) {
    if sentences.len() != 2 || clauses.len() != 2 {
        return;
    }
    let s0_explicit = clauses[0].assertion == Assertion::Event
        && (clauses[0].date == DayProof::Explicit || clauses[0].actions.iter().any(|(a, _)| a.date == DayProof::Explicit));
    let s1_undated = {
        let ts = fts::unicode61(sentences[1]);
        !ts.is_empty() && super::occurrence::day_proof(event, sentences[1], &ts) == DayProof::Stored
    };
    if !s0_explicit || !s1_undated || clauses[1].assertion != Assertion::Event || clauses[1].actions.is_empty() {
        return;
    }
    let s0_actor_conflict = clauses[0].actions.iter().any(|(a0, _)| {
        clauses[1]
            .actions
            .iter()
            .any(|(a1, _)| !a0.actor.is_empty() && !a1.actor.is_empty() && a0.actor != a1.actor && !a0.object.is_empty())
    });
    if s0_actor_conflict {
        return;
    }
    let s0_verbs: BTreeSet<String> = clauses[0]
        .actions
        .iter()
        .flat_map(|(a, _)| a.wording.iter().cloned().chain(std::iter::once(a.predicate.clone())))
        .collect();
    let s0_context: BTreeSet<String> = clauses[0]
        .literal
        .iter()
        .filter(|w| !s0_verbs.contains(*w))
        .cloned()
        .collect();
    if clauses[1].date == DayProof::Unverified {
        clauses[1].date = DayProof::Explicit;
    }
    clauses[1].literal.extend(s0_context.iter().cloned());
    for (a, local) in &mut clauses[1].actions {
        if a.date == DayProof::Unverified {
            a.date = DayProof::Explicit;
        }
        local.extend(s0_context.iter().cloned());
    }
}
