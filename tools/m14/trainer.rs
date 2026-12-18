//! Run with rustc --edition 2021 -O tools/m14/trainer.rs -o /tmp/m14-trainer.

mod generate;
#[path = "../../crates/agent-memory-core/src/read/recall/decision/learned.rs"]
mod learned;

use generate::Pair;
use learned::{features, FEATURES};
use std::{collections::BTreeMap, hint::black_box, time::Instant};

const QUANTIZATION: f64 = 16.0;
const PASSES: usize = 2_000;

#[derive(Default)]
struct Counts {
    tp: usize,
    fp: usize,
    tn: usize,
    fn_: usize,
}

impl Counts {
    fn add(&mut self, actual: bool, expected: bool) {
        match (actual, expected) {
            (true, true) => self.tp += 1,
            (true, false) => self.fp += 1,
            (false, false) => self.tn += 1,
            (false, true) => self.fn_ += 1,
        }
    }

    fn rates(&self) -> String {
        let precision = proportion(self.tp, self.tp + self.fp);
        let recall = proportion(self.tp, self.tp + self.fn_);
        format!(
            "TP={} FP={} TN={} FN={} precision={precision} recall={recall}",
            self.tp, self.fp, self.tn, self.fn_
        )
    }
}

fn proportion(count: usize, total: usize) -> String {
    if total == 0 {
        "—".to_string()
    } else {
        format!("{:.2}%", 100.0 * count as f64 / total as f64)
    }
}

fn float_score(weights: &[f64; FEATURES], row: &[i8; FEATURES]) -> f64 {
    weights.iter().zip(row).map(|(weight, input)| weight * f64::from(*input)).sum()
}

fn fit(pairs: &[Pair]) -> [f64; FEATURES] {
    let rows: Vec<_> = pairs
        .iter()
        .filter_map(|pair| features(&pair.query, &pair.observation).map(|row| (pair.supported, row)))
        .collect();
    let positives = rows.iter().filter(|(supported, _)| *supported).count();
    let negatives = rows.len() - positives;
    assert!(positives > 0 && negatives > 0);
    let mut weights = [0.0; FEATURES];
    // Class-balanced full-batch logistic regression with L2 regularization.
    for _ in 0..PASSES {
        let mut gradient = [0.0; FEATURES];
        for (supported, row) in &rows {
            let probability = 1.0 / (1.0 + (-float_score(&weights, row)).exp());
            let count = if *supported { positives } else { negatives };
            let residual = (probability - f64::from(*supported)) / (2.0 * count as f64);
            for (derivative, input) in gradient.iter_mut().zip(row) {
                *derivative += residual * f64::from(*input);
            }
        }
        for (weight, derivative) in weights.iter_mut().zip(gradient) {
            *weight -= 0.3 * (derivative + 0.002 * *weight);
        }
    }
    // Reserve half a logit above the strongest unsupported training
    // example. Choose the decision threshold on training data only.
    let max_negative = rows
        .iter()
        .filter(|(supported, _)| !supported)
        .map(|(_, row)| float_score(&weights, row))
        .fold(f64::NEG_INFINITY, f64::max);
    weights[0] -= max_negative + 0.5;
    weights
}

fn fixed_rule(row: [i8; FEATURES]) -> bool {
    row[learned::DERIVED] == 0 && learned::symbolic_features(row)
}

const METHODS: [&str; 4] = ["fixed", "fixed+derivation", "float", "int8"];

fn replay(row: [i8; FEATURES], weights: &[i8; FEATURES]) -> bool {
    row.iter()
        .zip(weights)
        .map(|(input, weight)| i32::from(*input) * i32::from(*weight))
        .sum::<i32>()
        >= 0
}

fn decisions_different_from_derivation(weights: &[i8; FEATURES]) -> usize {
    (0..(1 << (FEATURES - 1)))
        .filter(|bits| {
            let mut row = [1; FEATURES];
            for (index, input) in row[1..].iter_mut().enumerate() {
                *input = ((bits >> index) & 1) as i8;
            }
            replay(row, weights) != learned::symbolic_features(row)
        })
        .count()
}

fn run_evaluation(name: &str, pairs: &[Pair], weights: &[f64; FEATURES], quantized: &[i8; FEATURES]) {
    let mut overall: [Counts; METHODS.len()] = Default::default();
    let mut groups = BTreeMap::<_, [Counts; METHODS.len()]>::new();
    let mut quantization_changes = 0;
    for pair in pairs {
        let row = features(&pair.query, &pair.observation);
        let hard_rule = row.is_some_and(fixed_rule);
        let morphology_rule = learned::symbolic(&pair.query, &pair.observation);
        let float = row.is_some_and(|row| float_score(weights, &row) >= 0.0);
        let stored = learned::supports(&pair.query, &pair.observation);
        let replayed = row.is_some_and(|row| replay(row, quantized));
        assert_eq!(stored, replayed, "embedded verifier and quantized replay differ");
        quantization_changes += usize::from(float != stored);
        let punctuated = format!("{}?", pair.query.trim_end_matches(['?', '.']));
        let plain = pair.query.trim_end_matches(['?', '.']);
        assert_eq!(
            learned::supports(&punctuated, &pair.observation),
            learned::supports(plain, &pair.observation)
        );
        let counts = groups.entry(pair.group).or_default();
        for (index, actual) in [hard_rule, morphology_rule, float, stored].into_iter().enumerate() {
            overall[index].add(actual, pair.supported);
            counts[index].add(actual, pair.supported);
        }
    }
    println!("{name} ({} pairs), float/int8 decision changes={quantization_changes}", pairs.len());
    for (index, method) in METHODS.into_iter().enumerate() {
        println!("  {method:16} {}", overall[index].rates());
    }
    for (group, methods) in groups {
        println!("  {group}");
        for (index, method) in METHODS.into_iter().enumerate() {
            println!("    {method:16} {}", methods[index].rates());
        }
    }
}

type Evaluator<'a> = &'a dyn Fn(&str, &str) -> bool;

fn timing(pairs: &[Pair], weights: &[f64; FEATURES]) {
    let count = 100 * pairs.len();
    let methods: [(&str, Evaluator<'_>); METHODS.len()] = [
        ("fixed", &|q, s| features(q, s).is_some_and(fixed_rule)),
        ("fixed+derivation", &learned::symbolic),
        ("float", &|q, s| features(q, s).is_some_and(|row| float_score(weights, &row) >= 0.0)),
        ("int8", &learned::supports),
    ];
    for (method, supports) in methods {
        let start = Instant::now();
        let mut accepted = 0;
        for _ in 0..100 {
            for pair in pairs {
                accepted += usize::from(black_box(supports(black_box(&pair.query), black_box(&pair.observation))));
            }
        }
        println!(
            "{method:16} mean {:.3} us/pair over {count} calls ({accepted} accepted)",
            start.elapsed().as_secs_f64() * 1_000_000.0 / count as f64
        );
    }
}

fn main() {
    let training = generate::pairs(false);
    let float = fit(&training);
    let quantized = float.map(|weight| (weight * QUANTIZATION).round().clamp(-128.0, 127.0) as i8);
    if std::env::args().nth(1).as_deref() == Some("--emit") {
        println!("// Generated by rustc --edition 2021 -O tools/m14/trainer.rs, then trainer --emit.\npub(super) const WEIGHTS: [i8; super::FEATURES] = {quantized:?};");
        return;
    }
    println!("Float weights: {float:.6?}");
    println!("Signed int8 weights ({FEATURES} bytes, including intercept): {quantized:?}");
    println!(
        "Int8 vs fixed+derivation: {} differences over {} binary feature vectors",
        decisions_different_from_derivation(&quantized),
        1 << (FEATURES - 1)
    );
    run_evaluation("Training replay", &training, &float, &quantized);
    if std::env::args().nth(1).as_deref() == Some("--train-only") {
        return;
    }
    let holdout = generate::pairs(true);
    run_evaluation("Disjoint holdout", &holdout, &float, &quantized);
    run_evaluation("Out-of-grammar challenge", &generate::challenge(), &float, &quantized);
    timing(&holdout, &float);
}
