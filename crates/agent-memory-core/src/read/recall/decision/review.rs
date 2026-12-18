//! A second look at intact witnesses that already passed the snapshot's
//! policy checks. A score can veto or prioritize an authorized proposal.
//! It cannot establish a subject, revive a hidden row or invent an answer.

use super::{assertion, fts, message, recollection, relevance, Decision, Kind, MemRid, Memory, Operator, Proof, Snippet};
use crate::model::enums::{Sensitivity, Status, Trust};
use crate::read::recall::{
    episodes::Speakers,
    trace::{ReviewResult, ReviewTrace},
};

pub(super) struct Review<'a> {
    pub query: &'a str,
    pub names: &'a [String],
    pub rows: &'a [&'a Memory],
    pub snippets: &'a [(usize, &'a Snippet)],
    pub mentions: &'a [super::Mention],
    pub speakers: &'a Speakers,
    pub vectors: &'a [(MemRid, f64)],
    pub conversational: bool,
    pub scoped: bool,
    pub historical: bool,
    pub typed_preference: bool,
    pub kinds: &'a [Kind],
    pub multiple: bool,
    pub blocked: bool,
}

#[derive(Clone, Copy)]
enum Source {
    Memory(MemRid),
    Message(usize),
}

struct Witness<'a> {
    source: Source,
    text: &'a str,
}

impl Review<'_> {
    /// Specialized routes permit only their own kind of witness.
    pub(super) fn resolve(&self, first: Decision, operator: &mut Operator, proof: &mut Proof) -> Decision {
        if !matches!(first, Decision::Abstain)
            || self.blocked
            || self.query.len() > 384
            || fts::unicode61(self.query).len() > 48
            || (self.historical && !self.typed_preference)
        {
            return first;
        }
        let trace = &mut proof.review;
        trace.result = ReviewResult::NoWitness;
        let mut witness = None;
        if !self.historical && self.kinds.is_empty() && !self.multiple && *operator != Operator::Preference {
            for &(index, snippet) in self.snippets.iter().take(10) {
                if !self.speakers.reviewable[index] {
                    continue;
                }
                trace.considered += 1;
                if message::supports(self.query, snippet, self.conversational && self.speakers.first_person[index]) {
                    if witness.is_some() {
                        trace.result = ReviewResult::Competing;
                        return first;
                    }
                    witness = Some(Witness {
                        source: Source::Message(index),
                        text: &snippet.text,
                    });
                }
            }
        }
        if (self.scoped || self.multiple || self.conversational) && matches!(operator, Operator::Observation | Operator::Preference) {
            for &row in self.rows.iter().take(24) {
                if row.stale
                    || row.trust == Trust::External
                    || row.sensitivity != Sensitivity::Normal
                    || !(row.status == Status::Active || self.historical && row.status == Status::Retired)
                    || self.typed_preference && row.kind() != Kind::Preference
                {
                    continue;
                }
                trace.considered += 1;
                if let Some(text) = assertion::witness(self.query, self.names, row) {
                    if witness.is_some() {
                        trace.result = ReviewResult::Competing;
                        return first;
                    }
                    witness = Some(Witness {
                        source: Source::Memory(row.rid),
                        text,
                    });
                }
            }
        }

        if let Some(w) = witness {
            let score = relevance::score(self.query, w.text);
            trace.scored += 1;
            if score < relevance::RECALL_FLOOR {
                trace.result = ReviewResult::Weak;
                return first;
            }
            trace.above_floor += 1;
            return match w.source {
                Source::Memory(id) => {
                    let ids = proof.passages(self.rows, vec![(id, w.text.to_owned())]);
                    if !ids.is_empty() {
                        proof.review.result = ReviewResult::Assertion;
                    }
                    Decision::selected(ids, vec![])
                }
                Source::Message(index) => {
                    trace.result = ReviewResult::Message;
                    Decision::selected(vec![], vec![index])
                }
            };
        }
        if self.conversational && matches!(operator, Operator::Observation | Operator::Property) {
            if let Some(choice) = super::attestation::resolve(self, proof) {
                return choice;
            }
        }
        if self.conversational && matches!(operator, Operator::Observation | Operator::Personal) {
            return context(self.query, self.rows, self.vectors, operator, proof);
        }
        first
    }
}

/// Keep uncertainty in the output, including when a sole passage ranks
/// very highly. Do not compare raw vector ranks across stores or spaces.
pub(super) fn context(query: &str, rows: &[&Memory], vectors: &[(MemRid, f64)], operator: &mut Operator, proof: &mut Proof) -> Decision {
    let request = recollection::Request::parse(query);
    let dialogue = recollection::dialogue::Dialogue::parse(query);
    if request.is_none() && dialogue.is_none() {
        return Decision::Abstain;
    }
    let trace = &mut proof.review;
    let mut candidates: Vec<(f32, MemRid, String)> = Vec::new();
    for &m in rows.iter().take(24) {
        trace.considered += 1;
        let cosine = vectors.iter().take(50).find(|(rid, _)| *rid == m.rid).map(|p| p.1);
        let mut quotes = request.as_ref().map_or_else(Vec::new, |r| recollection::candidates(r, m));
        let open_goal = !quotes.is_empty() && request.as_ref().is_some_and(|r| r.open_goal());
        if quotes.is_empty() {
            if let Some(topic) = &dialogue {
                let nearest = vectors.first().is_some_and(|(id, co)| *id == m.rid && (0.8..=1.0).contains(co));
                quotes.extend(topic.passages(m, nearest).into_iter().map(str::to_owned));
            }
        }
        let mut best = None;
        for text in quotes {
            let Some(score) = related(query, &text, cosine, open_goal, trace) else {
                continue;
            };
            if best.as_ref().is_none_or(|(previous, _, _)| score > *previous) {
                best = Some((score, m.rid, text));
            }
        }
        candidates.extend(best);
    }
    candidates.sort_by(|a, b| b.0.total_cmp(&a.0));
    let Some(&(top, _, _)) = candidates.first() else {
        trace.result = if trace.scored == 0 {
            ReviewResult::NoWitness
        } else {
            ReviewResult::Weak
        };
        return Decision::Abstain;
    };
    // Two close, distinct leads may be useful for the same discussion.
    // Preserve the original ordering of evidence on the response surface.
    let mut selected = Vec::new();
    for (score, id, text) in candidates {
        if score < top * 0.8 || selected.len() == 2 {
            break;
        }
        if !selected.iter().any(|(_, t)| *t == text) {
            selected.push((id, text));
        }
    }
    let ids = proof.passages(rows, selected);
    if ids.is_empty() {
        return Decision::Abstain;
    }
    *operator = Operator::Context;
    proof.review.result = ReviewResult::Context;
    Decision::Context(ids)
}

fn related(query: &str, passage: &str, cosine: Option<f64>, open_goal: bool, trace: &mut ReviewTrace) -> Option<f32> {
    let score = relevance::score(query, passage);
    trace.scored += 1;
    if score < relevance::RECALL_FLOOR {
        return None;
    }
    trace.above_floor += 1;
    // For open advice with several anchors and a distinct solution,
    // accept positive model odds. Specific recollections require the
    // conservative operating point or corroboration from this very row.
    let similarity = cosine.filter(|c| (0.0..=1.0).contains(c)).unwrap_or_default() as f32;
    if score < relevance::THRESHOLD && similarity < 0.79 && !(open_goal && score >= 0.5) {
        return None;
    }
    Some(score * (1.0 + similarity))
}
