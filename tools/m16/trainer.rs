//! Offline passage-ranker fitting and evaluation. Read grouped pairs from prepare.py.

#[allow(dead_code)]
#[path = "../../crates/agent-memory-core/src/read/recall/decision/relevance.rs"]
mod relevance;

#[path = "../../crates/agent-memory-core/src/read/recall/decision/relevance/weights.rs"]
mod weights;

use std::io::{self, BufRead};
use std::ops::Range;
use std::path::Path;
use std::time::Instant;

use relevance::{features, probability, score, Features, EXACT_COVERAGE, FEATURES, STEM_COVERAGE};

const PARAMETERS: usize = FEATURES + 1;
const EPOCHS: usize = 180;
const PENALTY: f64 = 0.0007;

#[derive(Default)]
struct Dataset {
    articles: usize,
    groups: Vec<Group>,
    pairs: Vec<Pair>,
}

struct Group {
    answerable: bool,
    rows: Range<usize>,
}

struct Pair {
    positive: bool,
    row: Features,
}

fn read() -> [Dataset; 3] {
    let mut datasets = std::array::from_fn::<_, 3, _>(|_| Dataset::default());
    let mut query = String::new();
    let mut partition = None;
    for line in io::stdin().lock().lines() {
        let line = line.expect("pair stream");
        let (tag, text) = line.split_once('\t').expect("tab-delimited record");
        if tag == "A" {
            let index = split_index(text);
            datasets[index].articles += 1;
            partition = Some(index);
        } else if tag == "Q" {
            let (split, rest) = text.split_once('\t').expect("partition");
            let (label, text) = rest.split_once('\t').expect("answerable flag");
            let index = split_index(split);
            assert_eq!(partition, Some(index), "preceding article");
            let dataset = &mut datasets[index];
            let end = dataset.pairs.len();
            dataset.groups.push(Group {
                answerable: label_value(label),
                rows: end..end,
            });
            query.clear();
            query.push_str(text);
        } else {
            let dataset = &mut datasets[partition.expect("preceding group")];
            let group = dataset.groups.last_mut().expect("group");
            let positive = label_value(tag);
            assert!(!positive || group.answerable);
            if let Some(row) = features(&query, text) {
                dataset.pairs.push(Pair { positive, row });
                group.rows.end += 1;
            }
        }
    }
    datasets
}

fn split_index(split: &str) -> usize {
    match split {
        "fit" => 0,
        "cal" => 1,
        "dev" => 2,
        _ => panic!("unknown split {split}"),
    }
}

fn label_value(label: &str) -> bool {
    match label {
        "0" => false,
        "1" => true,
        _ => panic!("invalid label"),
    }
}

fn fit(dataset: &Dataset) -> [f32; PARAMETERS] {
    let mut positive_groups = 0;
    let mut negative_groups = [0; 2];
    let mut per_group = Vec::new();
    for group in &dataset.groups {
        let pairs = &dataset.pairs[group.rows.clone()];
        let positives = pairs.iter().filter(|pair| pair.positive).count();
        let negatives = pairs.len() - positives;
        positive_groups += usize::from(positives > 0);
        negative_groups[usize::from(group.answerable)] += usize::from(negatives > 0);
        per_group.push((positives, negatives));
    }
    let examples: Vec<_> = dataset
        .groups
        .iter()
        .zip(per_group)
        .flat_map(|(group, (positives, negatives))| {
            let weight_positive = 0.50 / positive_groups.max(1) as f64 / positives.max(1) as f64;
            let negative_count = negative_groups[usize::from(group.answerable)];
            let weight_negative = 0.25 / negative_count.max(1) as f64 / negatives.max(1) as f64;
            dataset.pairs[group.rows.clone()].iter().map(move |pair| {
                let (weight, label) = if pair.positive {
                    (weight_positive, 1.0)
                } else {
                    (weight_negative, 0.0)
                };
                (pair.row.map(f64::from), weight, label)
            })
        })
        .collect();

    // Full-batch Adam. The stream order, initialization, schedule, class
    // weights, number of updates and penalty are fixed before evaluation.
    let mut weights = [0.0; PARAMETERS];
    let mut first_moment = [0.0; PARAMETERS];
    let mut second_moment = [0.0; PARAMETERS];
    for epoch in 1..=EPOCHS {
        let mut gradient = [0.0; PARAMETERS];
        for (row, weight, label) in &examples {
            let margin = row
                .iter()
                .zip(&weights[1..])
                .fold(weights[0], |sum, (&feature, &weight)| sum + feature * weight);
            let response = 1.0 / (1.0 + f64::exp(-margin));
            let residual = weight * (response - label);
            gradient[0] += residual;
            for (grad, feature) in gradient[1..].iter_mut().zip(row) {
                *grad += feature * residual;
            }
        }
        let first_correction = 1.0 - 0.9f64.powi(epoch as i32);
        let second_correction = 1.0 - 0.999f64.powi(epoch as i32);
        for i in 0..PARAMETERS {
            if i > 0 {
                gradient[i] += PENALTY * weights[i];
            }
            first_moment[i] = 0.9 * first_moment[i] + 0.1 * gradient[i];
            second_moment[i] = 0.999 * second_moment[i] + 0.001 * gradient[i] * gradient[i];
            let first = first_moment[i] / first_correction;
            let second = second_moment[i] / second_correction;
            weights[i] -= 0.08 * first / (second.sqrt() + 1e-8);
        }
    }
    weights.map(|weight| weight as f32)
}

fn methods(pair: &Pair, weights: [f32; PARAMETERS]) -> [f32; 3] {
    [
        pair.row[EXACT_COVERAGE],
        pair.row[STEM_COVERAGE],
        if pair.row[STEM_COVERAGE] > 0.0 {
            probability(&pair.row, weights)
        } else {
            0.0
        },
    ]
}

fn cutoffs(data: &Dataset, weights: [f32; PARAMETERS]) -> [f32; 3] {
    std::array::from_fn(|method| {
        let mut scores: Vec<_> = data
            .groups
            .iter()
            .filter(|group| !group.answerable)
            .map(|group| {
                data.pairs[group.rows.clone()]
                    .iter()
                    .map(|pair| methods(pair, weights)[method])
                    .fold(0.0, f32::max)
            })
            .collect();
        scores.sort_by(|a, b| b.total_cmp(a));
        // At most five percent of negative groups can pass. Move past the
        // highest excluded score to preserve the bound in the event of ties.
        f32::from_bits(scores[scores.len() / 20].to_bits() + 1)
    })
}

fn recall_floor(data: &Dataset, weights: [f32; PARAMETERS]) -> [f32; 3] {
    std::array::from_fn(|method| {
        let mut scores: Vec<_> = data
            .pairs
            .iter()
            .filter(|pair| pair.positive)
            .map(|pair| methods(pair, weights)[method])
            .collect();
        scores.sort_by(f32::total_cmp);
        scores[scores.len() / 20]
    })
}

#[derive(Default)]
struct Summary {
    top_correct: usize,
    accepted_correct: usize,
    accepted_wrong: usize,
    accepted_impossible: usize,
    retained_answer_passages: usize,
    lexical_tie_challenges: usize,
    lexical_challenge_wins: usize,
}

fn evaluate(split: &str, data: &Dataset, weights: [f32; PARAMETERS], cutoffs: [f32; 3]) {
    let mut summary: [Summary; 3] = std::array::from_fn(|_| Summary::default());
    let answerable = data.groups.iter().filter(|group| group.answerable).count();
    let usable = data
        .groups
        .iter()
        .filter(|group| data.pairs[group.rows.clone()].iter().any(|pair| pair.positive))
        .count();
    let usable_root = data
        .groups
        .iter()
        .filter(|group| {
            data.pairs[group.rows.clone()]
                .iter()
                .any(|pair| pair.positive && pair.row[STEM_COVERAGE] > 0.0)
        })
        .count();
    let answer_passages = data.pairs.iter().filter(|pair| pair.positive).count();
    println!(
        "{split}: {} articles, {} groups ({} answerable, {} impossible); {} pairs ({} labeled positive); {} answerable with a full answer span in bounds; {} also share a stem",
        data.articles, data.groups.len(), answerable, data.groups.len() - answerable, data.pairs.len(), answer_passages, usable, usable_root
    );
    for group in &data.groups {
        let pairs = &data.pairs[group.rows.clone()];
        let best_answer_coverage = pairs
            .iter()
            .filter(|pair| pair.positive)
            .map(|pair| pair.row[EXACT_COVERAGE])
            .reduce(f32::max);
        let mut best = [(f32::NEG_INFINITY, false); 3];
        let mut best_correct = [None; 3];
        let mut best_lexical_competitor = [None; 3];
        for pair in pairs {
            let scores = methods(pair, weights);
            for (method, &score) in scores.iter().enumerate() {
                if score > best[method].0 {
                    best[method] = (score, pair.positive);
                }
                if pair.positive {
                    summary[method].retained_answer_passages += usize::from(score >= cutoffs[method]);
                    max_assign(&mut best_correct[method], score);
                } else if best_answer_coverage.is_some_and(|coverage| pair.row[EXACT_COVERAGE] >= coverage) {
                    max_assign(&mut best_lexical_competitor[method], score);
                }
            }
        }
        for (method, &(best_score, correct)) in best.iter().enumerate() {
            let row = &mut summary[method];
            let accepted = best_score >= cutoffs[method];
            row.top_correct += usize::from(correct);
            row.accepted_correct += usize::from(accepted && correct);
            row.accepted_wrong += usize::from(accepted && group.answerable && !correct);
            row.accepted_impossible += usize::from(accepted && !group.answerable);
            if let (Some(right), Some(wrong)) = (best_correct[method], best_lexical_competitor[method]) {
                row.lexical_tie_challenges += 1;
                row.lexical_challenge_wins += usize::from(right > wrong);
            }
        }
    }
    println!("method         cutoff   top1  accepted-correct  accepted-wrong  accepted-impossible  retained-answer-passages  strict-challenge-wins");
    for (method, row) in ["exact overlap", "stem overlap", "learned"].iter().zip(summary.iter()).enumerate() {
        println!(
            "{:13} {:>8.5} {:>6} {:>17} {:>15} {:>20} {:>24} {:>14}/{}",
            row.0,
            cutoffs[method],
            row.1.top_correct,
            row.1.accepted_correct,
            row.1.accepted_wrong,
            row.1.accepted_impossible,
            row.1.retained_answer_passages,
            row.1.lexical_challenge_wins,
            row.1.lexical_tie_challenges
        );
    }
}

fn max_assign(current: &mut Option<f32>, next: f32) {
    *current = Some(current.map_or(next, |value| next.max(value)));
}

fn emit(path: &Path, weights: [f32; PARAMETERS], strict: [f32; 3], floor: [f32; 3]) {
    let weights = weights.map(|weight| format!("    {weight:?},")).join("\n");
    std::fs::write(path, format!(
        "// Generated by tools/m16/trainer.rs. See tools/m16/README.md.\n\npub(super) const THRESHOLD: f32 = {:?};\npub(super) const RECALL_FLOOR: f32 = {:?};\npub(super) const WEIGHTS: [f32; super::FEATURES + 1] = [\n{weights}\n];\n",
        strict[2],
        floor[2]
    )).expect("write weights");
    // All values use round-trip precision. Keep baseline cutoffs out of runtime.
    std::fs::write(path.with_extension("fit"), format!("{strict:?}\n{floor:?}\n")).expect("write cutoffs");
}

fn bench() {
    // Fictional inputs with two passage lengths, independent of all datasets.
    let inputs = [
        ("Where did Naomi repair the clock with Marco?", "Naomi repaired the clock with Marco at the old station."),
        ("Which board decided to relocate the music school outside the city?",
        "The music school initially rented two rehearsal halls inside the city. In November the county board decided to relocate it to Blackbird during repairs to the main building. A temporary license was issued at the next meeting."),
    ];
    let runs = 200_000;
    let start = Instant::now();
    for _ in 0..runs {
        for (query, passage) in inputs {
            std::hint::black_box(score(std::hint::black_box(query), std::hint::black_box(passage)));
        }
    }
    println!(
        "{:.3} µs per pair ({} pairs)",
        start.elapsed().as_secs_f64() * 1.0e6 / f64::from(runs * 2),
        runs * 2
    );
}

fn main() {
    let args: Vec<_> = std::env::args_os().collect();
    match args.get(1).and_then(|mode| mode.to_str()) {
        Some("fit") => {
            let [fit_data, calibration, dev] = read();
            assert!(!fit_data.groups.is_empty() && !calibration.groups.is_empty());
            assert!(dev.groups.is_empty(), "keep external development data out of fitting");
            let weights = fit(&fit_data);
            println!(
                "fit: {} articles, {} groups ({} answerable), {} pairs ({} labeled positive)",
                fit_data.articles,
                fit_data.groups.len(),
                fit_data.groups.iter().filter(|group| group.answerable).count(),
                fit_data.pairs.len(),
                fit_data.pairs.iter().filter(|pair| pair.positive).count()
            );
            let strict = cutoffs(&calibration, weights);
            let floor = recall_floor(&calibration, weights);
            evaluate("calibration, strict", &calibration, weights, strict);
            evaluate("calibration, recall floor", &calibration, weights, floor);
            emit(Path::new(&args[2]), weights, strict, floor);
        }
        Some("eval") => {
            let [fit_data, calibration, dev] = read();
            assert!(fit_data.groups.is_empty() && calibration.groups.is_empty());
            assert!(!dev.groups.is_empty());
            let cutoffs = std::fs::read_to_string(&args[2]).expect("fit cutoffs");
            for (name, line, production) in [
                ("external dev, strict", cutoffs.lines().next(), weights::THRESHOLD),
                ("external dev, recall floor", cutoffs.lines().nth(1), weights::RECALL_FLOOR),
            ] {
                let cutoffs: Vec<f32> = line
                    .expect("cutoff record")
                    .trim_matches(['[', ']'])
                    .split(", ")
                    .map(|value| value.parse().expect("numeric cutoff"))
                    .collect();
                let cutoffs: [f32; 3] = cutoffs.try_into().expect("three cutoffs");
                assert_eq!(cutoffs[2], production, "compile against fitted weights");
                evaluate(name, &dev, weights::WEIGHTS, cutoffs);
            }
        }
        Some("bench") => bench(),
        _ => panic!("usage: trainer fit weights.rs | eval weights.fit | bench"),
    }
}
