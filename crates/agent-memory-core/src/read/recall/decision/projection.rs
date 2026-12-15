//! Final selection is subtractive. Only a complete, budgeted pair can
//! produce a derived span or any exposure for its endpoints.

use std::collections::HashMap;

use agent_memory_proto::v1::RecallEventSpan;

use super::{chronology, MemRid, Memory, Snippet};

pub(in crate::read::recall) enum Decision {
    Answerable,
    Abstain,
    Ambiguous,
    Context(Vec<MemRid>),
    Corroborated(MemRid, usize),
    Alternatives([MemRid; 2]),
    Linked([MemRid; 2]),
    RoleContext {
        anchor: MemRid,
        credential: Option<MemRid>,
    },
    Supported {
        memories: Vec<MemRid>,
        snippets: Vec<usize>,
        conflict: bool,
    },
    Pair([MemRid; 2]),
    Observations([MemRid; 2]),
}

/// Keep dependent evidence atomic until packing has applied its limits.
pub(in crate::read::recall) enum Comparison {
    Verified(RecallEventSpan),
    Observations,
    Reports(usize),
}

impl Comparison {
    pub(in crate::read::recall) fn required(&self) -> usize {
        match self {
            Self::Reports(n) => *n,
            Self::Verified(_) | Self::Observations => 2,
        }
    }

    pub(in crate::read::recall) fn deliver(self, warnings: &mut Vec<String>) -> Option<RecallEventSpan> {
        match self {
            Self::Reports(_) => None,
            Self::Verified(span) => Some(span),
            Self::Observations => {
                warnings.push("event_span_unverified".into());
                None
            }
        }
    }
}

impl Decision {
    pub(super) fn selected(memories: Vec<MemRid>, snippets: Vec<usize>) -> Self {
        if memories.is_empty() && snippets.is_empty() {
            Self::Abstain
        } else {
            Self::Supported {
                memories,
                snippets,
                conflict: false,
            }
        }
    }

    pub(in crate::read::recall) fn apply(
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
            Self::RoleContext { anchor, credential } => {
                ranked.retain(|(m, _)| m.rid == anchor || Some(m.rid) == credential);
                snippets.clear();
                if ranked.len() == 2 && ranked[0].0.rid != anchor {
                    ranked.swap(0, 1);
                }
                let note = notes.entry(anchor).or_default();
                if !note.is_empty() {
                    note.push(' ');
                }
                note.push_str("(role identified, scope of permission unverified)");
                ("ambiguous", Some(Comparison::Reports(1 + usize::from(credential.is_some()))))
            }
            Self::Abstain => {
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
            Self::Pair(ids) | Self::Observations(ids) => {
                ranked.retain(|(m, _)| ids.contains(&m.rid));
                snippets.clear();
                if matches!(self, Self::Observations(_)) {
                    if ranked.len() != 2 || ranked[0].0.rid == ranked[1].0.rid {
                        ranked.clear();
                        return ("abstain", None);
                    }
                    // Keep retrieval order. Charge the caution to the first
                    // line so even text-only clients see the qualification.
                    let note = notes.entry(ranked[0].0.rid).or_default();
                    if !note.is_empty() {
                        note.push(' ');
                    }
                    note.push_str("(related observations, order and interval unverified)");
                    return ("answerable", Some(Comparison::Observations));
                }
                // Comparisons have an intrinsic order. Preserve retrieval scores
                // but present the same sequence in both output formats.
                if ranked.len() == 2 && ranked[0].0.rid != ids[0] {
                    ranked.swap(0, 1);
                }
                let [(first, _), (last, _)] = ranked.as_slice() else {
                    ranked.clear();
                    return ("abstain", None);
                };
                let Ok(days) = u32::try_from(chronology::elapsed_days(first.valid_from, last.valid_from)) else {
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
