//! Base-level activation and tiers (model §6): ACT-R's `B(t) = ln Σ w_j Δ_j^{-d}` over use events,
//! the last eight exactly and older ones folded with Petrov's (2006) hybrid approximation, so a
//! memory's storage is constant. Pure functions: the decay sweep, the read side effects and recall's
//! factor `R` call them; nothing here touches a store.

use crate::model::enums::Tier;
use crate::model::memory::Millis;

pub const HOUR_MS: i64 = 3_600_000;
pub const DAY_MS: i64 = 24 * HOUR_MS;
/// Events kept exactly; older ones are folded into a weighted count and the first time.
pub const MAX_EXACT: usize = 8;
/// `warm` at or above this activation, `cold` below it (model §6.2).
pub const COLD_AT: f64 = -2.3;
/// A memory created or used within this window is `hot`.
pub const HOT_WINDOW_MS: i64 = 72 * HOUR_MS;
/// The activation of a memory with no use at all.
pub const NEVER: f64 = -10.0;
/// How far ahead the cold crossing is searched.
const HORIZON_MS: i64 = 400 * 365 * DAY_MS;

/// What kind of encounter a use event is (model §6.1): its weight `w`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Use {
    /// The memory's creation.
    Creation,
    /// A deduplicated support from another trajectory.
    Reencounter,
    /// `feedback` helpful, `reflect --helped`, `trajectory resolve --used`.
    Used,
    /// `get`: a deliberate access.
    Opened,
    /// Returned by recall and not used: it does not strengthen (no rich-get-richer).
    Shown,
    /// Replay links and generalizes, it does not inflate activation.
    Replay,
}

impl Use {
    /// The word of the `used` event's `use` key.
    pub fn word(self) -> &'static str {
        match self {
            Use::Creation => "creation",
            Use::Reencounter => "reencounter",
            Use::Used => "used",
            Use::Opened => "opened",
            Use::Shown => "shown",
            Use::Replay => "replay",
        }
    }

    pub fn weight(self) -> f32 {
        match self {
            Use::Creation | Use::Reencounter | Use::Used => 1.0,
            Use::Opened => 0.5,
            Use::Shown | Use::Replay => 0.0,
        }
    }
}

/// The activation columns of one memory (`act_events`, `act_old_n`, `act_old_first`, `decay`,
/// `tier_check_at`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Activation {
    /// The last [`MAX_EXACT`] use events, oldest first: `(time, weight)`.
    pub events: Vec<(Millis, f32)>,
    /// The folded older events: their total weight, and the time of the first of them.
    pub old_n: f64,
    pub old_first: Option<Millis>,
    /// `d = 0.5 · (1 − 0.6 · S)` at the last write.
    pub decay: f32,
    /// When the activation next crosses a tier threshold (`None`: only a use changes the tier).
    pub tier_check_at: Option<Millis>,
}

/// `d = 0.5 · (1 − 0.6 · S)`: salience 0 decays at 0.5, salience 1 at 0.2.
pub fn decay_for(salience: f32) -> f64 {
    0.5 * (1.0 - 0.6 * f64::from(salience.clamp(0.0, 1.0)))
}

fn days(ms: i64) -> f64 {
    ms.max(HOUR_MS) as f64 / DAY_MS as f64
}

impl Activation {
    /// Adds a use event (events of weight 0 are not kept); the ninth exact event folds the oldest.
    pub fn record(&mut self, at: Millis, kind: Use) {
        let w = kind.weight();
        if w <= 0.0 {
            return;
        }
        let i = self.events.partition_point(|e| e.0 <= at);
        self.events.insert(i, (at, w));
        while self.events.len() > MAX_EXACT {
            let (t, w) = self.events.remove(0);
            self.old_n += f64::from(w);
            self.old_first = Some(self.old_first.map_or(t, |f| f.min(t)));
        }
    }

    /// The time of the latest use, if any.
    pub fn last_use(&self) -> Option<Millis> {
        self.events.last().map(|e| e.0)
    }

    /// `B(now)` with decay `d`: [`NEVER`] without any use.
    pub fn base_level(&self, now: Millis, d: f64) -> f64 {
        let mut sum: f64 = self.events.iter().map(|(t, w)| f64::from(*w) * days(now - t).powf(-d)).sum();
        if let (true, Some(first)) = (self.old_n > 0.0, self.old_first) {
            // Petrov: the folded events are spread evenly between the first one (age `l`) and the
            // oldest exact one (age `k`); their sum is the integral of Δ^{-d} over that span.
            let l = days(now - first);
            let k = self.events.first().map_or(l, |e| days(now - e.0)).min(l);
            let span = l - k;
            sum += if span < 1e-9 {
                self.old_n * l.powf(-d)
            } else {
                self.old_n * (l.powf(1.0 - d) - k.powf(1.0 - d)) / ((1.0 - d) * span)
            };
        }
        if sum <= 0.0 {
            NEVER
        } else {
            sum.ln().max(NEVER)
        }
    }

    /// The tier at `now` (model §6.2): `hot` when used within 72 hours, else `warm` at
    /// `B ≥ −2.3`, else `cold`; a pinned memory is never cold.
    pub fn tier_at(&self, now: Millis, salience: f32, pinned: bool) -> Tier {
        if self.last_use().is_some_and(|t| now - t < HOT_WINDOW_MS) {
            return Tier::Hot;
        }
        if pinned || self.base_level(now, decay_for(salience)) >= COLD_AT {
            Tier::Warm
        } else {
            Tier::Cold
        }
    }

    /// When the tier next changes without a new use: the end of the hot window, or the moment a
    /// warm memory's activation falls below the threshold; `None` for a cold or pinned memory.
    pub fn next_check(&self, now: Millis, salience: f32, pinned: bool) -> Option<Millis> {
        if let Some(t) = self.last_use() {
            if now - t < HOT_WINDOW_MS {
                return Some(t + HOT_WINDOW_MS);
            }
        }
        if pinned {
            return None;
        }
        let d = decay_for(salience);
        if self.base_level(now, d) < COLD_AT {
            return None;
        }
        // `B` falls as time passes: the first millisecond below the threshold, by bisection.
        let (mut lo, mut hi) = (now, now.saturating_add(HORIZON_MS));
        if self.base_level(hi, d) >= COLD_AT {
            return None;
        }
        while hi - lo > 1 {
            let mid = lo + (hi - lo) / 2;
            if self.base_level(mid, d) < COLD_AT {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        Some(hi)
    }

    /// The `act_events` blob: 12 bytes per event, `i64` then `f32`, little-endian.
    pub fn encode_events(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(self.events.len() * 12);
        for (t, w) in &self.events {
            b.extend_from_slice(&t.to_le_bytes());
            b.extend_from_slice(&w.to_le_bytes());
        }
        b
    }

    pub fn decode_events(b: &[u8]) -> Vec<(Millis, f32)> {
        b.as_chunks::<12>()
            .0
            .iter()
            .map(|c| {
                let mut t = [0u8; 8];
                t.copy_from_slice(&c[..8]);
                let mut w = [0u8; 4];
                w.copy_from_slice(&c[8..]);
                (i64::from_le_bytes(t), f32::from_le_bytes(w))
            })
            .collect()
    }
}

/// `R = 0.75 + 0.5 · σ(B + 1.0)` (recall §3.2): 0.75 to 1.25.
pub fn r_factor(b: f64) -> f64 {
    0.75 + 0.5 / (1.0 + (-(b + 1.0)).exp())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cold_after_days(salience: f32) -> f64 {
        let mut a = Activation::default();
        a.record(0, Use::Creation);
        let at = a.next_check(HOT_WINDOW_MS, salience, false).expect("a warm memory goes cold");
        at as f64 / DAY_MS as f64
    }

    #[test]
    fn a_memory_used_once_goes_cold_when_the_table_of_model_6_2_says() {
        let near = |got: f64, want: f64| assert!((got - want).abs() / want < 0.05, "{got} vs {want}");
        near(cold_after_days(0.0), 100.0);
        near(cold_after_days(0.3), 275.0);
        near(cold_after_days(0.5), 2.0 * 365.0);
        // Salience 1.0 is "effectively never": beyond a century; 0.8 is about 19 years.
        let mut a = Activation::default();
        a.record(0, Use::Creation);
        let years = a.next_check(HOT_WINDOW_MS, 0.8, false).unwrap() as f64 / DAY_MS as f64 / 365.0;
        near(years, 19.0);
    }

    #[test]
    fn the_hot_window_is_72_hours_from_the_last_use() {
        let mut a = Activation::default();
        a.record(0, Use::Creation);
        assert_eq!(a.tier_at(71 * HOUR_MS, 0.0, false), Tier::Hot);
        assert_eq!(a.tier_at(73 * HOUR_MS, 0.0, false), Tier::Warm);
        assert_eq!(a.next_check(HOUR_MS, 0.0, false), Some(HOT_WINDOW_MS));
        a.record(10 * DAY_MS, Use::Used);
        assert_eq!(a.tier_at(10 * DAY_MS + HOUR_MS, 0.0, false), Tier::Hot);
    }

    #[test]
    fn shown_and_replay_never_strengthen() {
        let mut a = Activation::default();
        a.record(0, Use::Creation);
        let before = a.clone();
        a.record(DAY_MS, Use::Shown);
        a.record(DAY_MS, Use::Replay);
        assert_eq!(a, before);
        a.record(DAY_MS, Use::Opened);
        assert_eq!(a.events.len(), 2);
        assert!(a.events[1].1 < 1.0);
    }

    #[test]
    fn use_every_month_keeps_a_memory_warm_and_a_pin_is_never_cold() {
        let mut a = Activation::default();
        a.record(0, Use::Creation);
        for m in 1..=24 {
            a.record(m * 30 * DAY_MS, Use::Used);
        }
        assert_eq!(a.events.len(), MAX_EXACT);
        assert!(a.old_n > 0.0);
        assert_eq!(a.tier_at(24 * 30 * DAY_MS + 40 * DAY_MS, 0.0, false), Tier::Warm);
        let mut single = Activation::default();
        single.record(0, Use::Creation);
        assert_eq!(single.tier_at(500 * DAY_MS, 0.0, false), Tier::Cold);
        assert_eq!(single.tier_at(500 * DAY_MS, 0.0, true), Tier::Warm);
        assert_eq!(single.next_check(500 * DAY_MS, 0.0, true), None);
    }

    #[test]
    fn the_fold_is_close_to_the_exact_sum_and_the_blob_round_trips() {
        let events: Vec<i64> = (0..40).map(|i| i * 20 * DAY_MS).collect();
        let mut a = Activation::default();
        for t in &events {
            a.record(*t, Use::Used);
        }
        let now = 900 * DAY_MS;
        let d = 0.35;
        let exact = events.iter().map(|t| days(now - t).powf(-d)).sum::<f64>().ln();
        let folded = a.base_level(now, d);
        assert!((exact - folded).abs() < 0.1, "{exact} vs {folded}");
        assert_eq!(Activation::decode_events(&a.encode_events()), a.events);
        assert!(r_factor(-10.0) < 0.76 && r_factor(5.0) > 1.24 && (r_factor(-1.0) - 1.0).abs() < 1e-9);
    }
}
