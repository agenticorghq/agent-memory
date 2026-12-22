//! That the engine reads the same relations out of a verifier as `tools/train-slots/fit.py`, which fitted
//! them. How good they are is measured in the testkit (`consolidation_quality`, `conversation_learning`).
//!
//! `AGENT_MEMORY_VERIFIER_DIR=.. cargo test --release -p agent-memory-embed --test relation -- --ignored`
#![forbid(unsafe_code)]

use std::path::Path;

use agent_memory_core::ports::Verifier;
use agent_memory_embed::verifier::{BertVerifier, VERIFIER_DIR_ENV};
use agent_memory_embed::WeightQuant;

/// `(later, earlier)`
const PAIRS: [(&str, &str); 4] = [
    ("Oskar works from the Lyon office now.", "Oskar works from the Nantes office."),
    (
        "The heating contract costs 90 euros a month.",
        "The heating contract costs 140 euros a month.",
    ),
    ("Leche no le sienta bien a Oskar.", "Oskar no tolera la leche."),
    ("The parcel locker is behind the garage.", "The parcel locker code is 8074."),
];

/// `[same, replaces, conflicts]` per pair, computed with PyTorch. One verifier of each shape: with a
/// multilingual vocabulary, with an English one, and with only two layers.
const EXPECTED: [(&str, [[f32; 3]; 4]); 3] = [
    (
        "verifier-v4.1-multilingual",
        [
            [0.0, 0.5981, 0.004],
            [0.0182, 0.1344, 0.7919],
            [0.6069, 0.1321, 0.0024],
            [0.0001, 0.0079, 0.013],
        ],
    ),
    (
        "verifier-v4",
        [
            [0.0002, 0.9976, 0.0005],
            [0.0152, 0.3611, 0.604],
            [0.9381, 0.0373, 0.0029],
            [0.0001, 0.0004, 0.0009],
        ],
    ),
    (
        "verifier-tiny-v3",
        [
            [0.1436, 0.6292, 0.0451],
            [0.1965, 0.0239, 0.7712],
            [0.2793, 0.3061, 0.0079],
            [0.0019, 0.0079, 0.0828],
        ],
    ),
];

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR on disk"]
fn relations_match_the_trainer() {
    let dir = std::env::var(VERIFIER_DIR_ENV).expect("the verifier");
    let dir = Path::new(&dir);
    let name = dir.file_name().unwrap().to_str().unwrap();
    let (_, expected) = EXPECTED.iter().find(|(n, _)| *n == name).expect("one of the verifiers above");
    let verifier = BertVerifier::load(dir, 160, 4, WeightQuant::VERIFIER).expect("load the verifier");
    let relations = verifier.relate(&PAIRS).unwrap().expect("a read-out for this verifier");
    assert_eq!(relations.len(), PAIRS.len());
    for ((pair, r), expected) in PAIRS.iter().zip(&relations).zip(expected) {
        for (got, want) in [r.same, r.replaces, r.conflicts].iter().zip(expected) {
            assert!((got - want).abs() < 0.005, "{pair:?}: {r:?}, expected {expected:?}");
        }
    }
}
