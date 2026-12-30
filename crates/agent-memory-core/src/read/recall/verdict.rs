//! The line under a recall's text that says what its memories are worth. The typed reply has
//! `answer_status` for that. An agent that uses memory over MCP or the command line reads only the
//! text, where the sections go by kind, so the memory that answers can stand below ten others.

use std::collections::HashMap;

use super::episodes::Snippet;
use super::pack::section;
use crate::storage::{EpisodeRid, MemRid, Memory};

/// What Recall found out about its memories.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Finding {
    Answered,
    Disagree,
    /// More than one answer, for different cases.
    Several,
    /// About the subject, without saying the answer.
    RelatedOnly,
    /// A name in the call fits more than one.
    UnclearName,
    /// They have the words of a query that is no question.
    Matched,
    /// Nothing judged them.
    Unchecked,
    NoMatch,
    /// The check read what is closest, and none of it says the answer.
    NoneAnswers,
    /// There is nothing that it could read.
    Nothing,
}

/// What the packer needs to end the text with a verdict.
#[derive(Debug, Clone, Copy)]
pub struct Verdict<'a> {
    /// `None` for a call that asks nothing.
    pub finding: Option<Finding>,
    /// The memories that the finding is about. The others are only related.
    pub chosen: &'a [MemRid],
    /// What those of them that reply to a request were about.
    pub asked: &'a HashMap<MemRid, String>,
    /// The messages that it is about.
    pub messages: &'a [(EpisodeRid, u32)],
    /// The call looked only at some kinds, or only at memories about something.
    pub narrowed: bool,
    /// Something was found, and the budget has no room for it.
    pub no_room: bool,
}

/// What to do with two memories on one question. Recall can't tell a value that has changed from things that are
/// both true ("allergic to nuts", "allergic to penicillin") or from a dispute, but the reader can.
const WHICH_HOLDS: &str = "Give both if both can be true or people disagree; else newest.";
/// The same if one of them carries a warning: a web page that was read later must not win by its day.
const ONE_IS_DOUBTFUL: &str = "Say so, or ask.";

impl Verdict<'_> {
    /// The verdict when no memory and no message is shown, whether some were `found` or not.
    pub(super) fn without_memories(self, found: bool) -> Self {
        match self.finding {
            None | Some(Finding::UnclearName) => self,
            Some(_) if found => Self { no_room: true, ..self },
            Some(Finding::NoMatch | Finding::NoneAnswers) => self,
            Some(_) if self.no_room => self,
            Some(_) => Self {
                finding: Some(Finding::Nothing),
                ..self
            },
        }
    }

    /// The same finding without the advice to ask for more.
    pub(super) fn brief(self) -> Self {
        match self.finding {
            Some(Finding::NoneAnswers) => Self {
                finding: Some(Finding::Nothing),
                ..self
            },
            _ => self,
        }
    }

    /// Whether something read what was found. Otherwise all of it is alike.
    pub(super) fn judged(&self) -> bool {
        !matches!(self.finding, None | Some(Finding::Matched | Finding::Unchecked))
    }

    /// Whether the finding is about this memory.
    pub(super) fn is_about(&self, rid: MemRid) -> bool {
        self.judged() && self.chosen.contains(&rid)
    }

    /// Whether the finding is about this message.
    pub(super) fn is_about_message(&self, s: &Snippet) -> bool {
        self.judged() && self.messages.contains(&s.place())
    }

    /// The refs of what the finding is about, each once, with the warning that its section carries.
    pub(super) fn refs(&self, memories: &[(Memory, f64)], evidence: &[Snippet]) -> Vec<String> {
        let mut refs: Vec<String> = memories
            .iter()
            .filter(|(m, _)| self.is_about(m.rid))
            .map(|(m, _)| match section(m) {
                warning @ ("STALE" | "SUSPECT" | "UNTRUSTED") => format!("{} ({})", m.r#ref, warning.to_lowercase()),
                _ => m.r#ref.clone(),
            })
            .collect();
        // Other messages of the same conversation may stand next to it.
        let messages = evidence.iter().filter(|s| self.is_about_message(s));
        refs.extend(messages.map(|s| format!("{} #{}", s.hit.episode_ref, s.hit.seq)));
        refs
    }

    /// `others`: related memories are shown as well. `above`: so are rules, conflicts with rules or
    /// reminders, which nothing judged.
    pub(super) fn line(&self, refs: &[String], others: bool, above: bool) -> Option<String> {
        let finding = self.finding?;
        let warned = refs.iter().any(|r| r.ends_with(')'));
        let which = if warned { ONE_IS_DOUBTFUL } else { WHICH_HOLDS };
        let refs = refs.join(", ");
        if self.no_room {
            let what = match finding {
                Finding::Disagree => "memories that disagree",
                Finding::Several => "more than one answer",
                _ => "what was found",
            };
            return Some(format!("NO ROOM for {what}. Ask again with a larger max_tokens or k."));
        }
        let mut line = match finding {
            Finding::Answered => format!("ANSWERED BY {refs}."),
            Finding::Disagree => format!("THESE DISAGREE: {refs}. {which}"),
            Finding::Several => format!("MORE THAN ONE ANSWER: {refs}. {which}"),
            Finding::RelatedOnly => format!("RELATED ONLY, none says the answer: {refs}. Ask before you rely on them."),
            Finding::UnclearName => "UNCLEAR: the name fits more than one. Ask who or what is meant.".into(),
            Finding::Matched => {
                "MATCHED BY WORDS, not judged. Ask a whole question, with a question mark, to learn which one answers.".into()
            }
            Finding::Unchecked => "NOT CHECKED: these are the closest memories, maybe none answers.".into(),
            Finding::NoMatch => "NO MEMORY MATCHES THESE WORDS".into(),
            Finding::NoneAnswers | Finding::Nothing => "NO MEMORY ANSWERS THIS".into(),
        };
        match finding {
            Finding::Answered | Finding::Disagree | Finding::Several if others => {
                line.push_str(" The others are related and may add to it.");
            }
            Finding::NoMatch | Finding::NoneAnswers | Finding::Nothing => {
                line.push_str(if self.narrowed { " among those you asked for." } else { "." });
                if above {
                    line.push_str(" What stands above still counts.");
                }
                line.push_str(match (self.narrowed, finding) {
                    (true, _) => " Ask without kinds and about, look elsewhere, or say you don't know.",
                    (_, Finding::NoMatch) => " Ask a whole question, with a question mark, or use other words.",
                    // The check may be wrong, and a recall of more than 50 is not checked.
                    (_, Finding::NoneAnswers) => {
                        " Ask once more in other words, with `k: 60, max_tokens: 3000`, look elsewhere, or say you don't know."
                    }
                    _ => " Ask in other words, look elsewhere, or say you don't know.",
                });
            }
            _ => {}
        }
        Some(line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(finding: Finding, refs: [&str; 2]) -> String {
        let verdict = Verdict {
            finding: Some(finding),
            chosen: &[],
            asked: &HashMap::new(),
            messages: &[],
            narrowed: false,
            no_room: false,
        };
        verdict.line(&refs.map(String::from), false, false).unwrap()
    }

    #[test]
    fn two_memories_come_with_what_to_do_about_them() {
        let advice = "Give both if both can be true or people disagree; else newest.";
        assert_eq!(
            line(Finding::Disagree, ["m-1", "m-2"]),
            format!("THESE DISAGREE: m-1, m-2. {advice}")
        );
        assert_eq!(
            line(Finding::Several, ["m-1", "m-2"]),
            format!("MORE THAN ONE ANSWER: m-1, m-2. {advice}")
        );
    }

    #[test]
    fn a_memory_that_carries_a_warning_does_not_win_by_its_day() {
        for warning in ["untrusted", "suspect", "stale"] {
            let doubtful = format!("m-2 ({warning})");
            for refs in [["m-1", &doubtful], [&doubtful, "m-1"]] {
                assert!(line(Finding::Disagree, refs).ends_with(". Say so, or ask."));
                assert!(line(Finding::Several, refs).ends_with(". Say so, or ask."));
            }
        }
    }
}
