//! Deterministic support checks for a retrieval pack. A retrieval rank is relative, even
//! when every candidate is weak. Keep source eligibility independent of these checks.

use std::collections::HashSet;

use super::{chronology, episodes::Snippet, trace::Operator};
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

mod plan;
pub(super) use plan::Plan;

mod reports;
use reports::contradictory;

mod assertion;
mod attestation;
mod attribute;
mod contextual;
mod ground;
mod learned;
pub(in crate::read::recall) mod lexicon;
mod linked;
mod message;
mod personal;
mod phrase;
mod place;
mod preference;
mod projection;
mod property;
mod recollection;
mod relevance;
mod review;
pub(in crate::read::recall) mod semantic;
pub(super) use property::Proof;
mod state;
mod support;
pub(super) use projection::Decision;

/// Bound the work on a long gist without discarding a complete statement
/// simply because it starts beyond the packer's normal rendering limit.
fn passage_window(text: &str) -> &str {
    let mut end = text.len().min(4096);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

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
    plan: Plan<'_>,
    operator: &mut Operator,
    named: &[NodeRid],
    requested: &[String],
    ambiguous: bool,
    historical: bool,
    clock: i64,
    kinds: &[Kind],
    k: usize,
    proof: &mut Proof,
    rows: &[(Memory, f64)],
    snippets: &[Snippet],
    speakers: &super::episodes::Speakers,
    vectors: &[(MemRid, f64)],
    lex: &lexical::LexResult,
    link_scope: Option<&crate::read::privacy::Privacy>,
    aligner: &semantic::SpanAligner<'_>,
) -> Result<Decision, StoreError> {
    let query = plan.query;
    if ambiguous {
        *operator = Operator::Identity;
        return Ok(Decision::Ambiguous);
    }
    if plan.factual() {
        *operator = Operator::Observation;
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
    let question = plan.question();
    if question && named.len() <= 1 && requested.len() <= 1 {
        if let Some(ids) = state::incoming(query, head, named, requested) {
            *operator = Operator::State;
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
    let conversational = named.is_empty() && requested.is_empty() && !scoped && kinds.is_empty() && !historical;
    if conversational && !plan.time && query.len() <= 384 {
        let visible: Vec<_> = head.iter().map(|(m, _)| m).collect();
        if let Some(matches) = contextual::select(query, &visible) {
            *operator = Operator::Context;
            let ids = proof.passages(&visible, matches);
            return Ok(if ids.is_empty() {
                review::context(query, &visible, vectors, operator, proof)
            } else {
                Decision::Context(ids)
            });
        }
    }
    if !plan.factual() && !temporal {
        return ordinary(txn, query, rows, snippets, vectors, lex, historical, scoped || named.len() > 1);
    }
    if question && scoped {
        if let Some(ids) = state::select(query, head, named, &pending_direct) {
            *operator = Operator::State;
            return Ok(if ids.len() <= 1 {
                Decision::selected(ids, vec![])
            } else {
                Decision::Supported {
                    memories: ids,
                    snippets: vec![],
                    conflict: true,
                }
            });
        }
    }
    // Keep the original edges alongside the direct IDs. Linked requests
    // need the role and the other endpoint of each mention, but must not
    // expand the authorized shortlist or consult current aliases in history.
    let attested =
        conversational && link_scope.is_some() && attestation::requested(query) && snippets.iter().any(|s| s.hit.author.is_some());
    let mentions = if !historical && (!named.is_empty() || attested) {
        txn.mentions_in(&ids)?
    } else {
        Vec::new()
    };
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
        mentions.iter().filter(|m| named.contains(&m.node)).map(|m| m.memory).collect()
    };
    direct.extend(pending_direct);
    let eligible: Vec<&Memory> = head.iter().map(|(m, _)| m).filter(|m| !scoped || direct.contains(&m.rid)).collect();

    // A pair or a time window is evidence in its own right. A question
    // about a difference need not state the computed value in either row.
    // A report may itself mention an earlier meeting. Do not silently
    // change a question about this fact into an event-only query because
    // an unrelated event happened to rank further down the list.
    let top_event = eligible.first().is_some_and(|m| m.kind() == Kind::Event);
    if question && !events_only && eligible.len() >= 2 {
        if let Some(choice) = reports::order_conflict(query, requested, &eligible) {
            *operator = Operator::Conflict;
            return Ok(choice);
        }
    }
    if temporal && (top_event || events_only || plan.time) {
        if let Some(selection) = chronology::select_with(query, clock, &eligible, aligner) {
            if matches!(selection, chronology::Selection::Unsupported)
                && !events_only
                && !top_event
                && eligible.iter().any(|m| m.kind() == Kind::Fact)
            {
                let mut fact_topic = terms(query);
                let mut fact_names: Vec<String> = requested.to_vec();
                if !historical && !named.is_empty() {
                    for node in txn.nodes(named)? {
                        for n in std::iter::once(&node.name).chain(node.aliases.iter()) {
                            fact_names.push(n.clone());
                            for s in fts::terms(n) {
                                fact_topic.remove(&s);
                            }
                        }
                    }
                }
                if let Some(choice) = reports::claim_conflict(query, &fact_topic, &fact_names, &eligible) {
                    *operator = Operator::Conflict;
                    return Ok(choice);
                }
            }
            *operator = Operator::Time;
            return Ok(match selection {
                chronology::Selection::Retrieve if scoped => Decision::selected(eligible.iter().map(|m| m.rid).collect(), vec![]),
                chronology::Selection::Retrieve => return ordinary(txn, query, rows, snippets, vectors, lex, historical, false),
                chronology::Selection::Unsupported => Decision::Abstain,
                chronology::Selection::Events(ids) => Decision::selected(ids, vec![]),
                chronology::Selection::Pair(ids) => Decision::Pair(ids),
                chronology::Selection::Observations(ids) => Decision::Observations(ids),
            });
        }
    }
    if !plan.factual() {
        return ordinary(txn, query, rows, snippets, vectors, lex, historical, scoped);
    }
    if !question {
        let hits = if kinds.is_empty() || scoped {
            head
        } else {
            &rows[..rows.len().min(k.max(head.len()))]
        };
        if let Some(matches) = phrase::keywords(query, hits, snippets) {
            return Ok(matches);
        }
    }
    if question && !historical && requested.is_empty() && !plan.time && !events_only {
        if let Some(hit) = phrase::technical(query, &eligible) {
            return Ok(hit);
        }
    }
    let mut topic = terms(query);
    let mut names: Vec<_> = subjects.into_iter().collect();
    for subject in &names {
        for stem in fts::terms(subject) {
            topic.remove(&stem);
        }
    }
    if !historical && scoped && !named.is_empty() {
        for node in txn.nodes(named)? {
            for name in std::iter::once(&node.name).chain(node.aliases.iter()) {
                names.push(name.clone());
                for stem in fts::terms(name) {
                    topic.remove(&stem);
                }
            }
        }
    } else {
        for (m, _) in head {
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

    // A scoped question cannot borrow a value from a snippet about a
    // different subject. Use only visible snippet text or its actual author.
    let evidence: Vec<_> = snippets
        .iter()
        .enumerate()
        .filter(|(_, s)| {
            !scoped
                || s.hit.author.is_some_and(|id| named.contains(&id))
                || names.iter().chain(requested).any(|subject| query_names_subject(&s.text, subject))
        })
        .collect();
    if topic.is_empty() && scoped {
        return Ok(Decision::selected(
            eligible.iter().map(|m| m.rid).collect(),
            evidence.iter().map(|(i, _)| *i).collect(),
        ));
    }

    if !question {
        return observation(txn, query, &names, &eligible, &evidence, historical, proof);
    }
    let typed_preference = kinds == [Kind::Preference] && scoped;
    let review = review::Review {
        query,
        // A historical assertion must contain the name as requested.
        // Never consult a present-day alias to supplement that version.
        names: if historical && typed_preference && !requested.is_empty() {
            requested
        } else {
            &names
        },
        rows: &eligible,
        snippets: &evidence,
        mentions: &mentions,
        speakers,
        vectors,
        conversational,
        scoped,
        historical,
        typed_preference,
        kinds,
        multiple: named.len() > 1 && requested.is_empty(),
        blocked: plan.time || requested.len() > 1 || !requested.is_empty() && !scoped,
    };
    // A personal property can itself have a preference qualifier. Bind
    // the requested object before interpreting a generic preference.
    if conversational && !plan.time && query.len() <= 384 {
        if let Some(matches) = personal::resolve(query, &eligible, &evidence, &speakers.first_person) {
            *operator = Operator::Personal;
            if matches.blocked {
                return Ok(Decision::Abstain);
            }
            let ids = proof.passages(&eligible, matches.statements);
            // A preferred property for a class of objects does not
            // establish which physical item the speaker currently owns.
            if !ids.is_empty()
                && fts::unicode61(query).windows(2).any(|p| {
                    matches!(p[0].text.as_str(), "my" | "our") && matches!(p[1].text.as_str(), "preferred" | "favorite" | "favourite")
                })
            {
                *operator = Operator::Context;
                return Ok(Decision::Context(ids));
            }
            let choice = Decision::selected(ids, matches.episode.into_iter().collect());
            return Ok(review.resolve(choice, operator, proof));
        }
    }
    if typed_preference && requested.len() == 1 {
        if let Some(choice) = preference::follow_up(query, &requested[0], &eligible) {
            *operator = Operator::Preference;
            return Ok(choice);
        }
    }
    if !typed_preference || !preference::application(query) {
        if let Some(choice) = preference::select(query, &names, &eligible) {
            let qtoks = fts::unicode61(query);
            let framed_pref = qtoks.iter().enumerate().any(|(i, t)| match t.text.as_str() {
                "unless" | "except" | "not" | "never" | "without" | "previously" | "formerly" | "after" | "since" | "while" | "during"
                | "if" => true,
                "when" => i > 0,
                "before" => !qtoks.get(i + 1).is_some_and(|n| n.text.ends_with("ing")),
                _ => false,
            });
            let fallback_typed = typed_preference && matches!(choice, Decision::Abstain) && !framed_pref;
            if !fallback_typed {
                *operator = Operator::Preference;
                return Ok(review.resolve(choice, operator, proof));
            }
        }
    }
    // Both witnesses must already be eligible. A linked question may
    // depend on a second row whose subject is the first row's answer.
    if let (Some(privacy), [owner]) = (link_scope, named) {
        if let Some(choice) = linked::select(txn, privacy, query, *owner, &names, head, &mentions)? {
            *operator = Operator::Linked;
            return Ok(choice);
        }
    }
    if typed_preference {
        *operator = Operator::Preference;
        let scored: Vec<_> = eligible
            .iter()
            .filter_map(|m| {
                let m_terms = terms(&m.text);
                let hits = m_terms.intersection(&topic).count();
                (hits > 0).then_some((m.rid, hits))
            })
            .collect();
        let best = scored.iter().map(|&(_, h)| h).max().unwrap_or(0);
        return Ok(Decision::selected(
            scored
                .into_iter()
                .filter(|&(_, h)| best > 0 && (h == best || (best >= 3 && h + 1 >= best)))
                .map(|(rid, _)| rid)
                .collect(),
            vec![],
        ));
    }
    let report_names = if !historical && !scoped && !named.is_empty() {
        txn.nodes(named)?
            .into_iter()
            .flat_map(|node| std::iter::once(node.name).chain(node.aliases))
            .collect()
    } else {
        names.clone()
    };
    if let Some(choice) = reports::claim_conflict(query, &topic, &report_names, &eligible) {
        *operator = Operator::Conflict;
        return Ok(choice);
    }
    // A named actor and the object or residence must share one assertion.
    // Keep typed state, linked questions and disagreements ahead of this
    // check. A current alias must never establish a historical actor.
    if scoped && !direct.is_empty() && requested.len() <= 1 && !plan.time && !events_only {
        let actors = if historical && !requested.is_empty() { requested } else { &names };
        if let Some(choice) = place::select(query, actors, &eligible, historical) {
            *operator = Operator::State;
            return Ok(choice);
        }
    }
    if let Some(choice) = property::select(txn, query, &topic, &names, &eligible, &evidence, historical, proof, aligner)? {
        *operator = Operator::Property;
        return Ok(review.resolve(choice, operator, proof));
    }
    if !scoped || direct.is_empty() {
        if attested {
            if let Some(choice) = attestation::resolve(&review, proof) {
                return Ok(choice);
            }
        }
        let choice = observation(txn, query, &names, &eligible, &evidence, historical, proof)?;
        return Ok(review.resolve(choice, operator, proof));
    }
    if evidence.is_empty() && reports::other_owner(query, &topic, &names, &eligible) {
        return Ok(Decision::Abstain);
    }
    // Competing reports on a topic are not evidence for every property
    // of that topic. Recognized slots compare only their own observations.
    let qualifiers = reports::qualifiers(query, &topic);
    if let Some(choice) = reports::competing(query, &topic, &qualifiers, &names, &eligible, aligner) {
        *operator = Operator::Conflict;
        return Ok(choice);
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
    // The question-bound comparison ran above. Repeating an unqualified
    // comparison here could report a conflict about a different property.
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
    let choice = observation(txn, query, &names, &eligible, &evidence, historical, proof)?;
    Ok(review.resolve(choice, operator, proof))
}

fn observation(
    txn: &dyn ReadTxn,
    query: &str,
    names: &[String],
    rows: &[&Memory],
    snippets: &[(usize, &Snippet)],
    historical: bool,
    proof: &mut Proof,
) -> Result<Decision, StoreError> {
    let choice = ground::select(query, names, rows, snippets);
    if !matches!(choice, Decision::Abstain) || historical {
        return Ok(choice);
    }
    let tail = ground::beyond_prefix(query, names, rows);
    if !tail.is_empty() {
        return Ok(Decision::selected(proof.passages(rows, tail), vec![]));
    }
    let ids: Vec<_> = rows.iter().filter(|m| m.has_detail).map(|m| m.rid).collect();
    if ids.is_empty() {
        return Ok(choice);
    }
    let mut selected = Vec::new();
    for (id, text) in txn.details(&ids)? {
        if ids.contains(&id) && text.len() <= super::pack::GIST_MAX && ground::supports(query, names, &text) {
            selected.push(id);
            proof.details.insert(id, text);
        }
    }
    Ok(Decision::selected(selected, vec![]))
}

// For an unscoped discussion search a directly attributed answer may
// have an adjacent, unattributed message repeating the same assertion.
// Include it as context only after the actual author supplied evidence.
// It must never provide an answer by itself or replace that evidence.
pub(super) fn episode_context(mut choice: Decision, query: &str, requested: &[String], snippets: &[Snippet]) -> Decision {
    let Decision::Supported {
        memories,
        snippets: selected,
        conflict: false,
    } = &mut choice
    else {
        return choice;
    };
    if !requested.is_empty() || !memories.is_empty() || selected.len() != 1 || snippets.len() < 2 {
        return choice;
    }
    let index = selected[0];
    let witness = &snippets[index];
    if witness.hit.author.is_none() || !witness.author_name.as_ref().is_some_and(|who| query_names_subject(query, who)) {
        return choice;
    }
    let question = fts::unicode61(query);
    let Some(about) = question.iter().find(|t| t.text == "about") else {
        return choice;
    };
    let topic = terms(&query[about.end..]);
    if topic.len() < 3 {
        return choice;
    }
    let source = fts::terms(&witness.text);
    for (i, context) in snippets.iter().enumerate().take(10).skip(index + 1) {
        if context.hit.episode != witness.hit.episode
            || context.hit.seq.abs_diff(witness.hit.seq) != 1
            || context.hit.author.is_some()
            || context.author_name.is_some()
            || context.author_ref.is_some()
        {
            continue;
        }
        let words = fts::terms(&context.text);
        let prefix: HashSet<_> = words
            .iter()
            .zip(&source)
            .take_while(|(a, b)| a == b)
            .map(|(w, _)| w.clone())
            .collect();
        if topic.is_subset(&prefix) {
            selected.push(i);
        }
    }
    choice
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
