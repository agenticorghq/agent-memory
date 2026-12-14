//! Deterministic support checks for a retrieval pack. A retrieval rank is relative, even
//! when every candidate is weak. Keep source eligibility independent of these checks.

use std::collections::HashSet;

use super::{chronology, episodes::Snippet};
use crate::model::{enums::Kind, feedback, predicates};
use crate::read::lexical;
use crate::storage::*;
use crate::text::fts;

fn terms(text: &str) -> HashSet<String> {
    // Porter maps some auxiliaries (e.g. "was") to nonwords. Remove them
    // before stemming as well, so they cannot break a tie between two facts.
    fts::unicode61(text)
        .into_iter()
        .filter(|t| !feedback::STOP.contains(&t.text.as_str()))
        .map(|t| fts::stem(&t.text))
        .filter(|s| s.len() > 1 && !feedback::STOP.contains(&s.as_str()))
        .collect()
}

fn explicit_comparison(query: &str) -> bool {
    query.split_ascii_whitespace().any(|word| {
        let w = word.trim_matches(|c: char| c.is_ascii_punctuation());
        [
            "between",
            "interval",
            "elapsed",
            "days",
            "chronological",
            "order",
            "first",
            "earlier",
            "later",
            "yesterday",
            "today",
            "tomorrow",
        ]
        .iter()
        .any(|signal| w.eq_ignore_ascii_case(signal))
    })
}

fn negated(text: &str) -> bool {
    let tokens = fts::unicode61(text);
    tokens.iter().enumerate().any(|(i, t)| match t.text.as_str() {
        // A comparative bounds a quantity or date without denying the event.
        "no" | "not" if tokens.get(i + 2).is_some_and(|t| t.text == "than") => {
            !matches!(tokens[i + 1].text.as_str(), "later" | "earlier" | "more" | "less" | "fewer")
        }
        "no" | "not" | "never" | "neither" | "without" | "cannot" => true,
        _ => false,
    })
}

fn contradictory(a: &str, b: &str, left: &HashSet<String>, right: &HashSet<String>) -> bool {
    // Two reports must describe substantially the same thing. Mere disagreement of one
    // word, or two unrelated numbers in a long result list, is insufficient.
    let shared = left.intersection(right).count();
    if shared < 4 || 2 * shared < left.len().min(right.len()) {
        return false;
    }
    let quantity = |set: &HashSet<String>| {
        let mut ns = set.iter().filter_map(|s| s.parse::<u64>().ok());
        ns.next().filter(|_| ns.next().is_none())
    };
    negated(a) != negated(b) || matches!((quantity(left), quantity(right)), (Some(x), Some(y)) if x != y)
}

mod attribute;
mod phrase;
mod projection;
mod property;
pub(super) use property::Proof;
mod state;
mod support;
pub(super) use projection::Decision;

/// A pending hint is useful as current subject evidence only when the query names
/// that subject as a whole token phrase. This deliberately does not use edit distance,
/// prefix matching, or entity display-name similarity.
fn query_names_subject(query: &str, subject: &str) -> bool {
    let subject: Vec<_> = fts::unicode61(subject).into_iter().map(|t| t.text).collect();
    if subject.is_empty() {
        return false;
    }
    let query: Vec<_> = fts::unicode61(query).into_iter().map(|t| t.text).collect();
    query.windows(subject.len()).any(|window| window == subject)
}

fn pending_subjects(triple: Option<&crate::model::memory::RawTriple>, hints: &crate::model::memory::LinkHints) -> Vec<String> {
    if let Some(triple) = triple {
        // A typed claim has a designated subject. Other `about` names are not
        // interchangeable with that endpoint.
        vec![triple.subject.clone()]
    } else {
        hints.about.clone()
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn decide(
    txn: &dyn ReadTxn,
    query: &str,
    named: &[NodeRid],
    requested: &[String],
    ambiguous: bool,
    historical: bool,
    clock: i64,
    kinds: &[Kind],
    proof: &mut Proof,
    rows: &[(Memory, f64)],
    snippets: &[Snippet],
    vectors: &[(MemRid, f64)],
    lex: &lexical::LexResult,
) -> Result<Decision, StoreError> {
    if ambiguous {
        return Ok(Decision::Ambiguous);
    }
    if rows.is_empty() && snippets.is_empty() {
        return Ok(Decision::Abstain);
    }
    let head = &rows[..rows.len().min(24)];
    let ids: Vec<_> = head.iter().map(|(m, _)| m.rid).collect();
    // Before linkage the write still carries the original subject and about
    // values. Restrict pending attribution to a single explicit selector, or
    // a whole name in the question. Never add a row to the retrieval set here.
    let mut pending_direct = HashSet::new();
    let mut subjects = HashSet::new();
    let question = query.trim_end().ends_with(['?', '.', '？']);
    if question && named.len() <= 1 && requested.len() <= 1 {
        if let Some(ids) = state::incoming(query, head, named, requested) {
            return Ok(Decision::selected(ids, vec![]));
        }
    }
    if !historical && question && named.len() <= 1 && requested.len() <= 1 {
        let pending: Vec<_> = head
            .iter()
            .filter(|(m, _)| m.stage < crate::model::enums::Stage::Linked)
            .map(|(m, _)| m.rid)
            .collect();
        if !pending.is_empty() {
            let hints: std::collections::HashMap<_, _> = txn.link_hints(&pending)?.into_iter().collect();
            let empty = LinkHints::default();
            let explicit = requested.first().map(|name| crate::text::name_key(name));
            for (m, _) in head.iter().filter(|(m, _)| pending.contains(&m.rid)) {
                for subject in pending_subjects(m.triple.as_ref(), hints.get(&m.rid).unwrap_or(&empty)) {
                    let key = crate::text::name_key(&subject);
                    if !key.is_empty()
                        && explicit
                            .as_ref()
                            .map_or_else(|| query_names_subject(query, &subject), |name| *name == key)
                    {
                        pending_direct.insert(m.rid);
                        subjects.insert(key);
                    }
                }
            }
            if subjects.len() > 1 {
                subjects.clear();
                pending_direct.clear();
            }
        }
    }
    // A prior revision cannot be scoped by current aliases. The subject
    // stored on the eligible version itself remains admissible evidence.
    if historical && named.is_empty() && (question || !requested.is_empty()) {
        let selectors: HashSet<_> = requested.iter().map(|name| crate::text::name_key(name)).collect();
        for (m, _) in head {
            if let Some(t) = &m.triple {
                let key = crate::text::name_key(&t.subject);
                if !key.is_empty() && (selectors.contains(&key) || selectors.is_empty() && query_names_subject(query, &t.subject)) {
                    subjects.insert(key);
                    pending_direct.insert(m.rid);
                }
            }
        }
        if !selectors.is_empty() {
            // A name introduced after the snapshot must never widen an
            // unresolved explicit selector to a whole-store lookup.
            if pending_direct.is_empty() {
                return Ok(Decision::Abstain);
            }
            if query.trim().is_empty() {
                return Ok(Decision::selected(pending_direct.into_iter().collect(), vec![]));
            }
        } else if subjects.len() > 1 {
            subjects.clear();
            pending_direct.clear();
        }
    }
    if query.trim().is_empty() {
        return Ok(Decision::Answerable);
    }
    let events_only = kinds == [Kind::Event];
    let temporal = events_only || head.iter().any(|(m, _)| m.kind() == Kind::Event);
    let scoped = named.len() == 1 || !pending_direct.is_empty();
    if !question && !temporal || named.len() > 1 || kinds == [Kind::Preference] {
        return ordinary(txn, query, rows, snippets, vectors, lex, historical, scoped || named.len() > 1);
    }
    if question && scoped {
        if let Some(ids) = state::select(query, head, named, &pending_direct) {
            return Ok(if ids.len() <= 1 {
                Decision::selected(ids, vec![])
            } else {
                Decision::Conflict
            });
        }
    }
    let mut direct: HashSet<_> = if named.is_empty() {
        HashSet::new()
    } else if historical {
        head.iter()
            .filter_map(|(m, _)| {
                [m.subject_rid, m.object_rid]
                    .into_iter()
                    .flatten()
                    .any(|id| named.contains(&id))
                    .then_some(m.rid)
            })
            .collect()
    } else {
        txn.mentions_in(&ids)?
            .into_iter()
            .filter(|m| named.contains(&m.node))
            .map(|m| m.memory)
            .collect()
    };
    direct.extend(pending_direct);
    let eligible: Vec<&Memory> = head.iter().map(|(m, _)| m).filter(|m| !scoped || direct.contains(&m.rid)).collect();

    // A pair or a time window is evidence in its own right. A question
    // about a difference need not state the computed value in either row.
    // A report may itself mention an earlier meeting. Do not silently
    // change a question about this fact into an event-only query because
    // an unrelated event happened to rank further down the list.
    let top_event = eligible.first().is_some_and(|m| m.kind() == Kind::Event);
    if temporal && (top_event || events_only || explicit_comparison(query)) {
        if let Some(selection) = chronology::select(query, clock, &eligible) {
            return Ok(match selection {
                chronology::Selection::Retrieve if scoped => Decision::selected(eligible.iter().map(|m| m.rid).collect(), vec![]),
                chronology::Selection::Retrieve => return ordinary(txn, query, rows, snippets, vectors, lex, historical, false),
                chronology::Selection::Unsupported => Decision::Abstain,
                chronology::Selection::Events(ids) => Decision::selected(ids, vec![]),
                chronology::Selection::Pair(ids) => Decision::Pair(ids),
            });
        }
    }
    if !question || events_only {
        return ordinary(txn, query, rows, snippets, vectors, lex, historical, scoped);
    }
    let mut topic = terms(query);
    let mut names: Vec<_> = subjects.into_iter().collect();
    for subject in &names {
        for stem in fts::terms(subject) {
            topic.remove(&stem);
        }
    }
    if !historical && !named.is_empty() {
        for node in txn.nodes(named)? {
            for name in std::iter::once(&node.name).chain(node.aliases.iter()) {
                names.push(name.clone());
                for stem in fts::terms(name) {
                    topic.remove(&stem);
                }
            }
        }
    } else {
        for (m, _) in rows {
            if let Some(t) = &m.triple {
                if m.subject_rid.is_some_and(|id| named.contains(&id)) {
                    names.push(t.subject.clone());
                    for stem in fts::terms(&t.subject) {
                        topic.remove(&stem);
                    }
                }
            }
        }
    }

    if topic.is_empty() {
        return Ok(Decision::Answerable);
    }
    // A scoped question cannot borrow a value from a snippet about a
    // different subject. Use only visible snippet text or its actual author.
    let evidence: Vec<_> = snippets
        .iter()
        .enumerate()
        .filter(|(_, s)| {
            !scoped
                || s.hit.author.is_some_and(|id| named.contains(&id))
                || requested.iter().any(|subject| query_names_subject(&s.text, subject))
        })
        .collect();
    if let Some(choice) = property::select(txn, query, &topic, &names, &eligible, &evidence, historical, proof)? {
        return Ok(choice);
    }
    if !scoped || direct.is_empty() {
        return ordinary(txn, query, rows, snippets, vectors, lex, historical, scoped);
    }
    let mut strongest = 0;
    let mut aligned = Vec::new();
    for (m, _) in head {
        let words = terms(&m.text);
        let matches = words.intersection(&topic).count();
        strongest = strongest.max(matches);
        if matches > 0 && direct.contains(&m.rid) {
            aligned.push((m, words, matches));
        }
    }
    let detail = eligible.iter().any(|m| m.has_detail);
    let best = aligned.iter().map(|x| x.2).max().unwrap_or_default();
    if !detail && evidence.is_empty() && (best == 0 || best * 2 < strongest) {
        return Ok(Decision::Abstain);
    }
    let facts: Vec<_> = aligned
        .iter()
        .filter(|(m, _, n)| m.kind() == Kind::Fact && *n > 0 && m.triple.is_none())
        .collect();
    for (i, (a, left, n)) in facts.iter().enumerate() {
        for (b, right, m) in &facts[i + 1..] {
            if *n >= 2 && *m >= 2 && contradictory(&a.text, &b.text, left, right) {
                return Ok(Decision::Conflict);
            }
        }
    }
    // Compare the competing facts on the user's actual qualifiers. The last
    // word in a question can be a verb or a name unrelated to the requested slot.
    if support::alternatives(
        query,
        &topic,
        aligned.iter().map(|(m, words, _)| {
            let evidence = match &m.triple {
                Some(t) if predicates::is_single(predicates::canonical(&t.predicate)) => support::Evidence::Single,
                None if m.kind() == Kind::Fact => support::Evidence::Fact,
                _ => support::Evidence::Other,
            };
            (words, evidence)
        }),
    ) {
        return Ok(Decision::Ambiguous);
    }
    Ok(Decision::Answerable)
}

#[allow(clippy::too_many_arguments)]
fn ordinary(
    txn: &dyn ReadTxn,
    query: &str,
    rows: &[(Memory, f64)],
    snippets: &[Snippet],
    vectors: &[(MemRid, f64)],
    lex: &lexical::LexResult,
    historical: bool,
    scoped: bool,
) -> Result<Decision, StoreError> {
    Ok(
        if scoped || phrase::supported(txn, query, rows, snippets, vectors, lex, historical)? {
            Decision::Answerable
        } else {
            Decision::Abstain
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn report_comparison_requires_shared_content_and_disagreement() {
        let a = "The school counted exactly 27 visitors at the annual meeting";
        let b = "The register counted exactly 41 visitors at the annual meeting";
        let c = "My dad bought 41 pears at the fruit market";
        assert!(contradictory(a, b, &terms(a), &terms(b)));
        assert!(!contradictory(a, c, &terms(a), &terms(c)));
        assert!(!contradictory(a, a, &terms(a), &terms(a)));
        let due = "Mira must deliver the signed proposal no later than Friday";
        let by = "Mira must deliver the signed proposal by Friday";
        let cancelled = "Mira must not deliver the signed proposal by Friday";
        assert!(!contradictory(due, by, &terms(due), &terms(by)));
        assert!(contradictory(cancelled, by, &terms(cancelled), &terms(by)));
    }
    #[test]
    fn pending_subject_requires_an_exact_token_phrase() {
        assert!(query_names_subject("Where did Mira Solen study?", "Mira Solen"));
        assert!(!query_names_subject("Where did Mira study?", "Mira Solen"));
        assert!(!query_names_subject("Where did Mira Solenne study?", "Mira Solen"));
        assert!(!query_names_subject("Where did the solenoid study?", "Solen"));
    }

    #[test]
    fn typed_claim_uses_its_subject_endpoint_only() {
        let triple = crate::model::memory::RawTriple {
            subject: "Mira Solen".into(),
            predicate: "studied_at".into(),
            object: "North College".into(),
        };
        let hints = crate::model::memory::LinkHints {
            about: vec!["North College".into()],
            entity_kinds: vec![],
        };
        assert_eq!(pending_subjects(Some(&triple), &hints), vec!["Mira Solen".to_string()]);
        assert_eq!(pending_subjects(None, &hints), vec!["North College".to_string()]);
    }
}
