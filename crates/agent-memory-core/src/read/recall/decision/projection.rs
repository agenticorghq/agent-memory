//! Final selection is subtractive. Only a complete, budgeted pair can
//! produce a derived span or any exposure for its endpoints.

use std::collections::HashMap;

use agent_memory_proto::v1::RecallEventSpan;

use super::{AbstainReason, MemRid, Memory, Snippet};
use crate::read::recall::verdict::Finding;

/// Signed UTC calendar-day difference between two millisecond timestamps (`last - first`).
pub(super) fn elapsed_days(first_ms: i64, last_ms: i64) -> i64 {
    const DAY_MS: i64 = 86_400_000;
    last_ms.div_euclid(DAY_MS) - first_ms.div_euclid(DAY_MS)
}

pub(in crate::read::recall) enum Decision {
    Answerable,
    Abstain(AbstainReason),
    Ambiguous,
    Context(Vec<MemRid>),
    Corroborated(MemRid, usize),
    Alternatives([MemRid; 2]),
    Linked([MemRid; 2]),
    Supported {
        memories: Vec<MemRid>,
        snippets: Vec<usize>,
        conflict: bool,
    },
    Pair([MemRid; 2]),
}

/// Keep dependent evidence atomic until packing has applied its limits.
pub(in crate::read::recall) enum Comparison {
    Verified(RecallEventSpan),
    Reports(usize),
}

impl Comparison {
    pub(in crate::read::recall) fn required(&self) -> usize {
        match self {
            Self::Reports(n) => *n,
            Self::Verified(_) => 2,
        }
    }

    pub(in crate::read::recall) fn deliver(self, _warnings: &mut Vec<String>) -> Option<RecallEventSpan> {
        match self {
            Self::Reports(_) => None,
            Self::Verified(span) => Some(span),
        }
    }
}

/// A decision and the other candidates in its scope, in rank order. The verifier reads each memory
/// alone, so it can say that memory answers, but not that one more item of a count, a sum or an
/// order of events isn't among the rest: an answered question keeps them, after the answer.
pub(in crate::read::recall) struct Choice {
    pub decision: Decision,
    pub related: Vec<MemRid>,
    pub check: Check,
}

/// What judged that the memories answer. Finding them says only that they are the closest ones, and
/// a small memory always has some.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::read::recall) enum Check {
    Read,
    /// They have the words of a query that is no question.
    Words,
    Nothing,
}

impl From<Decision> for Choice {
    fn from(decision: Decision) -> Self {
        Self {
            decision,
            related: vec![],
            check: Check::Read,
        }
    }
}

impl Choice {
    /// Memories that were found, not judged.
    pub(super) fn unchecked(decision: Decision) -> Self {
        Self::from(decision).not_checked()
    }

    pub(super) fn not_checked(self) -> Self {
        Self {
            check: Check::Nothing,
            ..self
        }
    }

    /// Memories that match a label by its words.
    pub(super) fn by_words(decision: Decision) -> Self {
        Self {
            check: Check::Words,
            ..decision.into()
        }
    }

    /// What the reader of the text has to know about it.
    pub(in crate::read::recall) fn finding(&self) -> Finding {
        match (&self.decision, self.check) {
            (Decision::Ambiguous, _) => Finding::UnclearName,
            (Decision::Abstain(AbstainReason::LabelLexicalMiss), _) => Finding::NoMatch,
            (Decision::Abstain(AbstainReason::VerifierAbstain), _) => Finding::NoneAnswers,
            (Decision::Abstain(_), _) => Finding::Nothing,
            (Decision::Supported { conflict: true, .. }, _) => Finding::Disagree,
            (Decision::Alternatives(_), _) => Finding::Several,
            (Decision::Context(_), _) => Finding::RelatedOnly,
            (_, Check::Nothing) => Finding::Unchecked,
            (_, Check::Words) => Finding::Matched,
            (_, Check::Read) => Finding::Answered,
        }
    }

    /// Whether the verifier read the candidates and none is an answer.
    pub(super) fn none_answers(&self) -> bool {
        matches!(
            self.decision,
            Decision::Abstain(AbstainReason::VerifierAbstain) | Decision::Context(_)
        )
    }

    /// Whether this choice leaves the full ranked candidate list unfiltered (`Decision::Answerable`).
    pub(in crate::read::recall) fn is_unfiltered(&self) -> bool {
        matches!(self.decision, Decision::Answerable)
    }

    /// Applies the decision: `ranked` and `snippets` keep what it is about, and what is only related comes back.
    pub(in crate::read::recall) fn apply(
        self,
        ranked: &mut Vec<(Memory, f64)>,
        snippets: &mut Vec<Snippet>,
        notes: &mut HashMap<MemRid, String>,
    ) -> Applied {
        let mut memories: Vec<_> = ranked.iter().filter(|(m, _)| self.related.contains(&m.rid)).cloned().collect();
        let mut messages = match self.check {
            Check::Read if self.decision.has_related() => snippets.clone(),
            _ => vec![],
        };
        let (status, comparison) = self.decision.apply(ranked, snippets, notes);
        if status == "abstain" {
            memories.clear();
            messages.clear();
        }
        messages.retain(|s| !snippets.iter().any(|kept| kept.place() == s.place()));
        let status = if status == "answerable" && self.check == Check::Nothing {
            "unchecked"
        } else {
            status
        };
        Applied {
            status,
            comparison,
            memories,
            messages,
        }
    }
}

/// What a decision made of the candidates, with those that are only related to the answer.
pub(in crate::read::recall) struct Applied {
    pub status: &'static str,
    pub comparison: Option<Comparison>,
    pub memories: Vec<(Memory, f64)>,
    pub messages: Vec<Snippet>,
}

impl Decision {
    /// Adds the rest of the candidates, unless nothing in memory answers or the name is unclear.
    pub(super) fn with_related(self, candidates: &[&Memory]) -> Choice {
        let chosen: &[MemRid] = match &self {
            Self::Supported { memories, .. } => memories,
            Self::Linked(ids) | Self::Pair(ids) | Self::Alternatives(ids) => ids,
            Self::Corroborated(id, _) => std::slice::from_ref(id),
            Self::Answerable | Self::Abstain(_) | Self::Ambiguous | Self::Context(_) => return self.into(),
        };
        let related = candidates.iter().map(|m| m.rid).filter(|r| !chosen.contains(r)).collect();
        Choice {
            decision: self,
            related,
            check: Check::Read,
        }
    }

    /// Whether the decision names what answers, so that anything else can only be related.
    fn has_related(&self) -> bool {
        !matches!(self, Self::Answerable | Self::Abstain(_) | Self::Ambiguous | Self::Context(_))
    }

    pub(in crate::read::recall) fn abstain_reason(&self) -> Option<AbstainReason> {
        match self {
            Self::Abstain(reason) => Some(*reason),
            _ => None,
        }
    }

    pub(super) fn selected(memories: Vec<MemRid>, snippets: Vec<usize>) -> Self {
        if memories.is_empty() && snippets.is_empty() {
            Self::Abstain(AbstainReason::NoCandidates)
        } else {
            Self::Supported {
                memories,
                snippets,
                conflict: false,
            }
        }
    }

    fn apply(
        self,
        ranked: &mut Vec<(Memory, f64)>,
        snippets: &mut Vec<Snippet>,
        notes: &mut HashMap<MemRid, String>,
    ) -> (&'static str, Option<Comparison>) {
        match self {
            Self::Answerable => ("answerable", None),
            Self::Ambiguous => ("ambiguous", None),
            Self::Corroborated(rid, index) => {
                ranked.retain(|(m, _)| m.rid == rid);
                let mut cursor = 0;
                snippets.retain(|_| {
                    let keep = cursor == index;
                    cursor += 1;
                    keep
                });
                ("answerable", Some(Comparison::Reports(2)))
            }
            Self::Context(ids) => {
                ranked.retain(|(m, _)| ids.contains(&m.rid));
                snippets.clear();
                for (m, _) in ranked {
                    let note = notes.entry(m.rid).or_default();
                    if !note.is_empty() {
                        note.push(' ');
                    }
                    note.push_str("(related conversation only, answer unverified)");
                }
                ("ambiguous", None)
            }
            Self::Alternatives(ids) => {
                ranked.retain(|(m, _)| ids.contains(&m.rid));
                snippets.clear();
                ("ambiguous", Some(Comparison::Reports(ids.len())))
            }
            Self::Linked(ids) => {
                ranked.retain(|(m, _)| ids.contains(&m.rid));
                snippets.clear();
                ("answerable", Some(Comparison::Reports(ids.len())))
            }
            Self::Abstain(_) => {
                ranked.clear();
                snippets.clear();
                ("abstain", None)
            }
            Self::Supported {
                memories,
                snippets: selected,
                conflict,
            } => {
                ranked.retain(|(m, _)| memories.contains(&m.rid));
                let mut index = 0;
                snippets.retain(|_| {
                    let keep = selected.contains(&index);
                    index += 1;
                    keep
                });
                if conflict {
                    ("conflict", Some(Comparison::Reports(memories.len() + selected.len())))
                } else {
                    ("answerable", None)
                }
            }
            Self::Pair(ids) => {
                ranked.retain(|(m, _)| ids.contains(&m.rid));
                snippets.clear();
                // Comparisons have an intrinsic order. Preserve retrieval scores
                // but present the same sequence in both output formats.
                if ranked.len() == 2 && ranked[0].0.rid != ids[0] {
                    ranked.swap(0, 1);
                }
                let [(first, _), (last, _)] = ranked.as_slice() else {
                    ranked.clear();
                    return ("abstain", None);
                };
                let Ok(days) = u32::try_from(elapsed_days(first.valid_from, last.valid_from)) else {
                    ranked.clear();
                    return ("abstain", None);
                };
                let span = RecallEventSpan {
                    first_ref: first.r#ref.clone(),
                    last_ref: last.r#ref.clone(),
                    calendar_days: Some(days),
                };
                // Charge the annotation in the existing budget.
                let note = notes.entry(last.rid).or_default();
                if !note.is_empty() {
                    note.push(' ');
                }
                let unit = if days == 1 { "day" } else { "days" };
                note.push_str(&format!("({days} UTC calendar {unit} after {})", first.r#ref));
                ("answerable", Some(Comparison::Verified(span)))
            }
        }
    }
}
