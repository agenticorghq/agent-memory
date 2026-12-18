use super::*;
use crate::model::{
    enums::{Authority, Stage, StoredKind, Tier},
    memory::{Appraisal, MemRid, RawTriple},
};
use crate::ports::Uuid;

fn row(text: &str) -> Memory {
    Memory {
        rid: MemRid(1),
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
fn open_requests_retain_the_relevant_statement() {
    for (query, quote) in [
        (
            "Could you remind me about my felt puppets?",
            "I make felt puppets from wool scraps.",
        ),
        (
            "What do you remember about my felt puppets?",
            "I make felt puppets from wool scraps.",
        ),
        (
            "What did we discuss about roller skating?",
            "I prefer roller skating on a smooth outdoor rink.",
        ),
        (
            "How should I polish copper pots?",
            "A paste of flour mixed with vinegar polishes copper pots.",
        ),
        (
            "I'm trying to polish copper pots. Any ideas?",
            "A paste of flour mixed with vinegar polishes copper pots.",
        ),
    ] {
        let m = row(&format!("I built three chairs. {quote} A stool is still drying."));
        assert_eq!(passages(query, &m), [quote], "{query}");
    }
}

#[test]
fn anchors_preserve_the_object_and_exclude_reversal() {
    let query = "How should I polish copper pots?";
    for text in [
        "Water helps polish copper pans.",
        "Water helps polish the cover for copper pots.",
        "Polish copper pans, then fill the copper pots with water.",
        "Polish the copper. Put the pots away afterward.",
        "Do not polish copper pots with acid.",
        "I didn't polish copper pots with an abrasive.",
        "I would polish copper pots if I had soap.",
        "I might polish copper pots with oil.",
        "I was planning to polish the copper pots indoors.",
        "Avoid polishing copper pots with acid.",
        "I used to polish copper pots with a wire brush.",
        "Polishing copper pots with a wire brush is easy. I changed my mind about that.",
        "Polishing copper pots with a wire brush is easy. Actually, use a soft cloth.",
        "Polishing copper pots with a wire brush is easy, but it scratches them.",
        "Do you polish copper pots with salt?",
        "“Polish copper pots with salt,” said the demonstrator.",
    ] {
        assert!(passages(query, &row(text)).is_empty(), "{text}");
    }
}

#[test]
fn an_opening_cannot_turn_a_missing_fact_into_context() {
    let m = row("I make felt puppets from wool scraps.");
    for query in [
        "What color are my felt puppets?",
        "Could you remind me what fabric I used for my felt puppets?",
        "What did I say about felt puppets?",
        "What did they tell us about felt puppets?",
        "What do you remember about where I store my felt puppets?",
        "Remind me about my felt puppets and tell me their cost.",
        "Recap why I abandoned my work on felt puppets.",
        "I'm trying to remember which felt puppets I bought. Any ideas?",
        "I'm trying to make felt puppets. Which ones did I finish?",
        "Could you remind me about my felt puppets? Who made them?",
    ] {
        assert!(passages(query, &m).is_empty(), "{query}");
    }
}

#[test]
fn role_and_source_constraints_apply_before_ranking() {
    let personal = "Could you remind me about my felt puppets?";
    let assistant = "What did you recommend about felt puppets?";
    let said = "I recommend making felt puppets with a blunt needle.";
    let mut m = row(said);
    assert_eq!(passages(personal, &m), [said]);
    assert!(passages(assistant, &m).is_empty());
    m.trust = Trust::Agent;
    assert!(passages(personal, &m).is_empty());
    assert_eq!(passages(assistant, &m), [said]);
    m.origin = Origin::Extracted;
    assert!(passages(assistant, &m).is_empty());

    for wrong in [
        "Sam makes felt puppets from wool scraps.",
        "My sister makes felt puppets from wool scraps.",
        "Assistant: I make felt puppets from wool scraps.",
        "We make felt puppets from wool scraps.",
        "I passed along what Jae said about felt puppets.",
    ] {
        assert!(passages(personal, &row(wrong)).is_empty(), "{wrong}");
    }
    let mut m = row(said);
    m.sensitivity = Sensitivity::Personal;
    assert!(passages(personal, &m).is_empty());
    m.sensitivity = Sensitivity::Normal;
    m.triple = Some(RawTriple {
        subject: "Jae".into(),
        predicate: "makes".into(),
        object: "felt puppets".into(),
    });
    assert!(passages(personal, &m).is_empty());
    m.triple = None;
    m.stale = true;
    assert!(passages(personal, &m).is_empty());
}

#[test]
fn quotation_boundaries_and_work_are_bounded() {
    let query = "What did we discuss about copper pots?";
    let quote = "A cleaning paste helps polish copper pots with minimal effort.";
    let pad = "The gate latch squeaks. ".repeat(20);
    assert_eq!(passages(query, &row(&format!("{pad}{quote}"))), [quote]);
    let long = format!("{} clean copper pots.", "界".repeat(GIST_MAX));
    assert!(passages(query, &row(&long)).is_empty());
    let outside = format!("{}{quote}", pad.repeat(10));
    assert!(passages(query, &row(&outside)).is_empty());
    let cutoff = format!("{} {quote}", "X".repeat(4090));
    assert!(passages(query, &row(&cutoff)).is_empty());
    let long_query = format!("{query} {}", "more ".repeat(QUERY_TOKENS));
    assert!(passages(&long_query, &row(quote)).is_empty());
    assert_eq!(
        passages(
            query,
            &row(&format!(
                "{quote} {quote} Copper pots need a soft cloth. Copper pots must dry thoroughly."
            ))
        ),
        [quote, "Copper pots need a soft cloth."],
    );
}

#[test]
fn a_personal_follow_up_requires_a_real_topic_and_user_source() {
    use crate::model::enums::Kind;
    let q = dialogue::Dialogue::parse("Looking back at our previous chat about paper making, which fibers came up?").unwrap();
    let mut m = row("Which fibers are suitable for making paper from cotton?");
    assert_eq!(m.kind(), Kind::Observation);
    assert_eq!(q.passages(&m, false), [m.text.as_str()]);
    m.trust = Trust::External;
    assert!(q.passages(&m, true).is_empty());
    assert!(q.passages(&row("Can I use a sheet of paper?"), true).is_empty());
    let advice = dialogue::Dialogue::parse("I want to cycle along the river. Any suggestions?").unwrap();
    let m = row("I usually follow the river north.");
    assert!(advice.passages(&m, false).is_empty());
    assert_eq!(advice.passages(&m, true), [m.text.as_str()]);
}
