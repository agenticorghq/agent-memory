//! Final selection is subtractive. Only a complete, budgeted pair can
//! produce a derived span or any exposure for its endpoints.

use std::collections::HashMap;

use agent_memory_proto::v1::RecallEventSpan;

use super::{chronology, MemRid, Memory, Snippet};

pub(in crate::read::recall) enum Decision {
    Answerable,
    Abstain,
    Ambiguous,
    Conflict,
    Supported {
        memories: Vec<MemRid>,
        snippets: Vec<usize>,
        conflict: bool,
    },
    Pair([MemRid; 2]),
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
    ) -> (&'static str, Option<RecallEventSpan>) {
        match self {
            Self::Answerable => ("answerable", None),
            Self::Conflict => ("conflict", None),
            Self::Ambiguous => ("ambiguous", None),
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
                (if conflict { "conflict" } else { "answerable" }, None)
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
                ("answerable", Some(span))
            }
        }
    }
}
