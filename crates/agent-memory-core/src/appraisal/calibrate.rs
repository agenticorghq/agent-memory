//! Calibrating self-report (model §4.3): per agent and dimension, Welford statistics and the
//! z-score squashed to `x_self`; the prior (mean 0.5, sd 0.25) is blended out over 20 reports.

use crate::storage::{Millis, SelfReportStat};

pub const PRIOR_MEAN: f64 = 0.5;
pub const PRIOR_SD: f64 = 0.25;
/// Reports until the statistics are fully weighted.
pub const FULL_AT: u64 = 20;
/// The floor of the standard deviation in the z-score.
pub const SD_FLOOR: f64 = 0.1;

/// `x_self = 1 / (1 + e^{-z})`, `z = (raw − mean) / max(sd, 0.1)`, against the statistics blended
/// linearly from the prior (a missing row is the prior).
pub fn x_self(raw: f64, stat: Option<&SelfReportStat>) -> f64 {
    let (n, mean, sd) = match stat {
        Some(s) if s.n > 0 => {
            let sd = if s.n >= 2 {
                (s.m2 / (s.n - 1) as f64).max(0.0).sqrt()
            } else {
                PRIOR_SD
            };
            (s.n, s.mean, sd)
        }
        _ => (0, PRIOR_MEAN, PRIOR_SD),
    };
    let lambda = (n.min(FULL_AT) as f64) / FULL_AT as f64;
    let mean = lambda * mean + (1.0 - lambda) * PRIOR_MEAN;
    let sd = lambda * sd + (1.0 - lambda) * PRIOR_SD;
    let z = (raw - mean) / sd.max(SD_FLOOR);
    1.0 / (1.0 + (-z).exp())
}

/// One Welford step: the statistics with `raw` added.
pub fn update(stat: Option<&SelfReportStat>, raw: f64, now: Millis) -> SelfReportStat {
    let (n, mean, m2) = stat.map_or((0, 0.0, 0.0), |s| (s.n, s.mean, s.m2));
    let n1 = n + 1;
    let delta = raw - mean;
    let mean1 = mean + delta / n1 as f64;
    SelfReportStat {
        n: n1,
        mean: mean1,
        m2: m2 + delta * (raw - mean1),
        updated_at: now,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typical_report_is_one_half_and_a_new_agent_uses_the_prior() {
        assert!((x_self(0.5, None) - 0.5).abs() < 1e-9);
        assert!(x_self(1.0, None) > 0.85);
        assert!(x_self(0.0, None) < 0.15);
    }

    #[test]
    fn an_agent_that_always_says_one_contributes_about_one_half() {
        let mut s: Option<SelfReportStat> = None;
        for _ in 0..60 {
            s = Some(update(s.as_ref(), 1.0, 0));
        }
        let x = x_self(1.0, s.as_ref());
        assert!((x - 0.5).abs() < 0.01, "{x}");
        // A report that stands out from the habit moves it.
        assert!(x_self(0.2, s.as_ref()) < 0.01);
    }

    #[test]
    fn welford_matches_the_two_pass_variance() {
        let xs = [0.2, 0.9, 0.4, 0.6, 0.5];
        let mut s: Option<SelfReportStat> = None;
        for x in xs {
            s = Some(update(s.as_ref(), x, 0));
        }
        let s = s.unwrap();
        let mean = xs.iter().sum::<f64>() / 5.0;
        let m2: f64 = xs.iter().map(|x| (x - mean).powi(2)).sum();
        assert!((s.mean - mean).abs() < 1e-12 && (s.m2 - m2).abs() < 1e-12);
    }
}
