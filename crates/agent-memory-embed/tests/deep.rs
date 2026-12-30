//! That the engine reads the same out of the deep verifier as PyTorch, in which it was trained.
//!
//! `AGENT_MEMORY_DEEP_VERIFIER_DIR=.. AGENT_MEMORY_MODEL_DIR=.. cargo test --release -p agent-memory-embed --test deep -- --ignored`
#![forbid(unsafe_code)]

use agent_memory_core::ports::Verifier;
use agent_memory_embed::deep::{DeepVerifier, DEEP_VERIFIER_DIR_ENV};
use agent_memory_embed::{WeightQuant, MODEL_DIR_ENV};

/// `[absent, support, contradict]` of each question and memory, as `tools/train-verifier/deep.py --check` prints them.
const EXPECTED: [(&str, &str, [f32; 3]); 6] = [
    (
        "Where are the spare keys kept?",
        "The spare keys are in the blue tin on the shelf.",
        [0.007325, 0.969684, 0.008040],
    ),
    (
        "Where are the spare keys kept?",
        "Marta asked twice this week where the spare keys are kept.",
        [0.965963, 0.012041, 0.007035],
    ),
    (
        "¿Cuándo vence el contrato del almacén?",
        "The warehouse contract runs out on 31 March 2027.",
        [0.023775, 0.954035, 0.007280],
    ),
    (
        "Quem cuida do jardim aos sábados?",
        "O jardim é regado todos os sábados às oito.",
        [0.965730, 0.011943, 0.007523],
    ),
    ("What did the plumber charge for the boiler?", LONG, [0.930638, 0.044510, 0.009819]),
    (
        "release branch owner",
        "Dana owns the release branch until the end of the sprint.",
        [0.256861, 0.712018, 0.011906],
    ),
];

/// More than fits: the end is cut off.
const LONG: &str = concat!(
    "The plumber came on Tuesday, replaced the valve of the boiler and left at noon. ",
    "The plumber came on Tuesday, replaced the valve of the boiler and left at noon. ",
    "The plumber came on Tuesday, replaced the valve of the boiler and left at noon. ",
    "The plumber came on Tuesday, replaced the valve of the boiler and left at noon. ",
    "The plumber came on Tuesday, replaced the valve of the boiler and left at noon. ",
    "The plumber came on Tuesday, replaced the valve of the boiler and left at noon. ",
    "The plumber came on Tuesday, replaced the valve of the boiler and left at noon. ",
    "The plumber came on Tuesday, replaced the valve of the boiler and left at noon. ",
    "The plumber came on Tuesday, replaced the valve of the boiler and left at noon. ",
);

#[test]
#[ignore = "requires AGENT_MEMORY_DEEP_VERIFIER_DIR and AGENT_MEMORY_MODEL_DIR on disk"]
fn scores_match_the_trainer() {
    let dir = |env: &str| std::path::PathBuf::from(std::env::var(env).unwrap_or_else(|_| panic!("{env} is not set")));
    let pairs = EXPECTED.map(|(question, memory, _)| (question, memory));
    for (quant, off) in [(WeightQuant::Bf16, 0.00005), (WeightQuant::Int8, 0.05)] {
        let verifier = DeepVerifier::load(&dir(DEEP_VERIFIER_DIR_ENV), &dir(MODEL_DIR_ENV), 4, quant).expect("load the deep verifier");
        let scores = verifier.verify(&pairs).unwrap();
        assert_eq!(scores.len(), pairs.len());
        for ((pair, s), (_, _, expected)) in pairs.iter().zip(&scores).zip(EXPECTED) {
            for (got, want) in [s.absent, s.support, s.contradict].iter().zip(expected) {
                assert!((got - want).abs() < off, "{quant:?} {pair:?}: {s:?}, expected {expected:?}");
            }
        }
    }
}
