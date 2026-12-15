//! Support for unscoped searches. Match content within one eligible source,
//! so fragments of several unrelated hits cannot together prove a phrase.

use super::{feedback, fts, lexical, Decision, HashSet, MemRid, Memory, ReadTxn, Snippet, StoreError};

/// Keyword searches may include contextual hits (e.g. messages from a
/// longer thread). At least one visible source must corroborate the
/// search independently. Punctuation and query order do not change this.
pub(super) fn keywords(query: &str, rows: &[(Memory, f64)], snippets: &[Snippet]) -> Option<Decision> {
    let tokens = lexical::query_terms(query);
    let keys = content(&tokens);
    if keys.len() < 2 {
        return None;
    }
    let mut matched = false;
    let mut relevant = |text: &str| {
        let mut visible = text.len().min(super::super::pack::GIST_MAX);
        while !text.is_char_boundary(visible) {
            visible -= 1;
        }
        let words = fts::terms(&text[..visible]);
        let mut common = words.iter().filter(|w| keys.contains(w.as_str()));
        let first = common.next()?;
        matched |= common.any(|word| word != first);
        Some(())
    };
    let mut ids: Vec<_> = rows.iter().take(24).filter_map(|(m, _)| relevant(&m.text).map(|_| m.rid)).collect();
    let selected = snippets
        .iter()
        .enumerate()
        .filter_map(|(i, s)| relevant(&s.text).map(|_| i))
        .collect();
    if !matched {
        return None;
    }
    // A wide kind-filtered search may request more results than the
    // proof shortlist. Only append complete lexical hits from the
    // requested window. They cannot establish support for the search.
    for (m, _) in rows.iter().skip(24) {
        let end = m.text.len().min(super::super::pack::GIST_MAX);
        let end = (0..=end).rev().find(|&i| m.text.is_char_boundary(i)).unwrap_or_default();
        let words = fts::terms(&m.text[..end]);
        if keys.iter().all(|key| words.iter().any(|w| w.as_str() == *key)) {
            ids.push(m.rid);
        }
    }
    Some(Decision::selected(ids, selected))
}

// Technical questions may name a literal program symbol as well as a
// relation. A typed predicate can supply the relation even when the
// sentence only gives its value. Match every intact identifier and
// bind the remaining search terms within the same visible record.
pub(super) fn technical(query: &str, rows: &[&Memory]) -> Option<Decision> {
    if !query.contains('_') {
        return None;
    }
    let boundary = |c: char| !c.is_alphanumeric() && c != '_';
    let symbols: Vec<_> = query
        .split(boundary)
        .filter(|s| s.contains('_') && s.split('_').all(|part| !part.is_empty()))
        .collect();
    if symbols.is_empty() || query.contains([';', '\n']) {
        return None;
    }
    let mut topic = super::terms(query);
    for symbol in &symbols {
        for term in fts::terms(symbol) {
            topic.remove(&term);
        }
    }
    if topic.is_empty() {
        return None;
    }
    let mut ids = Vec::new();
    for m in rows {
        if m.text.len() > super::super::pack::GIST_MAX {
            continue;
        }
        let mut source = m.text.split(boundary);
        if !symbols.iter().all(|symbol| source.any(|s| s.eq_ignore_ascii_case(symbol))) {
            continue;
        }
        let mut words = super::terms(&m.text);
        if let Some(t) = &m.triple {
            if !t.subject.eq_ignore_ascii_case(symbols[0]) {
                continue;
            }
            words.extend(fts::terms(&t.predicate));
            words.extend(fts::terms(&t.object));
        }
        let deployment = m.triple.is_some() && !words.is_disjoint(&topic)
            || symbols.len() == 2 && m.text.split(boundary).any(|w| matches!(w, "uses" | "runs" | "requires"));
        if topic
            .iter()
            .all(|word| words.contains(word) || deployment && matches!(word.as_str(), "run" | "use"))
        {
            ids.push(m.rid);
        }
    }
    (!ids.is_empty()).then(|| Decision::selected(ids, vec![]))
}

pub(super) fn supported(
    txn: &dyn ReadTxn,
    query: &str,
    rows: &[(Memory, f64)],
    snippets: &[Snippet],
    vectors: &[(MemRid, f64)],
    lex: &lexical::LexResult,
    historical: bool,
) -> Result<bool, StoreError> {
    if !snippets.is_empty() {
        return Ok(true);
    }
    let exact = !lex.hits.is_empty() && rows.iter().any(|(m, _)| lex.hits.iter().any(|(l, _)| m.rid == l.rid));
    let mut eligible = vectors.iter().filter(|(id, _)| rows.iter().any(|(m, _)| id == &m.rid));
    let best = eligible.next().map(|(_, score)| *score).unwrap_or_default();
    if best >= 0.86 {
        return Ok(true);
    }
    let terms = lexical::query_terms(query);
    if !exact {
        let margin = eligible.next().map_or(0.0, |(_, next)| best - *next);
        // Cosine rank and margin alone are weak evidence for a short
        // label when none of its words exists in the index. Keep strong
        // independent matches above and the full question path below.
        let missing_label = terms.len() <= 4
            && !terms.is_empty()
            && lex.unmatched.len() >= terms.len()
            && query.chars().all(|c| c.is_alphanumeric() || c.is_whitespace())
            && content(&terms).len() == terms.len();
        let semantic = !missing_label && terms.len() > 1 && (best >= 0.82 || best >= 0.79 && margin >= 0.02);
        return Ok(semantic || lex.unmatched.is_empty() && lex.hits.is_empty());
    }

    // Long free-form task prompts, code, prose and identifiers are not
    // noun phrases. Preserve their established lexical and semantic path.
    if !(2..=8).contains(&terms.len()) || !query.chars().all(|c| c.is_alphanumeric() || c.is_whitespace()) {
        return Ok(true);
    }
    let topic = content(&terms);
    if topic.len() < 2
        || terms.iter().any(|t| {
            matches!(
                t.token.as_str(),
                "what" | "which" | "why" | "how" | "who" | "where" | "when" | "did" | "does" | "please" | "should" | "would"
            )
        })
    {
        return Ok(true);
    }

    if rows
        .iter()
        .any(|(m, _)| corroborates(&topic, &m.text) || corroborates(&topic, &m.search_extra))
    {
        return Ok(true);
    }
    // A hit in a detail can have no matching gist. Historical queries
    // must not use a present-day detail to attest an old version.
    let ids: Vec<_> = rows.iter().filter(|(m, _)| m.has_detail).map(|(m, _)| m.rid).collect();
    Ok(!historical && !ids.is_empty() && txn.details(&ids)?.iter().any(|(_, detail)| corroborates(&topic, detail)))
}

fn content(terms: &[lexical::Term]) -> HashSet<&str> {
    terms
        .iter()
        .filter(|t| {
            !feedback::STOP.contains(&t.token.as_str())
                && !matches!(
                    t.token.as_str(),
                    "under"
                        | "above"
                        | "below"
                        | "over"
                        | "behind"
                        | "beside"
                        | "between"
                        | "within"
                        | "near"
                        | "through"
                        | "around"
                        | "against"
                )
        })
        .map(|t| t.stem.as_str())
        .collect()
}

fn corroborates(topic: &HashSet<&str>, text: &str) -> bool {
    let mut first = None;
    for stem in fts::terms(text) {
        if topic.contains(stem.as_str()) {
            match &first {
                Some(word) if word != &stem => return true,
                None => first = Some(stem),
                _ => {}
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn function_words_and_repeated_roots_do_not_count_as_two_hits() {
        let query = lexical::query_terms("woven flags under a cherry tree");
        let words = content(&query);
        assert!(!corroborates(&words, "The flags are under a flag."));
        assert!(corroborates(&words, "An old flag in the cherry orchard."));
        assert!(corroborates(&words, "Freshly woven flags."));
        let query = lexical::query_terms("copper bracelets");
        assert!(!corroborates(&content(&query), "Collect copper coins."));
    }
}
