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

/// `[same, replaces, conflicts]` per pair, computed with PyTorch.
const EXPECTED: [(&str, [[f32; 3]; 4]); 2] = [
    (
        "verifier-v5",
        [
            [0.0, 0.3473, 0.0044],
            [0.0087, 0.0004, 0.9847],
            [0.8887, 0.035, 0.0082],
            [0.0006, 0.0001, 0.0039],
        ],
    ),
    (
        "verifier-v5-multilingual",
        [
            [0.0002, 0.4444, 0.0286],
            [0.0007, 0.0016, 0.9643],
            [0.9821, 0.0158, 0.0004],
            [0.0026, 0.0008, 0.1814],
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
