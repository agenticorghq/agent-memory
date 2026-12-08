//! Appraisal (model §4): the ten channels, the source factor `τ`, calibration of the agent's
//! self-report, the noisy-OR combination with its caps, valence, surprise and the emotion labels.
//! Everything here is pure: the appraise and reappraise stages (`pipeline/appraise.rs`) gather the
//! signals and write the result.

pub mod calibrate;
pub mod combine;

use crate::model::enums::Trust;

/// The channels with their weights `w` (model §4.2), in the schema's numbering (`signals.channel`).
pub const CHANNELS: [(&str, f64); 10] = [
    ("feedback", 0.9),
    ("outcome", 0.8),
    ("stakes", 0.6),
    ("surprise", 0.6),
    ("tag", 0.5),
    ("goal", 0.4),
    ("repetition", 0.4),
    ("social", 0.3),
    ("novelty", 0.3),
    ("self_report", 0.3),
];

/// The weight of a channel (0 for an unknown name).
pub fn weight(channel: &str) -> f64 {
    CHANNELS.iter().find(|c| c.0 == channel).map_or(0.0, |c| c.1)
}

/// The source kind of a signal the engine wrote after calibrating a self-report: the stored
/// value is the calibrated `x_self`, so a re-appraisal does not depend on statistics that moved.
pub const CALIBRATED: &str = "calibrated";

/// The source kind of the agent's raw self-report (`remember --intensity`).
pub const SELF_REPORT: &str = "self_report";

/// `τ(source)`: admin, system and person 1.0; hook and agent 0.7; external 0.3 (model §4.2).
/// Channels the engine computes carry the memory's own trust; the self-report always agent trust.
pub fn tau(source_kind: &str, trust: Trust) -> f64 {
    match source_kind {
        "hook" | SELF_REPORT | CALIBRATED => 0.7,
        _ => match trust {
            Trust::Admin | Trust::System | Trust::Person => 1.0,
            Trust::Agent => 0.7,
            Trust::External => 0.3,
        },
    }
}
