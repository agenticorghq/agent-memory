use super::*;
use crate::model::{
    enums::{Authority, Sensitivity, Stage, Status, StoredKind, Tier},
    memory::Appraisal,
};
use crate::ports::Uuid;

fn select(query: &str, rows: &[&Memory]) -> Option<Vec<(MemRid, String)>> {
    resolve(query, rows, &[], &[]).map(|selection| selection.statements)
}

fn row(rid: u64, text: &str) -> Memory {
    Memory {
        rid: MemRid(rid),
        id: Uuid([0; 16]),
        r#ref: String::new(),
        authority: Authority::Fact,
        stored_kind: StoredKind::Observation,
        origin: Origin::Remember,
        trust: Trust::Person,
        status: Status::Active,
        retired_reason: None,
        stage: Stage::Linked,
        tier: Tier::Hot,
        sensitivity: Sensitivity::Normal,
        polarity: None,
        rule_scope: None,
        rule_key: None,
        text: text.into(),
        text_hash: 0,
        search_extra: String::new(),
        triple: None,
        subject_rid: None,
        object_rid: None,
        confidence: 1.0,
        stack: None,
        epoch: 0,
        session: None,
        trajectory: None,
        supersedes: None,
        valid_from: 0,
        valid_to: None,
        recorded_at: 0,
        retired_at: None,
        appraisal: Appraisal::default(),
        tags: vec![],
        created_by: String::new(),
        has_detail: false,
        stale: false,
        row_version: 0,
        source: None,
    }
}

#[test]
fn explicitly_scoped_choice_is_distinct_from_ownership() {
    let r = row(9, "Linen has been my favourite material to date for travel shirts.");
    assert_eq!(select("What material are my favorite travel shirts?", &[&r]).unwrap().len(), 1);
    for q in ["What material are my travel shirts?", "What material are my favorite dress shirts?"] {
        assert_eq!(select(q, &[&r]), Some(vec![]));
    }
}

#[test]
fn current_location_can_use_one_explicit_object_within_a_quoted_passage() {
    let query = "Where do I currently store my spare cables?";
    for quote in [
        "I unpacked my spare cables. I currently store them in the top drawer.",
        "I found my spare cables, I've been storing them beside my desk.",
        "I repaired my spare cables, I have been storing them in the closet, and they're tidy.",
    ] {
        let report = row(10, quote);
        assert_eq!(select(query, &[&report]), Some(vec![(report.rid, quote.to_string())]), "{quote}");
    }
    for text in [
        "I unpacked my spare cables. I presently store it in the top drawer.",
        "I organized my blue cables. I've been storing them in my bag.",
        "I found my keys and my spare cables, I currently store them in my bag.",
        "I unpacked my spare cables. I would store them in the top drawer.",
        "I unpacked my spare cables. I have been storing them in my bag until yesterday.",
        "I found my spare cables. We currently store them by the door.",
        "I found my spare cables. I have been storing them near my desk, but I moved them.",
        "I unpacked my spare cables. I found my keys. I currently store them in my bag.",
        "I found my spare cables. Mina said: I currently store them in the top drawer.",
    ] {
        assert_eq!(select(query, &[&row(10, text)]), Some(vec![]), "{text}");
    }
}

#[test]
fn matches_actor_action_object_and_tense() {
    let q = "Where did I store the striped scarf?";
    let source = "I stored the striped scarf in the cedar chest.";
    let report = row(1, source);
    assert_eq!(select(q, &[&report]), Some(vec![(report.rid, source.into())]));
    for (from, to) in [
        ("I stored", "Mina stored"),
        ("I stored", "We stored"),
        ("I stored", "I store"),
        ("stored", "made"),
        ("striped", "wool"),
        ("striped scarf", "striped scarf pattern"),
        ("striped scarf", "coat beside the striped scarf"),
        ("in the cedar chest", "in February"),
        ("in the cedar chest", "in a hurry"),
        ("in the cedar chest", "for my sister in the cedar chest"),
        ("in the cedar chest", "in an unknown location"),
        (" in the cedar chest", ""),
        ("I stored", "If the room was ready I stored"),
        ("I stored", "I considered storing"),
        ("I stored", "I never stored"),
        ("I stored", "I didn't store"),
        ("I stored", "I did not store"),
        ("I stored", "I may have stored"),
        (".", "?"),
    ] {
        let changed = row(1, &source.replace(from, to));
        assert_eq!(select(q, &[&changed]), Some(vec![]), "{from} -> {to}");
    }
}

#[test]
fn arguments_and_the_requested_kind_are_bound() {
    for (query, text) in [
        ("What did I bring for my nephew?", "I brought a travel puzzle for my nephew."),
        (
            "Which puzzle did I bring for my nephew?",
            "I brought a travel puzzle for my nephew.",
        ),
        ("What did I frame my print with?", "I framed my print with ash moulding."),
        ("How did I bore the hole?", "I bored the hole using a brace."),
        (
            "Could you remind me where we keep the spare bowl?",
            "We keep the spare bowl under the counter.",
        ),
    ] {
        let report = row(1, text);
        assert_eq!(select(query, &[&report]), Some(vec![(report.rid, text.into())]), "{query}");
    }
    let report = row(1, "I brought a travel puzzle for my nephew.");
    for query in [
        "Which game did I bring for my nephew?",
        "What did I bring for my niece?",
        "What did I bring to my nephew?",
    ] {
        assert_eq!(select(query, &[&report]), Some(vec![]), "{query}");
    }
}

#[test]
fn leaves_other_questions_to_their_operators() {
    for query in [
        "Where did Elena store the scarf?",
        "Did I store the scarf?",
        "When did I store the scarf?",
        "What is my scarf made of?",
        "How many scarves did I store?",
        "Which scarf do I prefer?",
        "Where can I store it?",
        "Where did I leave it?",
        "Where did I keep the scarf if the drawer was full?",
    ] {
        assert_eq!(select(query, &[]), None, "{query}");
    }
}

#[test]
fn quotes_the_complete_statement_outside_the_rendered_prefix() {
    let q = "Where did I carry the blue kite?";
    let support = "Actually, I carried the blue kite into the café。";
    let tail = format!(
        "{}其餘的物品早已收好。{support} The wind eased.",
        "The other plans are on hold. ".repeat(20)
    );
    assert!(tail.find(support).unwrap() > GIST_MAX);
    let report = row(1, &tail);
    assert_eq!(select(q, &[&report]), Some(vec![(report.rid, support.into())]));
    let beyond = row(2, &format!("{}{support}", "The wind eased. ".repeat(260)));
    assert_eq!(select(q, &[&beyond]), Some(vec![]));
    let crossing = row(3, &format!("{}  I carried the blue kite into the café.", "End. ".repeat(812)));
    assert!(crossing.text.is_char_boundary(4096));
    assert_eq!(select(q, &[&crossing]), Some(vec![]));
}

#[test]
fn avoids_joining_clauses_and_blocks_quoted_speakers() {
    let q = "Where did I store the striped scarf?";
    for text in [
        "I stored the striped scarf. My hat went in the cedar chest.",
        "I mended the striped scarf and stored the coat in the cedar chest.",
        "Mina told me “It was cold. I stored the striped scarf in the cedar chest.”",
        "Mina wrote: 「寒かった。I stored the striped scarf in the cedar chest.」",
        "Mina told me 'It was cold. I stored the striped scarf in the cedar chest.'",
        "Mina: It was cold. I stored the striped scarf in the cedar chest.",
        "> It was cold. I stored the striped scarf in the cedar chest.",
        "I stored the striped scarf…",
        "I stored the striped scarf in a",
        "I stored the striped scarf in the cedar chest...",
    ] {
        let report = row(1, text);
        assert_eq!(select(q, &[&report]), Some(vec![]), "{text}");
    }
}

#[test]
fn withholds_different_values_and_polarities_even_beyond_the_first_three_sources() {
    let q = "Where did I keep the wool cap?";
    let reports = [
        row(1, "I kept the wool cap in the cabinet."),
        row(2, "I kept the wool cap in the cabinet."),
        row(3, "I kept the wool cap in the cabinet."),
        row(4, "I kept the wool cap beside the cabinet."),
    ];
    let agreed: Vec<_> = reports[..3].iter().collect();
    assert_eq!(select(q, &agreed).unwrap().len(), 3);
    let competing: Vec<_> = reports.iter().collect();
    assert_eq!(select(q, &competing), Some(vec![]));
    let denied = row(5, "I never kept the wool cap in the cabinet.");
    assert_eq!(select(q, &[&reports[0], &denied]), Some(vec![]));
    let single = row(6, "I kept the wool cap in the cabinet. I kept the wool cap in the drawer.");
    assert_eq!(select(q, &[&single]), Some(vec![]));
}

#[test]
fn honors_person_trust_and_requires_an_original_report() {
    let q = "Where did I stow the bag?";
    let mut report = row(1, "I stowed the bag in the attic.");
    report.trust = Trust::Agent;
    assert_eq!(select(q, &[&report]), Some(vec![]));
    report.trust = Trust::Person;
    report.origin = Origin::Extracted;
    assert_eq!(select(q, &[&report]), Some(vec![]));
}

#[test]
fn current_questions_bind_current_assertions_and_keep_each_qualifier() {
    let q = "Where do I currently keep the cream bowl for mixing glaze in winter?";
    let good = "I currently keep the cream bowl under the stairs for mixing glaze in winter.";
    let report = row(1, good);
    assert_eq!(select(q, &[&report]), Some(vec![(report.rid, good.into())]));
    for (from, to) in [("currently ", ""), ("winter", "summer"), ("mixing", "packing"), ("cream", "black")] {
        let report = row(1, &good.replace(from, to));
        assert_eq!(select(q, &[&report]), Some(vec![]), "{from} -> {to}");
    }
}

#[test]
fn possessive_facets_bind_the_bearer_and_use_explicit_values() {
    let material = "What material is my new front gate?";
    let good = "My new front gate is made of cedar.";
    let report = row(1, good);
    assert_eq!(select(material, &[&report]), Some(vec![(report.rid, good.into())]));
    for (from, to) in [
        ("My", "Our"),
        ("new front gate", "old front gate"),
        ("gate", "gate handle"),
        ("cedar", "unknown"),
    ] {
        let report = row(1, &good.replace(from, to));
        assert_eq!(select(material, &[&report]), Some(vec![]), "{from} -> {to}");
    }
    let brand = "What brand are my skis?";
    let good = "The brand of my skis is Lynx.";
    let report = row(1, good);
    assert_eq!(select(brand, &[&report]), Some(vec![(report.rid, good.into())]));
    let other = row(2, "The brand of my ski boots is Lynx.");
    assert_eq!(select(brand, &[&other]), Some(vec![]));
}
