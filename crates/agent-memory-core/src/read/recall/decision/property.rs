//! A recognized property needs visible evidence in one observation.
//! Keep same-subject support separate from the broader retrieval shortlist.

use std::collections::HashMap;

use super::{attribute, contradictory, terms, Decision, HashSet, MemRid, Memory, ReadTxn, Snippet, StoreError};
use crate::read::recall::pack::GIST_MAX;
use crate::text::name_key;

/// Supplemental evidence is carried only for the lifetime of this request.
/// The packer charges it with the original memory and discards both together.
#[derive(Default)]
pub(in crate::read::recall) struct Proof {
    pub review: crate::read::recall::trace::ReviewTrace,
    pub details: HashMap<MemRid, String>,
    quotes: Vec<(MemRid, String)>,
}

impl Proof {
    /// Validate each proposed passage against the same eligible version. A
    /// quotation outside the rendered prefix travels with its source line.
    pub(super) fn passages(&mut self, sources: &[&Memory], matches: Vec<(MemRid, String)>) -> Vec<MemRid> {
        let mut ids = Vec::new();
        for (rid, text) in matches.into_iter().take(3) {
            if text.trim().is_empty() || text.len() > GIST_MAX || ids.contains(&rid) {
                continue;
            }
            let Some(source) = sources.iter().find(|m| m.rid == rid) else {
                continue;
            };
            let Some(start) = super::passage_window(&source.text).find(&text) else {
                continue;
            };
            if start + text.len() > GIST_MAX {
                self.quotes.push((rid, text));
            }
            ids.push(rid);
        }
        ids
    }

    pub(in crate::read::recall) fn annotate(&self, notes: &mut HashMap<MemRid, String>) {
        for (rid, text) in &self.quotes {
            quote(notes, *rid, text);
        }
        for (rid, text) in &self.details {
            quote(notes, *rid, text);
        }
    }
}

fn quote(notes: &mut HashMap<MemRid, String>, id: MemRid, text: &str) {
    let line = notes.entry(id).or_default();
    if !line.is_empty() {
        line.push(' ');
    }
    line.push('“');
    line.push_str(&crate::sanitize::for_render(text));
    line.push('”');
}

#[allow(clippy::too_many_arguments)]
pub(super) fn select(
    txn: &dyn ReadTxn,
    query: &str,
    topic: &HashSet<String>,
    names: &[String],
    rows: &[&Memory],
    snippets: &[(usize, &Snippet)],
    historical: bool,
    proof: &mut Proof,
    aligner: &super::semantic::SpanAligner<'_>,
) -> Result<Option<Decision>, StoreError> {
    let Some(question) = attribute::parse(query, topic) else {
        return Ok(None);
    };
    let mut witnesses = Vec::new();
    let links_owner = |m: &Memory| {
        m.triple
            .as_ref()
            .is_none_or(|t| names.is_empty() || names.iter().any(|name| name_key(name) == name_key(&t.subject)))
    };
    for &m in rows {
        if let Some(text) = question.support(&m.text, names, links_owner(m)) {
            let quote = m.text.len() > GIST_MAX && !m.text.get(..GIST_MAX).is_some_and(|s| s.contains(text));
            if !quote || text.len() <= GIST_MAX {
                witnesses.push(Witness {
                    source: Source::Memory(m, quote),
                    text,
                });
            }
        }
    }
    for (index, s) in snippets {
        let authored = s
            .author_name
            .as_ref()
            .is_some_and(|author| names.iter().any(|name| name_key(name) == name_key(author)));
        if let Some(text) = question.support_snippet(&s.text, names, authored) {
            witnesses.push(Witness {
                source: Source::Snippet(*index),
                text,
            });
        }
    }
    // Never use a present-day detail as evidence for an old revision.
    // Avoid partial details on the wire and unbounded text in the pack.
    let details;
    if witnesses.is_empty() && !historical {
        let with_detail: Vec<_> = rows.iter().filter(|m| m.has_detail).map(|m| m.rid).collect();
        if !with_detail.is_empty() {
            details = txn.details(&with_detail)?;
            for (id, detail) in &details {
                if detail.len() > GIST_MAX {
                    continue;
                }
                if let Some(m) = rows.iter().copied().find(|m| m.rid == *id) {
                    if let Some(text) = question.support(detail, names, links_owner(m)) {
                        witnesses.push(Witness {
                            source: Source::Detail(m, detail),
                            text,
                        });
                    }
                }
            }
        }
    }
    let pair = disagreement(&witnesses, &question);
    let mut ids = Vec::new();
    let mut selected = Vec::new();
    for (i, witness) in witnesses.into_iter().enumerate() {
        if pair.is_some_and(|pair| !pair.contains(&i)) {
            continue;
        }
        match witness.source {
            Source::Memory(m, quote) => {
                if quote {
                    proof.quotes.push((m.rid, witness.text.to_owned()));
                }
                ids.push(m.rid);
            }
            Source::Detail(m, detail) => {
                proof.details.insert(m.rid, detail.to_owned());
                ids.push(m.rid);
            }
            Source::Snippet(index) => selected.push(index),
        }
    }
    let mut decision = Decision::selected(ids, selected);
    if matches!(decision, Decision::Abstain) && question.is_passive_completion() {
        let matched: Vec<_> = rows
            .iter()
            .filter(|m| super::ground::semantic::logged_state(query, &m.text))
            .map(|m| m.rid)
            .collect();
        let snips: Vec<_> = snippets
            .iter()
            .filter(|(_, s)| super::ground::semantic::logged_state(query, &s.text))
            .map(|(i, _)| *i)
            .collect();
        if !matched.is_empty() || !snips.is_empty() {
            return Ok(Some(Decision::selected(matched, snips)));
        }
    }
    if matches!(decision, Decision::Abstain) && question.is_status_lookup() {
        let matched: Vec<_> = rows
            .iter()
            .filter(|m| super::ground::semantic::reported_status(query, &m.text))
            .map(|m| m.rid)
            .collect();
        let snips: Vec<_> = snippets
            .iter()
            .filter(|(_, s)| super::ground::semantic::reported_status(query, &s.text))
            .map(|(i, _)| *i)
            .collect();
        if !matched.is_empty() || !snips.is_empty() {
            return Ok(Some(Decision::selected(matched, snips)));
        }
    }
    if matches!(decision, Decision::Abstain) && question.is_open() {
        let qtoks = crate::text::fts::unicode61(query);
        let copular_what = matches!(qtoks.first().map(|t| t.text.as_str()), Some("what" | "which"))
            && qtoks
                .get(1)
                .is_some_and(|t| matches!(t.text.as_str(), "is" | "was" | "are" | "were"));
        if !copular_what {
            let qualifiers = super::reports::qualifiers(query, topic);
            if let Some(alt) = super::reports::competing(query, topic, &qualifiers, names, rows, aligner) {
                return Ok(Some(alt));
            }
        }
    }
    if let Decision::Supported { conflict, .. } = &mut decision {
        *conflict = pair.is_some();
    }
    Ok(Some(decision))
}

enum Source<'a> {
    Memory(&'a Memory, bool),
    Detail(&'a Memory, &'a str),
    Snippet(usize),
}

impl Source<'_> {
    fn memory(&self) -> Option<&Memory> {
        match self {
            Self::Memory(m, _) | Self::Detail(m, _) => Some(m),
            Self::Snippet(_) => None,
        }
    }

    fn compatible_with(&self, other: &Self) -> bool {
        self.memory().zip(other.memory()).is_some_and(|(a, b)| {
            a.rid == b.rid
                || a.supersedes == Some(b.rid)
                || b.supersedes == Some(a.rid)
                || a.subject_rid.zip(b.subject_rid).is_some_and(|(a, b)| a != b)
        })
    }
}

struct Witness<'a> {
    source: Source<'a>,
    text: &'a str,
}

fn disagreement(witnesses: &[Witness<'_>], question: &attribute::Question) -> Option<[usize; 2]> {
    if witnesses.len() < 2 {
        return None;
    }
    let keys: Vec<_> = witnesses.iter().map(|w| (terms(w.text), question.qualifiers(w.text))).collect();
    for (i, a) in witnesses.iter().enumerate() {
        for (j, b) in witnesses.iter().enumerate().skip(i + 1) {
            if !a.source.compatible_with(&b.source) && keys[i].1 == keys[j].1 && contradictory(a.text, b.text, &keys[i].0, &keys[j].0) {
                return Some([i, j]);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comparison_selects_two_witnesses_to_the_same_facet_and_context() {
        let query = "What is the lamp price?";
        let question = attribute::parse(query, &terms(query)).unwrap();
        let rows = [
            "The lamp price is $24 in spring.",
            "The lamp price is $30 in winter.",
            "The lamp price is $36 in spring.",
            "The lamp price is $24 in spring.",
        ];
        let witnesses: Vec<_> = rows
            .iter()
            .enumerate()
            .map(|(i, row)| Witness {
                source: Source::Snippet(i),
                text: question.support(row, &[], false).unwrap(),
            })
            .collect();
        assert_eq!(disagreement(&witnesses[..2], &question), None);
        assert_eq!(disagreement(&witnesses, &question), Some([0, 2]));
    }
}
