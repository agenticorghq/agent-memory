//! What the real verifier says about two memories. `AGENT_MEMORY_VERIFIER_DIR=.. cargo test --release
//! -p agent-memory-embed --test relation -- --ignored --nocapture`
#![forbid(unsafe_code)]

use agent_memory_core::ports::{Relation, Verifier};
use agent_memory_embed::verifier::{BertVerifier, VERIFIER_DIR_ENV};
use agent_memory_embed::WeightQuant;

/// `(later, earlier, what the later one is to the earlier one)`
const PAIRS: [(&str, &str, &str); 8] = [
    (
        "Oskar works from the Lyon office now.",
        "Oskar works from the Nantes office.",
        "replaces",
    ),
    (
        "The parcel locker code was changed to 5512.",
        "The parcel locker code is 8074.",
        "replaces",
    ),
    (
        "Oskar's desk is on the second floor.",
        "Oskar's desk is on the fifth floor.",
        "conflicts",
    ),
    (
        "The heating contract costs 90 euros a month.",
        "The heating contract costs 140 euros a month.",
        "conflicts",
    ),
    ("Every Tuesday Oskar plays badminton.", "Oskar plays badminton on Tuesdays.", "same"),
    ("Milk upsets Oskar's stomach.", "Oskar cannot digest milk.", "same"),
    (
        "Oskar plays badminton on Tuesdays.",
        "Oskar works from the Nantes office.",
        "unrelated",
    ),
    (
        "The parcel locker is behind the garage.",
        "The parcel locker code is 8074.",
        "unrelated",
    ),
];

fn most_likely(r: &Relation) -> &'static str {
    let kinds = [
        (1.0 - r.related(), "unrelated"),
        (r.same, "same"),
        (r.replaces, "replaces"),
        (r.conflicts, "conflicts"),
    ];
    kinds.into_iter().max_by(|a, b| a.0.total_cmp(&b.0)).unwrap().1
}

#[test]
#[ignore = "requires AGENT_MEMORY_VERIFIER_DIR on disk"]
fn two_facts_are_told_apart_by_the_question_they_answer() {
    let dir = std::env::var(VERIFIER_DIR_ENV).expect("the verifier");
    let verifier = BertVerifier::load(dir.as_ref(), 160, 4, WeightQuant::VERIFIER).expect("load the verifier");
    let pairs = PAIRS.map(|(later, earlier, _)| (later, earlier));
    let relations = verifier.relate(&pairs).unwrap().expect("a read-out for this verifier");
    let mut right = 0;
    for ((later, earlier, kind), r) in PAIRS.iter().zip(&relations) {
        println!("{r:.3?} {kind}: {later} | {earlier}");
        right += usize::from(most_likely(r) == *kind);
        assert_eq!(r.related() > 0.5, *kind != "unrelated", "{later} | {earlier}");
    }
    assert!(right >= 7, "{right} of 8");
}
