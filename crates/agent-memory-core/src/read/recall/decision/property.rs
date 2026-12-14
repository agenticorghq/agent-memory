//! A recognized property needs visible evidence in one observation.
//! Keep same-subject support separate from the broader retrieval shortlist.

use std::collections::HashMap;

use super::{attribute, contradictory, terms, Decision, HashSet, MemRid, Memory, ReadTxn, Snippet, StoreError};
use crate::read::recall::pack::GIST_MAX;

/// Supplemental evidence is carried only for the lifetime of this request.
/// The packer charges it with the original memory and discards both together.
#[derive(Default)]
pub(in crate::read::recall) struct Proof {
    pub details: HashMap<MemRid, String>,
    quotes: Vec<(MemRid, String)>,
}

impl Proof {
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
) -> Result<Option<Decision>, StoreError> {
    let Some(question) = attribute::parse(query, topic) else {
        return Ok(None);
    };
    let mut ids = Vec::new();
    let mut selected = Vec::new();
    let mut observations = Vec::new();
    for m in rows {
        if let Some(text) = question.support(&m.text, names, true) {
            if m.text.len() > GIST_MAX && !m.text.get(..GIST_MAX).is_some_and(|s| s.contains(text)) {
                if text.len() > GIST_MAX {
                    continue;
                }
                proof.quotes.push((m.rid, text.to_owned()));
            }
            observations.push(text);
            ids.push(m.rid);
        }
    }
    for (index, s) in snippets {
        if let Some(text) = question.support(&s.text, names, false) {
            observations.push(text);
            selected.push(*index);
        }
    }
    // Never use a present-day detail as evidence for an old revision.
    // Avoid partial details on the wire and unbounded text in the pack.
    let details;
    if ids.is_empty() && selected.is_empty() && !historical {
        let with_detail: Vec<_> = rows.iter().filter(|m| m.has_detail).map(|m| m.rid).collect();
        if !with_detail.is_empty() {
            details = txn.details(&with_detail)?;
            for (id, detail) in &details {
                if detail.len() <= GIST_MAX {
                    if let Some(text) = question.support(detail, names, true) {
                        observations.push(text);
                        proof.details.insert(*id, detail.clone());
                        ids.push(*id);
                    }
                }
            }
        }
    }
    let mut decision = Decision::selected(ids, selected);
    if observations.len() > 1 {
        let sets: Vec<_> = observations.iter().map(|s| terms(s)).collect();
        let disagreement = observations
            .iter()
            .enumerate()
            .any(|(i, a)| (i + 1..observations.len()).any(|j| contradictory(a, observations[j], &sets[i], &sets[j])));
        if let Decision::Supported { conflict, .. } = &mut decision {
            *conflict = disagreement;
        }
    }
    Ok(Some(decision))
}
