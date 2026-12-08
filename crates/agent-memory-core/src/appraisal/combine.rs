//! Combining signals into the appraisal (model §4.4, §4.5): per-channel effective values, the
//! noisy-OR salience with its caps, valence, surprise and the derived emotion labels.

use std::collections::HashSet;

use crate::model::enums::Trust;
use crate::model::memory::{Appraisal, SignalWrite};

use super::{calibrate, tau, weight, CALIBRATED, CHANNELS, SELF_REPORT};

/// Wire `Emotion` numbers (0 is neutral or no label: the schema's column has no separate value).
pub const JOY: i32 = 2;
pub const SADNESS: i32 = 3;
pub const FEAR: i32 = 4;
pub const ANGER: i32 = 5;
pub const DISGUST: i32 = 6;
pub const SURPRISE: i32 = 7;

/// The caps of §4.3.
pub const WEAK_CAP: f64 = 0.55;
pub const EXTERNAL_CAP: f64 = 0.4;

/// Channels whose only presence caps salience at [`WEAK_CAP`].
const WEAK: [&str; 4] = ["self_report", "novelty", "repetition", "goal"];

/// What the combination produced: the appraisal and the per-channel contributions `w · x'`.
#[derive(Debug, Clone, PartialEq)]
pub struct Combined {
    pub appraisal: Appraisal,
    pub contributions: Vec<(&'static str, f64)>,
}

/// One channel's aggregate.
#[derive(Default, Clone, Copy)]
struct Agg {
    /// The largest effective value `x'`.
    x: f64,
    /// Σ x' and Σ x'·v over the signals that carry a valence.
    vw: f64,
    vsum: f64,
    count: u32,
}

/// The tag vocabulary of §4.2: outcome tags may arrive as `outcome:<word>`.
fn normalize_tag(t: &str) -> String {
    let t = t.strip_prefix("outcome:").unwrap_or(t).to_ascii_lowercase();
    match t.as_str() {
        "fail" | "failed" => "failure".into(),
        _ => t,
    }
}

/// Combines the signals of one memory (append-only log, in the order written).
pub fn combine(signals: &[SignalWrite]) -> Combined {
    let calibrated = signals.iter().any(|s| s.source_kind == CALIBRATED);
    let mut agg: Vec<Agg> = vec![Agg::default(); CHANNELS.len()];
    let mut tags: HashSet<String> = HashSet::new();
    let mut failures = 0;
    let mut any = false;
    let mut all_external = true;
    for s in signals {
        let Some(i) = CHANNELS.iter().position(|c| c.0 == s.channel) else {
            continue;
        };
        // The raw self-report is replaced by its calibrated twin once there is one.
        if s.source_kind == SELF_REPORT && calibrated {
            continue;
        }
        let raw = f64::from(s.value).clamp(0.0, 1.0);
        let value = if s.source_kind == SELF_REPORT {
            calibrate::x_self(raw, None)
        } else {
            raw
        };
        let x = value * tau(&s.source_kind, s.source_trust);
        let a = &mut agg[i];
        a.count += 1;
        if s.channel == "repetition" {
            // `1 − e^{−(n−1)/3}` for n independent encounters: one signal per re-encounter.
            let n_minus_1 = f64::from(a.count);
            a.x = (1.0 - (-n_minus_1 / 3.0).exp()) * tau(&s.source_kind, s.source_trust);
        } else {
            a.x = a.x.max(x);
        }
        if let Some(v) = s.valence {
            a.vw += x;
            a.vsum += x * f64::from(v).clamp(-1.0, 1.0);
        }
        if x > 0.0 {
            any = true;
            let trust = if matches!(s.source_kind.as_str(), SELF_REPORT | CALIBRATED) {
                Trust::Agent
            } else {
                s.source_trust
            };
            all_external &= trust == Trust::External;
        }
        for t in &s.tags {
            let t = normalize_tag(t);
            if t == "failure" {
                failures += 1;
            }
            // An outcome that undid or dropped work is a loss (model §4.2); a timeout is a failure.
            match t.as_str() {
                "reverted" | "abandoned" => {
                    tags.insert("loss".to_string());
                }
                "timeout" => {
                    failures += 1;
                    tags.insert("failure".to_string());
                }
                _ => {}
            }
            tags.insert(t);
        }
    }
    let mut contributions = Vec::new();
    let mut keep = 1.0;
    let (mut vnum, mut vden) = (0.0, 0.0);
    for (i, (name, w)) in CHANNELS.iter().enumerate() {
        let a = agg[i];
        let wx = (w * a.x).clamp(0.0, 1.0);
        if wx <= 0.0 {
            continue;
        }
        contributions.push((*name, wx));
        keep *= 1.0 - wx;
        if a.vw > 0.0 {
            // The channel's valence is the x'-weighted mean of its signals' valences.
            vnum += wx * (a.vsum / a.vw);
            vden += wx;
        }
    }
    let mut s = if any { 1.0 - keep } else { 0.0 };
    if !contributions.is_empty() && contributions.iter().all(|c| WEAK.contains(&c.0)) {
        s = s.min(WEAK_CAP);
    }
    if any && all_external {
        s = s.min(EXTERNAL_CAP);
    }
    let v = if vden > 0.0 { (vnum / vden).clamp(-1.0, 1.0) } else { 0.0 };
    let x_of = |name: &str| CHANNELS.iter().position(|c| c.0 == name).map_or(0.0, |i| agg[i].x);
    let surprise = x_of("surprise").max(0.5 * x_of("novelty")).clamp(0.0, 1.0);
    let (emotion, emotion2) = labels(v, x_of("stakes"), surprise, &tags, failures);
    Combined {
        appraisal: Appraisal {
            salience: s as f32,
            valence: v as f32,
            surprise: surprise as f32,
            emotion,
            emotion2,
        },
        contributions,
    }
}

/// The emotion labels (§4.5): the highest score ≥ 0.3 and the second; ties in table order. Neutral
/// (nothing reaches 0.3) is 0.
fn labels(v: f64, stakes: f64, surprise: f64, tags: &HashSet<String>, failures: u32) -> (i32, i32) {
    let has = |t: &str| tags.contains(t);
    let neg = (-v).max(0.0);
    let scores = [
        (JOY, if has("success") || has("praised") { v.max(0.0) } else { 0.0 }),
        (SADNESS, if has("loss") { neg } else { 0.0 }),
        (FEAR, stakes * if has("near_miss") { 1.0 } else { neg }),
        (
            ANGER,
            if has("blocked") || has("rule_conflict") || failures >= 3 {
                neg
            } else {
                0.0
            },
        ),
        (DISGUST, if has("rejected") || has("corrected") { neg } else { 0.0 }),
        // SPEC: model §4.5 scores `surprise` as `s`, but its worked example (a revert: sadness, secondary
        // fear) only holds when the label scores the channel's contribution `w · s` (0.42 < fear's 0.56).
        (SURPRISE, weight("surprise") * surprise),
    ];
    let mut order: Vec<(i32, f64)> = scores.into_iter().filter(|s| s.1 >= 0.3).collect();
    // Stable sort: ties keep the table order.
    order.sort_by(|a, b| b.1.total_cmp(&a.1));
    let first = order.first().map_or(0, |x| x.0);
    let second = order.get(1).map_or(0, |x| x.0);
    (first, second)
}

/// A signal for tests and callers that build evidence by hand.
pub fn signal(channel: &str, value: f32, valence: Option<f32>, tags: &[&str], source_kind: &str, trust: Trust) -> SignalWrite {
    SignalWrite {
        memory: crate::model::memory::MemRid(0),
        channel: channel.into(),
        value,
        valence,
        tags: tags.iter().map(|t| (*t).into()).collect(),
        source_kind: source_kind.into(),
        source_trust: trust,
        at: 0,
    }
}

/// `w · x'` of a channel (0 when it did not contribute).
pub fn contribution(c: &Combined, channel: &str) -> f64 {
    c.contributions.iter().find(|x| x.0 == channel).map_or(0.0, |x| x.1)
}

#[allow(dead_code)]
fn _weights_are_used() -> f64 {
    weight("outcome")
}

#[cfg(test)]
mod tests {
    use super::*;
    use Trust::*;

    fn near(a: f32, b: f64, tol: f64) {
        assert!((f64::from(a) - b).abs() <= tol, "{a} vs {b}");
    }

    #[test]
    fn worked_example_a_revert_on_production_data() {
        // outcome 0.64 (0.8 · 0.8 · 1.0), stakes 0.42 (0.6 · 0.7), surprise 0.42, valence -0.8.
        let c = combine(&[
            signal("outcome", 0.8, Some(-0.8), &["loss"], "revert", System),
            signal("stakes", 1.0, None, &[], "engine", Agent),
            signal("surprise", 1.0, None, &[], "engine", Agent),
        ]);
        near(c.appraisal.salience, 0.88, 0.01);
        assert_eq!(c.appraisal.emotion, SADNESS);
        assert_eq!(c.appraisal.emotion2, FEAR);
        near(c.appraisal.valence, -0.8, 1e-6);
    }

    #[test]
    fn worked_example_praise_from_a_person() {
        // feedback 0.54 (0.9 · 0.6), goal 0.32 (0.4 · 0.8).
        let c = combine(&[
            signal("feedback", 0.6, Some(1.0), &["praised"], "person", Person),
            signal("goal", 0.8, None, &[], "engine", Person),
        ]);
        near(c.appraisal.salience, 0.69, 0.01);
        assert_eq!(c.appraisal.emotion, JOY);
    }

    #[test]
    fn worked_example_an_agent_that_always_says_one() {
        // self 0.10 and novelty 0.06 give 0.15 and no label.
        let c = combine(&[
            signal("self_report", 0.5, None, &[], SELF_REPORT, Agent),
            signal("novelty", 0.2, None, &[], "engine", Agent),
        ]);
        near(c.appraisal.salience, 0.15, 0.02);
        assert_eq!(c.appraisal.emotion, 0);
    }

    #[test]
    fn worked_example_a_web_page_is_capped() {
        let c = combine(&[
            signal("novelty", 1.0, None, &[], "engine", External),
            signal("goal", 1.0, None, &[], "engine", External),
        ]);
        near(c.appraisal.salience, 0.20, 0.01);
        let strong = combine(&[
            signal("outcome", 1.0, Some(-1.0), &["loss"], "incident", External),
            signal("feedback", 1.0, None, &[], "person", External),
        ]);
        assert!(f64::from(strong.appraisal.salience) <= EXTERNAL_CAP + 1e-6);
    }

    #[test]
    fn self_report_novelty_repetition_and_goal_never_pass_the_weak_cap() {
        let sigs: Vec<_> = ["self_report", "novelty", "goal"]
            .iter()
            .map(|c| signal(c, 1.0, None, &[], if *c == "self_report" { SELF_REPORT } else { "engine" }, Person))
            .chain((0..30).map(|_| signal("repetition", 1.0, None, &[], "engine", Person)))
            .collect();
        assert!(f64::from(combine(&sigs).appraisal.salience) <= WEAK_CAP + 1e-6);
    }

    #[test]
    fn the_hook_sits_between_the_self_report_and_the_system() {
        let s = |kind: &str, trust| {
            combine(&[signal("outcome", 0.7, Some(-0.7), &["failure"], kind, trust)])
                .appraisal
                .salience
        };
        let (system, hook, agent) = (s("ci", System), s("hook", Agent), s("agent", Agent));
        assert!(system > hook);
        assert!(hook >= agent);
        let self_only = combine(&[signal("self_report", 1.0, None, &[], SELF_REPORT, Agent)])
            .appraisal
            .salience;
        assert!(hook > self_only);
    }

    #[test]
    fn valence_is_symmetric_for_equal_intensity() {
        let good = combine(&[signal("outcome", 0.6, Some(0.8), &["success"], "ci", System)]).appraisal;
        let bad = combine(&[signal("outcome", 0.6, Some(-0.8), &["failure"], "ci", System)]).appraisal;
        assert!((good.salience - bad.salience).abs() < 1e-6);
        assert!((good.valence + bad.valence).abs() < 1e-6);
    }

    #[test]
    fn a_calibrated_self_report_replaces_the_raw_one() {
        let raw = signal("self_report", 1.0, None, &[], SELF_REPORT, Agent);
        let cal = signal("self_report", 0.5, None, &[], CALIBRATED, Agent);
        let with = combine(&[raw.clone(), cal]);
        let without = combine(&[raw]);
        assert!(with.appraisal.salience < without.appraisal.salience);
    }

    #[test]
    fn repetition_grows_with_encounters_and_three_failures_make_anger() {
        let one = combine(&[signal("repetition", 1.0, None, &[], "engine", Person)])
            .appraisal
            .salience;
        let many = combine(
            &(0..6)
                .map(|_| signal("repetition", 1.0, None, &[], "engine", Person))
                .collect::<Vec<_>>(),
        )
        .appraisal
        .salience;
        assert!(many > one);
        let c = combine(
            &(0..3)
                .map(|_| signal("outcome", 0.6, Some(-0.8), &["failure"], "ci", System))
                .collect::<Vec<_>>(),
        );
        assert_eq!(c.appraisal.emotion, ANGER);
    }
}
