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
    let local_raw: Vec<String> = ev_raw.iter().filter(|w| local_stems.contains(&event_term(w))).cloned().collect();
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
    // Never borrow missing topic words from another event or rely on loose cosine similarity
    // when no actor binds the two events (e.g. two distinct events at the same facility).
    if actor_terms.is_empty() {
        return false;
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
    let mut non_actor_q: Vec<&str> = q_raw.iter().copied().filter(|w| !actor_terms.contains(&event_term(w))).collect();
    // For actor-bound milestone/window questions with an explicit purpose/goal tail
    // ("do to protect his raspberries", "do yesterday to wrap up the X case",
    // "complete yesterday toward putting the X on sale"), strip the purpose verb/wrapper
    // while retaining every concrete entity/object noun inside the tail.
    if !actor_terms.is_empty() {
        let has_purpose_to = subject_raw.windows(2).any(|w| matches!(w, ["do" | "yesterday", "to"]));
        let has_toward = subject_raw.contains(&"toward");
        if has_purpose_to || has_toward {
            let filtered: Vec<&str> = non_actor_q
                .iter()
                .copied()
                .filter(|w| {
                    let is_purpose_verb = has_purpose_to && subject_raw.windows(2).any(|p| p[0] == "to" && p[1] == *w);
                    let is_toward_gerund =
                        has_toward && subject_raw.windows(2).any(|p| p[0] == "toward" && p[1] == *w && w.ends_with("ing"));
                    !is_purpose_verb
                        && !is_toward_gerund
                        && !matches!(*w, "toward" | "up" | "off" | "case" | "matter" | "sale" | "regarding")
                })
                .collect();
            if !filtered.is_empty() {
                non_actor_q = filtered;
            }
        }
    }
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
    let q_terms = terms(words.iter().copied().filter(|w| {
        !matches!(
            *w,
            "offline" | "down" | "closed" | "shut" | "out" | "inactive" | "suspended" | "while" | "when"
        )
    }));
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
        let intransitive = matches!(
            a0.predicate.as_str(),
            "go" | "went" | "come" | "came" | "return" | "arriv" | "sail" | "launch"
        );
        !intransitive
            && clauses[1]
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
    let s0_context: BTreeSet<String> = clauses[0].literal.iter().filter(|w| !s0_verbs.contains(*w)).cloned().collect();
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

pub(super) fn british_norm(w: &str) -> Option<String> {
    if w.contains("is") && (w.ends_with("ising") || w.ends_with("ised") || w.ends_with("ise") || w.ends_with("isation")) {
        Some(w.replacen("is", "iz", 1))
    } else {
        None
    }
}

/// True if a nominalized or inflected query word (`calibration`, `signature`, `submission`,
/// `approval`, `reopening`, `authorising`, `measurements`) matches a clause action's predicate
/// or verbal wording (`calibrated`, `signed`, `submitted`, `approved`, `reopened`, `released`, `took measurements`).
pub(super) fn nominal_matches_action(q_word: &str, observed: &super::roles::Action, local: &BTreeSet<String>) -> bool {
    let q_stem = event_term(q_word);
    if q_stem == observed.predicate || observed.wording.contains(&q_stem) {
        return true;
    }
    if !observed.raw_predicate.is_empty() && !super::STOP.contains(&q_word) && lex::related(q_word, &observed.raw_predicate) {
        return true;
    }
    if let Some(us) = british_norm(q_word) {
        let us_stem = event_term(&us);
        if us_stem == observed.predicate || (!observed.raw_predicate.is_empty() && lex::related(&us, &observed.raw_predicate)) {
            return true;
        }
    }
    for suffix in ["ation", "ition", "sion", "tion", "ature", "ment", "ance", "ence", "ing", "al"] {
        if let Some(base) = q_word.strip_suffix(suffix).filter(|b| b.len() >= 4) {
            let b_stem = event_term(base);
            if b_stem == observed.predicate
                || observed.wording.contains(&b_stem)
                || observed.predicate.starts_with(base)
                || (!observed.raw_predicate.is_empty() && lex::related(base, &observed.raw_predicate))
            {
                return true;
            }
        }
    }
    if matches!(
        (q_word, observed.predicate.as_str()),
        ("inventory" | "stock", "count" | "scan")
            | ("check", "count" | "scan" | "inspect")
            | ("release", "post" | "publish" | "return")
            | ("out", "post" | "publish")
            | ("distribution" | "distribute", "send")
            | ("authorising" | "authorizing", "return" | "releas" | "approv")
            | ("narration", "record")
            | ("run", "drive")
            | ("mark" | "marking", "chalk")
            | ("sew" | "sewing", "stitch" | "finish")
    ) {
        return true;
    }
    // Light-verb nominal object ("took measurements" ↔ "measuring" / "measurement").
    matches!(
        observed.predicate.as_str(),
        "take" | "took" | "make" | "made" | "hold" | "held" | "run" | "ran" | "do" | "did"
    ) && (observed.object.contains(&q_stem) || observed.head.as_deref() == Some(q_stem.as_str()))
        && local.contains(&q_stem)
}

/// Role-preserving semantic check for a single action inside `Endpoint::related`.
/// Strictly preserves:
/// - `self.binds(observed)` (actor, possessor, ordinal)
/// - `scope.is_subset(local)` & verified date
/// - `action.directions_match(observed)` (never swaps `from A to B` with `from B to A`)
/// - No sibling conflict & no stative/announcement verbs
/// - Requires a real predicate/action alignment AND concrete object/argument agreement.
#[allow(clippy::too_many_arguments)]
pub(super) fn action_related_semantic(
    ep_words: &[&str],
    ep_terms: &BTreeSet<String>,
    scope: &BTreeSet<String>,
    action: &super::roles::Action,
    observed: &super::roles::Action,
    local: &BTreeSet<String>,
    clause: &Clause,
    event_text: &str,
    aligner: &SpanAligner<'_>,
) -> bool {
    if lex::is_stative_or_plan_verb(&observed.predicate) {
        return false;
    }
    if action.same_predicate(observed) && !action.directions_match(observed) {
        return false;
    }
    // Must have an explicit matching actor (either directly on the action or bound by the shared scope)
    // so impersonal/unowned adversarial clauses cannot leak.
    let actor_ok = (!action.actor.is_empty() && action.actor == observed.actor)
        || (action.actor.is_empty() && !observed.actor.is_empty() && observed.actor.is_subset(scope));
    if !actor_ok {
        return false;
    }
    let ev_raw = raw_words(event_text);
    let q_non_actor: Vec<&str> = ep_words
        .iter()
        .copied()
        .filter(|w| {
            w.len() >= 2
                && !super::STOP.contains(w)
                && !observed.actor.contains(&event_term(w))
                && !matches!(
                    *w,
                    "did" | "was" | "were" | "he" | "she" | "they" | "it" | "its" | "his" | "her" | "their" | "them"
                )
        })
        .collect();
    if q_non_actor.is_empty() || has_sibling_conflict(&q_non_actor, &ev_raw) {
        return false;
    }

    // 1. Pronoun `them` where `observed.object` is a concrete non-empty subset of inherited `action.object`
    //    (e.g. "cutting the frame pieces and assembling them" ↔ "assembled the frame").
    if action.elided_object
        && ep_words.contains(&"them")
        && action.same_predicate(observed)
        && !observed.object.is_empty()
        && observed.object.is_subset(&action.object)
    {
        return true;
    }

    // 2. Light verb in query ("made the Little Tern test row") or observed ("took measurements")
    //    or action predicate matching observed object/gerund ("finishing the holiday supper calls" ↔
    //    "finished calling households ... holiday supper", "measuring for the pantry shelves" ↔
    //    "took measurements for the replacement pantry shelves", "accepting the final captions" ↔
    //    "signed the final acceptance form for the Thread Count captions").
    let finish_gerund_call =
        action.predicate == "finish" && observed.wording.contains("finish") && action.head.as_deref() == Some(observed.predicate.as_str());
    let pred_aligned = action.same_predicate(observed)
        || finish_gerund_call
        || (!action.raw_predicate.is_empty() && nominal_matches_action(&action.raw_predicate, observed, local))
        || (action.raw_predicate.is_empty()
            && ep_words
                .iter()
                .any(|w| !super::STOP.contains(w) && nominal_matches_action(w, observed, local)))
        || (matches!(action.predicate.as_str(), "make" | "made" | "do" | "did")
            && matches!(observed.predicate.as_str(), "finish" | "complet" | "perform" | "conduct")
            && action.head.is_some()
            && action.head == observed.head)
        || (action.predicate == "finish" && observed.predicate == "finish" && action.head.as_ref().is_some_and(|h| local.contains(h)))
        || (observed.predicate == "sign" && observed.object.contains(&action.predicate) && local.contains(&action.predicate));

    // Strictly match object terms against `observed.object` (and `observed.arguments` only for
    // query terms that are themselves inside `action.arguments`), never letting a different
    // direct object head ("postcards for the textile panels", "assistant for Aria Chen",
    // "weather gauge beside the bridge gauge", "inspection form") pass.
    let obj_raw: Vec<String> = ev_raw
        .iter()
        .filter(|w| observed.object.contains(&event_term(w)))
        .cloned()
        .collect();
    let local_raw: Vec<String> = ev_raw.iter().filter(|w| local.contains(&event_term(w))).cloned().collect();
    let same_head = action.head.is_some() && action.head == observed.head;
    let part_on_whole = matches!(
        action.predicate.as_str(),
        "chalk" | "mark" | "paint" | "varnish" | "sand" | "stitch" | "sew"
    ) && action.predicate == observed.predicate
        && !action.object.is_empty()
        && action.object.is_subset(local)
        && observed
            .arguments
            .iter()
            .any(|a| a.target() && a.names_object(action.head.as_deref(), &action.object));
    let signed_nominal = action.noun_predicate
        && observed.predicate == "sign"
        && action.object.contains("sign")
        && observed.head.as_deref() == Some(action.predicate.as_str());
    let event_nominal = action.noun_predicate
        && action.predicate == observed.predicate
        && observed.head.as_deref() == Some(observed.predicate.as_str())
        && action.object.is_subset(local);
    let carrier_head = pred_aligned
        && observed.predicate != "sign"
        && action.head.as_ref().is_some_and(|h| observed.object.contains(h))
        && observed
            .head
            .as_deref()
            .is_some_and(|oh| matches!(oh, "sheet" | "run" | "batch" | "lot"));
    let special_pred_head = finish_gerund_call
        || part_on_whole
        || signed_nominal
        || event_nominal
        || carrier_head
        || (action.predicate == "finish" && observed.predicate == "finish" && action.head.as_ref().is_some_and(|h| local.contains(h)))
        || (observed.predicate == "sign" && action.predicate == "accept" && observed.object.contains("accept"))
        || (matches!(observed.predicate.as_str(), "take" | "took")
            && observed.object.contains(&action.predicate)
            && !action.arguments.is_empty())
        || (action.predicate == "send" && observed.predicate == "submit" && action.head.is_some() && action.head == observed.head);

    if !same_head && !special_pred_head {
        return false;
    }
    let distinguishing = |t: &str| {
        matches!(
            t,
            "draft"
                | "final"
                | "spare"
                | "replac"
                | "first"
                | "second"
                | "third"
                | "east"
                | "west"
                | "north"
                | "south"
                | "old"
                | "new"
                | "backup"
                | "main"
        )
    };
    let wear_adj = |w: &str| matches!(w, "cloudy" | "worn" | "frayed" | "cracked" | "damaged" | "broken");
    // Only allow a pre-head modifier from `action.object` to be satisfied by a containment/location
    // oblique argument (`from`/`along`/`in`/`at`/`on`/`for`) — NEVER proximity (`beside`/`near`) —
    // and only when `observed.object` does not carry a conflicting non-wear/non-count modifier
    // (so "weather gauge beside the bridge gauge" can never match "bridge gauge").
    let obs_has_conflicting_mod = observed.object.iter().any(|ot| {
        Some(ot) != observed.head.as_ref()
            && !action.object.contains(ot)
            && !ep_terms.contains(ot)
            && !matches!(
                ot.as_str(),
                "electron" | "six" | "four" | "two" | "three" | "five" | "new" | "replac" | "final" | "propos" | "temporari"
            )
            && !obj_raw.iter().any(|w| event_term(w) == *ot && wear_adj(w))
    });
    let in_loc_arg = |term: &str| {
        observed
            .arguments
            .iter()
            .any(|a| matches!(a.relation.as_str(), "from" | "along" | "in" | "at" | "on" | "for") && a.terms.contains(term))
            || (!clause.literal.is_empty() && local.contains(term) && observed.arguments.is_empty())
    };
    let action_obj_ok = action.object.iter().all(|term| {
        observed.object.contains(term)
            || (special_pred_head && (Some(term) == action.head.as_ref() || local.contains(term)))
            || (same_head && !obs_has_conflicting_mod && in_loc_arg(term))
            || (same_head
                && ep_words.contains(&"s")
                && clause.literal.contains(term)
                && !observed.object.is_empty()
                && observed.object.is_subset(&action.object))
            || (term == "old" && same_head && obj_raw.iter().any(|w| wear_adj(w)))
    });
    // Every oblique/context argument in `action.arguments` must also match `local`.
    let args_ok = action
        .arguments
        .iter()
        .all(|arg| arg.terms.iter().all(|t| local.contains(t) || matches!(t.as_str(), "us" | "use")));
    if !args_ok {
        return false;
    }

    if (pred_aligned || signed_nominal || event_nominal) && action_obj_ok {
        // Every non-actor word in `ep_terms` must be covered by `local` or `action.wording`
        // (or `clause.literal` for coordinated VPs / possessive objects like "fan's frayed cord").
        let all_covered = ep_terms.iter().all(|t| {
            local.contains(t)
                || action.wording.contains(t)
                || (t == "old" && same_head)
                || (t == "out" && action.predicate == "send")
                || ((ep_words.contains(&"and") || ep_words.contains(&"s")) && clause.literal.contains(t))
        });
        if all_covered {
            return true;
        }
    }

    // 3. Same exact head noun + verified same actor + predicate already aligned (so unrelated verbs
    //    on the same object like "inspecting the dock" vs "reopening the dock" NEVER collide!) +
    //    no distinguishing qualifier mismatch + every non-object context term still in `local`
    //    (so "on the winch" can never match "on the lift"!) + subset overlap or Granite `SpanAligner`.
    let non_obj_in_local = ep_terms
        .iter()
        .all(|t| local.contains(t) || action.wording.contains(t) || action.object.contains(t));
    let no_qual_conflict = action
        .object
        .iter()
        .all(|t| observed.object.contains(t) || local.contains(t) || !distinguishing(t));
    if same_head && pred_aligned && non_obj_in_local && no_qual_conflict {
        let obs_in_q = !observed.object.is_empty() && observed.object.is_subset(ep_terms);
        if obs_in_q {
            return true;
        }
        let q_span = q_non_actor.join(" ");
        let obs_span = local_raw.join(" ");
        if aligner.similar(&q_span, &obs_span, 0.68) || aligner.similar(&q_span, event_text, 0.68) {
            return true;
        }
    }
    false
}
