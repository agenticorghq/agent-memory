use super::*;
use crate::model::{
    enums::{Authority, Sensitivity, Stage, StoredKind, Tier, Trust},
    memory::{Appraisal, MemRid, Origin, RawTriple},
};
use crate::ports::Uuid;

fn fact(id: u64, text: &str) -> Memory {
    Memory {
        rid: MemRid(id),
        id: Uuid([0; 16]),
        r#ref: String::new(),
        authority: Authority::Fact,
        stored_kind: StoredKind::World,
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
        valid_from: 10,
        valid_to: None,
        recorded_at: 20,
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

fn chosen(result: Option<Decision>) -> Option<MemRid> {
    match result {
        Some(Decision::Supported {
            memories,
            snippets,
            conflict: false,
        }) if memories.len() == 1 && snippets.is_empty() => Some(memories[0]),
        None | Some(Decision::Abstain) => None,
        _ => panic!("expected a single source or abstention"),
    }
}

#[test]
fn residence_requires_a_named_subject_and_an_asserted_value() {
    let q = "In which town does Paloma currently live?";
    let r = fact(1, "Paloma now lives in Bellwick.");
    assert_eq!(chosen(select(q, &[], &[&r], false)), Some(r.rid));
    for text in [
        "Paloma is a resident of Bellwick.",
        "Paloma's residence is Bellwick.",
        "Paloma's town of residence is Bellwick.",
        "Paloma is living in Bellwick.",
    ] {
        let r = fact(2, text);
        assert_eq!(chosen(select(q, &[], &[&r], false)), Some(r.rid), "{text}");
    }
    for text in [
        "Paloma's sister lives in Bellwick.",
        "Bellwick is home to Paloma's employer.",
        "Andre lives in Bellwick with Paloma's cousin.",
        "Paloma lives near Bellwick.",
        "Paloma is traveling to Bellwick.",
        "Paloma works in Bellwick.",
        "Paloma moved to Bellwick.",
        "Paloma used to live in Bellwick.",
        "Paloma lives in Bellwick until the next lease begins.",
        "Paloma doesn't live in Bellwick.",
        "Paloma is rumored to live in Bellwick.",
        "Paloma will live in Bellwick.",
        "Paloma lives somewhere nearby.",
        "Paloma lives in the same town.",
        "Paloma lives in St. Avon.",
        "Paloma lives in Bellwick or Calloc.",
        "Paloma lives in Bellwick, but only on visits.",
        "Paloma lives in Bellwick? Maybe.",
    ] {
        assert_eq!(chosen(select(q, &[], &[&fact(1, text)], false)), None, "{text}");
    }
    for q in ["When did Paloma move?", "Where do they live?", "Which street does Paloma live on?"] {
        assert!(select(q, &[], &[&r], false).is_none());
    }
}

#[test]
fn historical_claims_use_the_selected_version_and_its_own_name() {
    let mut previous = fact(1, "Rosaline lives in Hetham.");
    previous.triple = Some(RawTriple {
        subject: "Rosaline".into(),
        predicate: "LIVES_IN".into(),
        object: "Hetham".into(),
    });
    let q = "Where does Ro live?";
    let aliases = ["Rosaline".into(), "Ro".into()];
    assert_eq!(chosen(select(q, &aliases, &[&previous], false)), Some(previous.rid));
    assert!(select(q, &aliases, &[&previous], true).is_none());
    assert!(select("Where does Rosaline live?", &["Jude".into()], &[&previous], true).is_none());
    assert_eq!(
        chosen(select("Where does Rosaline live?", &[], &[&previous], true)),
        Some(previous.rid)
    );
    assert_eq!(
        chosen(select("where does rosaline live?", &[], &[&previous], true)),
        Some(previous.rid)
    );

    let mut revised = fact(2, "Rosaline lives in Lavery.");
    revised.supersedes = Some(previous.rid);
    let q = "Where does Rosaline live?";
    assert_eq!(chosen(select(q, &[], &[&previous, &revised], false)), Some(revised.rid));

    // The historical caller supplies the version visible at its revision.
    assert_eq!(chosen(select(q, &[], &[&previous], true)), Some(previous.rid));
    previous.triple.as_mut().unwrap().subject = "Jude".into();
    assert_eq!(chosen(select(q, &[], &[&previous], true)), None);
}

#[test]
fn a_named_field_needs_a_matching_label_and_visible_endpoint() {
    let mut source = fact(20, "In the membership register, Delia listed Briar as her home city.");
    source.triple = Some(RawTriple {
        subject: "Delia".into(),
        predicate: "LIVES_IN".into(),
        object: "Briar".into(),
    });
    let choose = |q, source: &Memory| chosen(select(q, &["Delia".into()], &[source], true));
    let q = "What is Delia's home city?";
    assert_eq!(choose(q, &source), Some(source.rid));
    assert_eq!(
        choose("Can you confirm the city Delia resides in for the membership register?", &source),
        Some(source.rid)
    );
    for query in [
        "What is Cleo's home city?",
        "What is Delia's hometown?",
        "What is Delia's previous home city?",
        "Can you check the city Delia lives in for the summer application?",
        "Can you check the city Delia lives in during winter?",
    ] {
        assert_eq!(choose(query, &source), None);
    }
    source.text = "Delia lives in Briar.".into();
    assert_eq!(choose(q, &source), None);
    source.text = "Her home city is Hartwell. Delia now resides in Briar.".into();
    assert_eq!(choose(q, &source), None);
    source.text = "Her home city is listed as Hartwell.".into();
    assert_eq!(choose(q, &source), None);
}

#[test]
fn a_place_must_survive_competing_values_and_transitions() {
    let q = "Where does Kiran live?";
    let a = fact(1, "Kiran lives in Silton.");
    let b = fact(2, "Kiran lives in Almouth.");
    for rows in [[&a, &b], [&b, &a]] {
        assert!(matches!(select(q, &[], &rows, false), Some(Decision::Abstain)));
    }
    let move_only = fact(3, "Kiran moved to Almouth.");
    assert!(matches!(select(q, &[], &[&a, &move_only], false), Some(Decision::Abstain)));
    let old_move = Memory {
        valid_from: 5,
        ..move_only
    };
    assert_eq!(chosen(select(q, &[], &[&a, &old_move], false)), Some(a.rid));

    let denied = fact(4, "Kiran does not live in Silton.");
    assert!(matches!(select(q, &[], &[&a, &denied], false), Some(Decision::Abstain)));
    let denied = fact(4, "Kiran isn't a resident of Silton.");
    assert!(matches!(select(q, &[], &[&a, &denied], false), Some(Decision::Abstain)));
    let changed = fact(5, "Kiran lives in Silton. Kiran relocated to Almouth.");
    assert!(matches!(select(q, &[], &[&changed], false), Some(Decision::Abstain)));
    let changed = fact(6, "Kiran relocated to Almouth. Kiran now lives in Almouth.");
    assert_eq!(chosen(select(q, &[], &[&changed], false)), Some(changed.rid));

    let past = fact(7, "Kiran previously lived in Silton.");
    assert_eq!(chosen(select("Where did Kiran live?", &[], &[&past], false)), Some(past.rid));
    let stale = Memory { stale: true, ..a };
    assert_eq!(chosen(select(q, &[], &[&stale], false)), None);
}

#[test]
fn storage_binds_the_item_its_owner_and_each_scope() {
    let q = "Where does Lenora normally keep the enamel flask for rehearsals?";
    let row = fact(1, "Lenora keeps the enamel flask in the hall cupboard for rehearsals.");
    assert_eq!(chosen(select(q, &[], &[&row], false)), Some(row.rid));
    let front = fact(2, "For rehearsals, Lenora keeps the enamel flask inside the hall cupboard.");
    let grouped = "For rehearsals, where does Lenora keep the enamel flask?";
    assert_eq!(chosen(select(grouped, &[], &[&front, &row], false)), Some(front.rid));
    for text in [
        "Tamara keeps the enamel flask in the hall cupboard for rehearsals.",
        "Lenora keeps the enamel mug in the hall cupboard for rehearsals.",
        "Lenora keeps the flask in the hall cupboard for rehearsals.",
        "Lenora keeps the enamel flask in the hall cupboard for festivals.",
        "Lenora keeps the enamel flask in the hall cupboard after rehearsals.",
        "Lenora keeps the enamel flask in the hall cupboard.",
        "Lenora keeps the enamel flask in the afternoon for rehearsals.",
        "Lenora keeps the enamel flask on Saturdays for rehearsals.",
        "Lenora keeps the enamel flask in the event of cancellation for rehearsals.",
        "Lenora kept the enamel flask in the hall cupboard for rehearsals.",
        "Lenora may keep the enamel flask in the hall cupboard for rehearsals.",
        "Lenora does not store the enamel flask in the hall cupboard for rehearsals.",
        "Lenora keeps the enamel flask by her in the hall cupboard for rehearsals.",
        "Lenora keeps the enamel flask in the hall cupboard for rehearsals or festivals.",
    ] {
        assert_eq!(chosen(select(q, &[], &[&fact(1, text)], false)), None, "{text}");
    }
    let row = fact(3, "Lenora's enamel flask is kept under the hall bench.");
    let q = "Where can I find Lenora’s enamel flask?";
    assert_eq!(chosen(select(q, &[], &[&row], false)), Some(row.rid));
    let other = fact(4, "Lenora keeps Tamara's enamel flask under the hall bench.");
    assert_eq!(chosen(select(q, &[], &[&other], false)), None);
    let unclear = fact(4, "Lenora keeps her enamel flask under the hall bench.");
    assert_eq!(chosen(select(q, &[], &[&unclear], false)), None);
    let different_prep = fact(4, "Lenora's enamel flask is kept on the hall bench.");
    assert!(matches!(select(q, &[], &[&row, &different_prep], false), Some(Decision::Abstain)));
}

#[test]
fn refuses_a_place_beyond_the_delivered_gist() {
    let row = fact(
        1,
        &format!("{} Lenora stores the enamel flask in the kitchen drawer.", "Details. ".repeat(45)),
    );
    assert!(row.text.len() > GIST_MAX);
    assert_eq!(
        chosen(select("Where does Lenora store the enamel flask?", &[], &[&row], false)),
        None
    );
}
