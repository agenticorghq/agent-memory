//! Deterministic support checks for a retrieval pack. A retrieval rank is relative, even
//! when every candidate is weak. Keep source eligibility independent of these checks.

use std::collections::HashSet;

use super::episodes::Snippet;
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

mod support;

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
    rows: &[(Memory, f64)],
    snippets: &[Snippet],
    vectors: &[(MemRid, f64)],
    lex: &lexical::LexResult,
) -> Result<&'static str, StoreError> {
    if ambiguous {
        return Ok("ambiguous");
    }
    if rows.is_empty() {
        return Ok(if snippets.is_empty() { "abstain" } else { "answerable" });
    }
    if query.trim().is_empty() {
        return Ok("answerable");
    }
    let head = &rows[..rows.len().min(24)];
    let ids: Vec<_> = head.iter().map(|(m, _)| m.rid).collect();
    // Before linkage the write still carries the original subject and about
    // values. Restrict pending attribution to a single explicit selector, or
    // a whole name in the question. Never add a row to the retrieval set here.
    let mut pending_direct = HashSet::new();
    let mut subjects = HashSet::new();
    let question = query.trim_end().ends_with(['?', '.', '？']);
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
    // Literal lookups need some evidence after filtering. Preserve dense paraphrases
    // with an independent semantic match and detail-only lexical hits.
    if named.is_empty() && pending_direct.is_empty() {
        let exact = !lex.hits.is_empty() && rows.iter().any(|(m, _)| lex.hits.iter().any(|(l, _)| m.rid == l.rid));
        let mut eligible = vectors.iter().filter(|(id, _)| rows.iter().any(|(m, _)| id == &m.rid));
        let best = eligible.next().map(|(_, score)| *score).unwrap_or_default();
        let margin = eligible.next().map_or(0.0, |(_, next)| best - *next);
        // With normalized local embeddings even unrelated passages can score 0.7.
        // Require stronger corroboration for a bare name or literal than for a
        // full paraphrase with a clear lead over other eligible results.
        let tokens = lexical::query_terms(query);
        let single = tokens.len() == 1;
        let semantic = best >= 0.86 || (!single && (best >= 0.82 || best >= 0.79 && margin >= 0.02));
        // A short keyword lookup with only one supported term often retrieves
        // an unrelated use of that word. Check overlap on eligible rows only.
        // Do not apply a keyword test to questions or unrestricted natural text.
        let compact = (3..=5).contains(&tokens.len())
            && query.chars().all(|c| c.is_alphanumeric() || c.is_whitespace())
            && tokens.iter().all(|t| !feedback::STOP.contains(&t.token.as_str()));
        let mut unsupported = !exact && snippets.is_empty() && !semantic && (!lex.unmatched.is_empty() || !lex.hits.is_empty());
        if compact && exact && snippets.is_empty() && best < 0.86 {
            let topic: HashSet<_> = tokens.iter().map(|t| t.stem.as_str()).collect();
            let enough = |text: &str| {
                let mut first = None;
                fts::terms(text).into_iter().any(|stem| {
                    if !topic.contains(stem.as_str()) {
                        return false;
                    }
                    if let Some(word) = &first {
                        return word != &stem;
                    }
                    first = Some(stem);
                    false
                })
            };
            let detail_ids: Vec<_> = rows.iter().filter(|(m, _)| m.has_detail).map(|(m, _)| m.rid).collect();
            if !rows.iter().any(|(m, _)| enough(&m.text) || enough(&m.search_extra)) {
                unsupported = detail_ids.is_empty() || historical || !txn.details(&detail_ids)?.iter().any(|(_, detail)| enough(detail));
            }
        }
        return Ok(if unsupported { "abstain" } else { "answerable" });
    }
    // Free-form task cues and scoped lists aren't necessarily questions.
    if !question || (named.len() != 1 && pending_direct.is_empty()) {
        return Ok("answerable");
    }
    let mut topic = terms(query);
    for subject in subjects {
        for stem in fts::terms(&subject) {
            topic.remove(&stem);
        }
    }
    if !historical {
        for node in txn.nodes(named)? {
            for name in std::iter::once(&node.name).chain(node.aliases.iter()) {
                for stem in fts::terms(name) {
                    topic.remove(&stem);
                }
            }
        }
    } else {
        for (m, _) in rows {
            if let Some(t) = &m.triple {
                if m.subject_rid.is_some_and(|id| named.contains(&id)) {
                    for stem in fts::terms(&t.subject) {
                        topic.remove(&stem);
                    }
                }
            }
        }
    }
    if topic.is_empty() {
        return Ok("answerable");
    }
    let mut direct: HashSet<_> = if historical {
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
    if direct.is_empty() {
        // Entity linkage can be pending immediately after an acknowledged write.
        return Ok("answerable");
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
    // A detail is indexed independently of its gist. Lack of a matching gist cannot
    // justify withholding such a result.
    let detail = head.iter().any(|(m, _)| m.has_detail && direct.contains(&m.rid));
    let best = aligned.iter().map(|x| x.2).max().unwrap_or_default();
    if !detail
        && snippets.is_empty()
        && (best == 0 || best * 2 < strongest || support::missing_attribute(query, &topic, aligned.iter().map(|(_, words, _)| words)))
    {
        return Ok("abstain");
    }
    let facts: Vec<_> = aligned
        .iter()
        .filter(|(m, _, n)| m.kind() == Kind::Fact && *n > 0 && m.triple.is_none())
        .collect();
    for (i, (a, left, n)) in facts.iter().enumerate() {
        for (b, right, m) in &facts[i + 1..] {
            if *n >= 2 && *m >= 2 && contradictory(&a.text, &b.text, left, right) {
                return Ok("conflict");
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
        return Ok("ambiguous");
    }
    Ok("answerable")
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
