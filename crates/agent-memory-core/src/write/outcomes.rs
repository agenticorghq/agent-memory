//! The default values of host and hook capture signals (model §4.2): the objective outcome
//! intensities, the stakes channel and people's feedback. Pure functions; `capture_events` writes
//! the rows, the appraise stage (B2) decides how they combine.

use agent_memory_proto::v1::{FeedbackPolarity, Outcome};

/// The source kinds of an `outcome` event (interfaces §8.12).
pub const SOURCE_KINDS: &[&str] = &["ci", "test", "review", "merge", "revert", "incident", "cost", "task"];

/// One outcome signal: intensity `x`, valence and the appraisal tags it carries.
#[derive(Debug, Clone, PartialEq)]
pub struct OutcomeSignal {
    pub x: f32,
    pub valence: f32,
    pub tags: Vec<&'static str>,
}

fn sig(x: f32, valence: f32, tags: &[&'static str]) -> OutcomeSignal {
    OutcomeSignal {
        x,
        valence,
        tags: tags.to_vec(),
    }
}

/// The default signal of an objective result by its source kind and outcome (model §4.2's table;
/// the agent's settings may change it later). `None` for an unspecified outcome.
pub fn default_outcome(source_kind: &str, outcome: Outcome) -> Option<OutcomeSignal> {
    use Outcome::*;
    Some(match (source_kind, outcome) {
        (_, Unspecified) => return None,
        ("incident", o) if o != Success => sig(1.0, -1.0, &["loss"]),
        (_, Reverted) | ("revert", _) => sig(0.8, -0.8, &["loss"]),
        (_, NearMiss) => sig(0.7, -0.5, &["near_miss", "blocked"]),
        ("ci", Failure | Timeout) => sig(0.7, -0.7, &["failure"]),
        ("review", Rejected | Failure) | (_, Rejected) => sig(0.5, -0.5, &["rejected"]),
        (_, Abandoned) | ("task", Failure | Timeout) => sig(0.5, -0.6, &["loss"]),
        ("cost", Failure | Timeout) => sig(0.5, -0.4, &["failure"]),
        (_, Blocked) => sig(0.3, -0.3, &["blocked"]),
        ("merge", Success) => sig(0.4, 0.6, &["success"]),
        (_, Success) => sig(0.3, 0.5, &["success"]),
        (_, Partial) => sig(0.3, 0.0, &[]),
        (_, Failure | Timeout) => sig(0.5, -0.5, &["failure"]),
    })
}

/// A person's feedback: the default strength, the valence and the tag (model §4.2: praise
/// 0.6-0.9, correction 0.6, rebuke 0.9).
pub fn default_feedback(polarity: FeedbackPolarity) -> Option<(f32, f32, &'static str)> {
    Some(match polarity {
        FeedbackPolarity::Praise => (0.7, 0.8, "praised"),
        FeedbackPolarity::Correction => (0.6, -0.6, "corrected"),
        FeedbackPolarity::Rebuke => (0.9, -1.0, "corrected"),
        FeedbackPolarity::Unspecified => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_model_table_rows() {
        let s = default_outcome("ci", Outcome::Failure).unwrap();
        assert_eq!((s.x, s.valence), (0.7, -0.7));
        assert_eq!(default_outcome("test", Outcome::Failure).unwrap().x, 0.5);
        assert_eq!(default_outcome("incident", Outcome::Failure).unwrap().x, 1.0);
        assert_eq!(default_outcome("revert", Outcome::Success).unwrap().valence, -0.8);
        assert_eq!(default_outcome("merge", Outcome::Success).unwrap().valence, 0.6);
        assert_eq!(default_outcome("review", Outcome::Rejected).unwrap().tags, vec!["rejected"]);
        assert_eq!(default_outcome("task", Outcome::Abandoned).unwrap().valence, -0.6);
        assert!(default_outcome("ci", Outcome::Unspecified).is_none());
    }

    #[test]
    fn rebuke_outweighs_correction() {
        assert!(default_feedback(FeedbackPolarity::Rebuke).unwrap().0 > default_feedback(FeedbackPolarity::Correction).unwrap().0);
    }
}
