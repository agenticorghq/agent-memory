//! The utility model (recall §11): a discounted Beta-Bernoulli estimate of how often a preference
//! or a lesson helps when it is used. Rules, facts, events and observations are never scored.
//!
//! Each rated use updates `α` and `β` (`γ` discounts older evidence, `κ` weighs a harm above a
//! help); the mean and spread move a memory between `active` and `probation` and, below a lower
//! bound, retire it as `evicted` (soft: `revise restore`). Factor `U` compares the memory's
//! optimistic utility with the prior's, so an unrated memory and a memory at the prior rank the same.

use super::enums::{Kind, RetiredReason, Status, Trust};

/// Discount of older evidence per rated event.
pub const GAMMA: f64 = 0.97;
/// Weight of a harm relative to a help.
pub const KAPPA: f64 = 1.5;
/// The prior at commit.
pub const PRIOR_ALPHA: f64 = 2.0;
pub const PRIOR_BETA: f64 = 1.0;
/// Weight of a full rating and of "shown, not used".
pub const FULL: f64 = 1.0;
pub const SHOWN: f64 = 0.25;
/// `active` → `probation` below this mean (after [`PROBATION_OBS`] ratings); back at or above it.
pub const PROBATION_MU: f64 = 0.45;
pub const PROBATION_OBS: u32 = 2;
/// Helpful events in a row that bring a memory back from probation.
pub const RECOVER_WINS: u32 = 2;
/// Retired (`evicted`) when `μ + EVICT_Z·σ < EVICT_BOUND` after [`EVICT_OBS`] ratings.
pub const EVICT_Z: f64 = 0.8416;
pub const EVICT_BOUND: f64 = 0.40;
pub const EVICT_OBS: u32 = 3;
/// Factor `U`: the optimism weight and the clamp.
pub const U_Z: f64 = 0.8;
pub const U_MIN: f64 = 0.10;
pub const U_MAX: f64 = 1.35;
/// The `store_meta` key holding the agent's total rated events (`N` of factor `U`).
pub const EVENTS_KEY: &str = "utility_events";

/// A memory's utility columns (`u_alpha`, `u_beta`, `u_obs`, `u_probation_wins`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Utility {
    pub alpha: f64,
    pub beta: f64,
    /// Rated events with weight ≥ 0.25.
    pub obs: u32,
    /// Helpful events in a row while on probation.
    pub wins: u32,
}

impl Default for Utility {
    fn default() -> Self {
        Utility {
            alpha: PRIOR_ALPHA,
            beta: PRIOR_BETA,
            obs: 0,
            wins: 0,
        }
    }
}

/// Whether the utility model scores memories of this kind (preferences and lessons only).
pub fn applies(kind: Kind) -> bool {
    matches!(kind, Kind::Lesson | Kind::Preference)
}

fn mean(a: f64, b: f64) -> f64 {
    a / (a + b)
}

fn spread(a: f64, b: f64) -> f64 {
    let s = a + b;
    (a * b / (s * s * (s + 1.0))).sqrt()
}

impl Utility {
    /// The prior's state: nothing rated yet.
    pub fn is_prior(&self) -> bool {
        *self == Utility::default()
    }

    pub fn mu(&self) -> f64 {
        mean(self.alpha, self.beta)
    }

    pub fn sigma(&self) -> f64 {
        spread(self.alpha, self.beta)
    }

    /// One rated event of weight `a` (1.0, or 0.25 when shown and not used); `helped` is `y`.
    pub fn rate(&mut self, a: f64, helped: bool) {
        let y = if helped { 1.0 } else { 0.0 };
        self.alpha = 1.0 + GAMMA * (self.alpha - 1.0) + a * y;
        self.beta = 1.0 + GAMMA * (self.beta - 1.0) + a * (1.0 - y) * KAPPA;
        if a >= SHOWN {
            self.obs += 1;
        }
    }

    /// The status after a rated event, from `status` (`active` or `probation`), counting the
    /// helpful run on probation. Eviction comes first; `admin` memories go to probation at most.
    pub fn next_status(&mut self, status: Status, trust: Trust, helped: bool) -> (Status, Option<RetiredReason>) {
        let mu = self.mu();
        if trust != Trust::Admin && self.obs >= EVICT_OBS && mu + EVICT_Z * self.sigma() < EVICT_BOUND {
            self.wins = 0;
            return (Status::Retired, Some(RetiredReason::Evicted));
        }
        match status {
            Status::Active if self.obs >= PROBATION_OBS && mu < PROBATION_MU => {
                self.wins = 0;
                (Status::Probation, None)
            }
            Status::Probation => {
                self.wins = if helped { self.wins + 1 } else { 0 };
                if self.wins >= RECOVER_WINS && mu >= PROBATION_MU {
                    self.wins = 0;
                    (Status::Active, None)
                } else {
                    (Status::Probation, None)
                }
            }
            s => (s, None),
        }
    }

    /// Factor `U` with `n` rated events across the agent: 1.0 while unrated, else the optimistic
    /// utility relative to the prior's, clamped to [0.10, 1.35].
    pub fn factor(&self, n: u64) -> f64 {
        if self.obs == 0 {
            return 1.0;
        }
        let c = (1.0 + n as f64).ln().sqrt();
        let own = self.mu() + U_Z * self.sigma() * c;
        let prior = mean(PRIOR_ALPHA, PRIOR_BETA) + U_Z * spread(PRIOR_ALPHA, PRIOR_BETA) * c;
        (own / prior).clamp(U_MIN, U_MAX)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 5e-4
    }

    /// Recall §11's worked example: three full-weight harmful events.
    #[test]
    fn worked_example() {
        let mut u = Utility::default();
        assert!(close(u.mu(), 0.6667) && close(u.sigma(), 0.2357));
        let mut status = Status::Active;
        let want = [
            (1.9700, 2.5000, 0.4407, 0.6194, Status::Active),
            (1.9409, 3.9550, 0.3292, 0.4798, Status::Probation),
            (1.9127, 5.3664, 0.2628, 0.3915, Status::Retired),
        ];
        for (a, b, mu, bound, s) in want {
            u.rate(FULL, false);
            status = u.next_status(status, Trust::Agent, false).0;
            assert!(close(u.alpha, a) && close(u.beta, b), "{u:?}");
            assert!(close(u.mu(), mu) && close(u.mu() + EVICT_Z * u.sigma(), bound), "{u:?}");
            assert_eq!(status, s);
        }
    }

    #[test]
    fn admin_memories_go_to_probation_at_most() {
        let mut u = Utility::default();
        let mut status = Status::Active;
        for _ in 0..5 {
            u.rate(FULL, false);
            status = u.next_status(status, Trust::Admin, false).0;
        }
        assert_eq!(status, Status::Probation);
    }

    #[test]
    fn two_helpful_events_in_a_row_bring_a_memory_back() {
        let mut u = Utility::default();
        let mut status = Status::Active;
        for _ in 0..2 {
            u.rate(FULL, false);
            status = u.next_status(status, Trust::Agent, false).0;
        }
        assert_eq!(status, Status::Probation);
        let mut steps = Vec::new();
        for _ in 0..6 {
            u.rate(FULL, true);
            status = u.next_status(status, Trust::Agent, true).0;
            steps.push(status);
            if status == Status::Active {
                break;
            }
        }
        assert_eq!(*steps.last().unwrap(), Status::Active, "{steps:?}");
        assert!(u.mu() >= PROBATION_MU);
    }

    /// U is continuous at the first rating: an unrated memory is 1.0; one helpful rating with
    /// N = 1 gives about 1.07, one harmful about 0.71 (recall §11).
    #[test]
    fn factor_is_continuous_at_the_first_rating() {
        assert_eq!(Utility::default().factor(0), 1.0);
        let mut good = Utility::default();
        good.rate(FULL, true);
        assert!((good.factor(1) - 1.07).abs() < 0.01, "{}", good.factor(1));
        let mut bad = Utility::default();
        bad.rate(FULL, false);
        assert!((bad.factor(1) - 0.71).abs() < 0.01, "{}", bad.factor(1));
    }

    #[test]
    fn only_preferences_and_lessons() {
        assert!(applies(Kind::Lesson) && applies(Kind::Preference));
        assert!(!applies(Kind::Fact) && !applies(Kind::Rule) && !applies(Kind::Event) && !applies(Kind::Observation));
    }
}
