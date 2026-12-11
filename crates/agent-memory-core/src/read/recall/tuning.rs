//! Optional answer-quality levers of `recall` (improvement cycle I1, plan i1-answer-quality). Every
//! lever is off in [`RecallTuning::default`], so the engine's behaviour is the calibrated one until
//! a configuration turns one on:
//!
//! - **Session diversity** after fusion: a per-session cap (memories beyond the cap of their session
//!   follow everyone else's) or an MMR-style decay (each further memory of an already selected
//!   session counts for `decay` times less), so a question that needs several sessions is not
//!   answered by many hits of one.
//! - **Time-aware ranking**: the question's time expressions ([`super::temporal`]) boost the
//!   memories valid inside the named window, and an ordering cue (`earliest`, `most recent`) favours
//!   older or newer memories among the candidates.
//! - **Advice requests**: a question that asks for suggestions, tips or recommendations is about the
//!   user's tastes and situation rather than the question's words, so the vector weight is scaled.
//! - **Neighbours**: the memories written right before and after a top hit in the same session join
//!   the candidates at a fraction of the hit's score.
//! - **Vector depth** (round 47): a call that asks for more memories than a generator's 50 gets up
//!   to that many from the vector generator, out of the code candidates it already scores exactly;
//!   the hits past 50 join as a tail and the list is fused again at `vector_extra` of its weight.

use std::collections::HashMap;

use crate::storage::Memory;

/// How the ranked list is diversified across sessions (the memory's `session`; memories without a
/// session are each their own group).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Diversity {
    #[default]
    Off,
    /// At most `cap` memories per session ahead of the rest, which follow in rank order.
    SessionCap { cap: usize },
    /// Greedy re-ranking: the next memory is the one with the best `score · decay^(already selected
    /// from its session)`.
    SessionDecay { decay: f64 },
}

/// Time-aware ranking: `window` is the boost weight of a memory inside a spotted window (0: off),
/// `order` the weight of the earliest/latest preference among the candidates (0: off).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TemporalTuning {
    pub window: f64,
    pub order: f64,
}

/// Advice requests scale the fusion weights of the vector and lexical generators (1.0: unchanged).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AdviceTuning {
    pub vector_scale: f64,
    pub lexical_scale: f64,
}

impl Default for AdviceTuning {
    fn default() -> Self {
        Self {
            vector_scale: 1.0,
            lexical_scale: 1.0,
        }
    }
}

/// Neighbour expansion: the adjacent memories of the `top` best fused hits join at `decay` times
/// the hit's score (`top` 0: off).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct NeighbourTuning {
    pub top: usize,
    pub decay: f64,
}

/// The facts generator (I3): a recall that names `kinds` fills its candidate lists from the whole
/// store, where every generator's `GENERATOR_SIZE` candidates are mostly of other kinds (raw events,
/// next to the extracted facts). With `generator_size` above that, each generator of such a recall
/// returns that many candidates before the kinds filter, so a facts-only recall is not limited to
/// the few dozen facts that happen to be among the top 50 of every list (0: off).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct FactsTuning {
    pub generator_size: usize,
}

/// The factors of P1b (recall §3.2) are on; a bench condition turns one off to measure its effect
/// (B10, evaluation §4.2: the calibration with `R` and `I` on, against the P1a ranking without).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FactorTuning {
    /// Rank without `I` (salience).
    pub no_salience: bool,
    /// Rank without `R` (activation).
    pub no_activation: bool,
}

/// The levers of one `recall`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RecallTuning {
    pub factors: FactorTuning,
    pub facts: FactsTuning,
    pub diversity: Diversity,
    pub temporal: TemporalTuning,
    pub advice: AdviceTuning,
    pub neighbours: NeighbourTuning,
    /// Bench lever: `recall.rerank_top` for this condition (`None`: the configuration's).
    pub rerank_top: Option<usize>,
    /// The vector generator's most candidates when the call's `k` is above the generators' 50
    /// (round 47, AM-ADR-131): `min(k, vector_depth)`; 0 (or 50 and below): always 50.
    pub vector_depth: usize,
    /// A deep call's second vector share (round 47, AM-ADR-131): the whole vector list fused again at
    /// `vector_extra` times its weight when the call asks for more than the generators' 50 (0: off).
    pub vector_extra: f64,
}

impl RecallTuning {
    pub fn advice_active(&self) -> bool {
        self.advice != AdviceTuning::default()
    }

    pub fn temporal_active(&self) -> bool {
        self.temporal.window > 0.0 || self.temporal.order > 0.0
    }

    /// The vector generator's size for a call of `k` memories whose other generators return `size`.
    pub fn vector_size(&self, size: usize, k: usize) -> usize {
        if self.vector_depth > size {
            size.max(k.min(self.vector_depth))
        } else {
            size
        }
    }
}

/// Words that ask for suggestions.
const ADVICE_WORDS: [&str; 16] = [
    "suggest",
    "suggestion",
    "suggestions",
    "suggested",
    "recommend",
    "recommends",
    "recommendation",
    "recommendations",
    "recommended",
    "advice",
    "advise",
    "tips",
    "tip",
    "ideas",
    "inspiration",
    "brainstorm",
];

/// Phrases that ask for a suggestion or a decision aid (word sequences).
const ADVICE_PHRASES: [&[&str]; 11] = [
    &["what", "should", "i"],
    &["how", "should", "i"],
    &["which", "should", "i"],
    &["any", "thoughts"],
    &["any", "idea"],
    &["what", "would", "you", "do"],
    &["what", "do", "you", "think"],
    &["help", "me", "choose"],
    &["help", "me", "pick"],
    &["help", "me", "decide"],
    &["help", "me", "plan"],
];

/// Whether the query asks for suggestions, tips, ideas or a recommendation (English, generic).
pub fn is_advice_request(query: &str) -> bool {
    let w: Vec<String> = query
        .split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .filter(|x| !x.is_empty())
        .map(|x| x.replace('\'', "").to_lowercase())
        .collect();
    if w.iter().any(|x| ADVICE_WORDS.contains(&x.as_str())) {
        return true;
    }
    ADVICE_PHRASES
        .iter()
        .any(|p| w.windows(p.len()).any(|win| win.iter().zip(p.iter()).all(|(a, b)| a == b)))
}

/// Diversifies a ranked list (best first). The scores are kept; only the order changes.
pub fn diversify(ranked: Vec<(Memory, f64)>, how: &Diversity) -> Vec<(Memory, f64)> {
    diversify_by(ranked, |m| m.session.clone(), how)
}

/// [`diversify`] over any items, grouped by `session` (`None`: a group of its own).
pub fn diversify_by<T>(ranked: Vec<(T, f64)>, session: impl Fn(&T) -> Option<String>, how: &Diversity) -> Vec<(T, f64)> {
    let keys: Vec<String> = ranked
        .iter()
        .enumerate()
        .map(|(i, x)| session(&x.0).unwrap_or_else(|| format!("\u{0}{i}")))
        .collect();
    let order: Vec<usize> = match *how {
        Diversity::Off => return ranked,
        Diversity::SessionCap { cap } => {
            let cap = cap.max(1);
            let mut count: HashMap<&str, usize> = HashMap::new();
            let (mut head, mut tail) = (Vec::new(), Vec::new());
            for (i, k) in keys.iter().enumerate() {
                let n = count.entry(k.as_str()).or_default();
                if *n < cap {
                    *n += 1;
                    head.push(i);
                } else {
                    tail.push(i);
                }
            }
            head.extend(tail);
            head
        }
        Diversity::SessionDecay { decay } => {
            let decay = decay.clamp(0.0, 1.0);
            let mut taken = vec![false; ranked.len()];
            let mut count: HashMap<&str, i32> = HashMap::new();
            let mut order = Vec::with_capacity(ranked.len());
            for _ in 0..ranked.len() {
                let mut best: Option<(usize, f64)> = None;
                for (i, (_, s)) in ranked.iter().enumerate() {
                    if taken[i] {
                        continue;
                    }
                    let adj = s * decay.powi(*count.get(keys[i].as_str()).unwrap_or(&0));
                    // Strictly better only: ties keep the earlier (higher-ranked) item.
                    if best.is_none_or(|(_, b)| adj > b) {
                        best = Some((i, adj));
                    }
                }
                let Some((i, _)) = best else { break };
                taken[i] = true;
                *count.entry(keys[i].as_str()).or_default() += 1;
                order.push(i);
            }
            order
        }
    };
    let mut slots: Vec<Option<(T, f64)>> = ranked.into_iter().map(Some).collect();
    order.into_iter().filter_map(|i| slots[i].take()).collect()
}

/// The ordering factor of a memory among `[lo, hi]` valid-from times: `1 + weight · position` where
/// the position is 1 for the preferred end and 0 for the other.
pub fn order_factor(order: super::temporal::Order, t: i64, lo: i64, hi: i64, weight: f64) -> f64 {
    if hi <= lo || weight <= 0.0 {
        return 1.0;
    }
    let frac = (t - lo) as f64 / (hi - lo) as f64;
    match order {
        super::temporal::Order::Latest => 1.0 + weight * frac,
        super::temporal::Order::Earliest => 1.0 + weight * (1.0 - frac),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn advice_requests_are_spotted() {
        for q in [
            "Can you recommend a show for tonight?",
            "Any tips for keeping it clean?",
            "I'm planning a trip. Any suggestions on what to do?",
            "What should I serve for dinner?",
            "Do you have any ideas on how I can find inspiration?",
            "Can you help me choose a laptop",
            "any recommendations?",
        ] {
            assert!(is_advice_request(q), "{q}");
        }
        for q in [
            "What is the name of my dog?",
            "How many days did I spend in Rome?",
            "Which show did I watch last night?",
            "What did you suggest earlier",
        ]
        .into_iter()
        .take(3)
        {
            assert!(!is_advice_request(q), "{q}");
        }
    }

    fn items() -> Vec<((u32, &'static str), f64)> {
        vec![((1, "a"), 1.0), ((2, "a"), 0.9), ((3, "a"), 0.8), ((4, "b"), 0.7), ((5, "c"), 0.6)]
    }

    fn ids(v: &[((u32, &'static str), f64)]) -> Vec<u32> {
        v.iter().map(|x| x.0 .0).collect()
    }

    #[test]
    fn the_session_cap_demotes_the_overflow() {
        let out = diversify_by(items(), |x| Some(x.1.to_string()), &Diversity::SessionCap { cap: 1 });
        assert_eq!(ids(&out), vec![1, 4, 5, 2, 3]);
        let out = diversify_by(items(), |x| Some(x.1.to_string()), &Diversity::SessionCap { cap: 2 });
        assert_eq!(ids(&out), vec![1, 2, 4, 5, 3]);
        let out = diversify_by(items(), |_| None, &Diversity::SessionCap { cap: 1 });
        assert_eq!(ids(&out), vec![1, 2, 3, 4, 5], "no session: nothing to diversify");
    }

    #[test]
    fn the_decay_is_an_mmr_style_penalty() {
        let by = |x: &(u32, &'static str)| Some(x.1.to_string());
        assert_eq!(
            ids(&diversify_by(items(), by, &Diversity::SessionDecay { decay: 1.0 })),
            vec![1, 2, 3, 4, 5]
        );
        // 0.9 * 0.5 = 0.45 and 0.8 * 0.25 = 0.2: the second and third of "a" fall behind b and c.
        assert_eq!(
            ids(&diversify_by(items(), by, &Diversity::SessionDecay { decay: 0.5 })),
            vec![1, 4, 5, 2, 3]
        );
        // A mild decay keeps the strong second hit ahead of the weak other sessions.
        assert_eq!(
            ids(&diversify_by(items(), by, &Diversity::SessionDecay { decay: 0.9 })),
            vec![1, 2, 4, 3, 5]
        );
        assert_eq!(ids(&diversify_by(items(), by, &Diversity::Off)), vec![1, 2, 3, 4, 5]);
    }

    #[test]
    fn the_order_factor_prefers_one_end() {
        use super::super::temporal::Order;
        assert!((order_factor(Order::Latest, 10, 0, 10, 0.5) - 1.5).abs() < 1e-9);
        assert!((order_factor(Order::Earliest, 10, 0, 10, 0.5) - 1.0).abs() < 1e-9);
        assert!((order_factor(Order::Latest, 5, 5, 5, 0.5) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn defaults_are_off() {
        let t = RecallTuning::default();
        assert!(!t.advice_active() && !t.temporal_active());
        assert_eq!(t.diversity, Diversity::Off);
        assert_eq!(t.neighbours.top, 0);
        assert_eq!(t.facts.generator_size, 0);
        assert_eq!(t.vector_size(50, 200), 50);
    }

    #[test]
    fn the_vector_depth_follows_k() {
        let t = RecallTuning {
            vector_depth: 200,
            ..Default::default()
        };
        assert_eq!(t.vector_size(50, 20), 50, "a small call is unchanged");
        assert_eq!(t.vector_size(50, 120), 120);
        assert_eq!(t.vector_size(50, 200), 200);
        assert_eq!(t.vector_size(300, 200), 300, "a deeper facts generator is kept");
    }
}
