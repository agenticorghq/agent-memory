use super::supports;
use crate::storage::{EpisodeHit, EpisodeRid, NodeRid};

fn evidence(text: &str, author: Option<&str>) -> super::Snippet {
    super::Snippet {
        hit: EpisodeHit {
            episode: EpisodeRid(1),
            episode_ref: "e-test".into(),
            seq: 1,
            author: author.map(|_| NodeRid(1)),
            score: 1.0,
            at: 0,
            text: text.into(),
        },
        author_ref: author.map(|_| "n-test".into()),
        author_name: author.map(str::to_owned),
        text: text.split_whitespace().collect::<Vec<_>>().join(" "),
    }
}

fn check(query: &str, author: Option<&str>, user: bool, yes: &str, no: &[&str]) {
    assert!(supports(query, &evidence(yes, author), user), "{query:?}, {yes:?}");
    for &text in no {
        assert!(!supports(query, &evidence(text, author), user), "{query:?}, {text:?}");
    }
}

#[test]
fn a_location_needs_the_requested_item_and_an_actual_location() {
    check(
        "Where is the red sextant?",
        None,
        false,
        "The red sextant lies under the wool blanket.",
        &[
            "The red sextant case lies under the wool blanket.",
            "The steel sextant lies under the red blanket.",
            "The red sextant is near.",
            "The red sextant was under the wool blanket.",
            "The red sextant is under consideration.",
            "The red sextant is in storage at noon.",
            "The red sextant is under the wool blanket?",
            "The red sextant is under the wool blanket...",
        ],
    );
    let mut clipped = evidence("The red sextant is under the wool blanket.", None);
    clipped.hit.text += &" It was moved later.".repeat(30);
    assert!(!supports("Where is the red sextant?", &clipped, false));
}

#[test]
fn owner_and_field_surround_one_explicit_value() {
    check(
        "What reference code does the travel voucher have?",
        None,
        false,
        "The booking system returned reference code ND-407 for the travel voucher.",
        &[
            "The booking system returned reference code ND-407 for the travel policy.",
            "The booking system returned account code ND-407 for the travel voucher.",
            "The booking system returned reference code pending for the travel voucher.",
            "The booking system returned reference code for the travel voucher.",
        ],
    );
}

#[test]
fn a_report_has_the_requested_speaker_and_topic() {
    let query = "What did Eloise Trent say about the stage curtain?";
    check(
        query,
        Some("Eloise Trent"),
        false,
        "The stage curtain is silk.",
        &[
            "The stage curtain hooks are brass.",
            "The stage curtain might be silk.",
            "The stage curtain is silk?",
            "Gail Trent said the stage curtain is silk.",
            "Gail Trent said that the stage curtain is silk.",
            "I wonder whether the stage curtain is silk.",
            "The stage curtain is.",
            "The stage curtain is unspecified.",
        ],
    );
    assert!(!supports(query, &evidence("The stage curtain is silk.", Some("Gail Trent")), false));
    assert!(supports(
        query,
        &evidence("Eloise Trent reported that the stage curtain is silk.", None),
        false
    ));
}

#[test]
fn first_person_requires_the_user_or_the_visible_author() {
    let quote = "I stored the reel in the loading bay.";
    let anonymous = evidence(quote, None);
    let named = evidence(quote, Some("Eloise Trent"));
    assert!(supports("Where did I store the reel?", &anonymous, true));
    assert!(!supports("Where did I store the reel?", &anonymous, false));
    assert!(!supports("Where did I store the reel?", &named, true));
    assert!(supports("Where did Eloise Trent store the reel?", &named, false));
    assert!(!supports("Where did Gail Trent store the reel?", &named, false));
    assert!(supports("Who stored the reel?", &named, false));
    assert!(!supports("Who stored the reel?", &anonymous, true));
    assert!(supports(
        "Who stored the reel?",
        &evidence("Eloise Trent stored the reel.", None),
        false
    ));
    assert!(!supports(
        "Who stored the reel?",
        &evidence("Eloise Trent told Max to store the reel.", None),
        false
    ));
}

#[test]
fn a_directive_is_distinct_from_a_completed_action() {
    check(
        "Where did I ask you to place the tax notice?",
        None,
        true,
        "Please put the tax notice behind the card index.",
        &[
            "Please do not put the tax notice behind the card index.",
            "Please put the council notice behind the card index.",
            "Please put the tax notice behind the card index if needed.",
            "I put the tax notice behind the card index.",
        ],
    );
    let source = evidence("Please put the tax notice behind the card index.", None);
    assert!(!supports("Where did I leave the tax notice?", &source, true));
    assert!(!supports("Where did I ask you to place the tax notice?", &source, false));
}

#[test]
fn a_routine_keeps_its_activity_and_weekday() {
    check(
        "Where do I practice the oboe on Mondays?",
        None,
        true,
        "On Mondays, I rehearse on the oboe in the attic.",
        &[
            "On Tuesdays, I rehearse on the oboe in the attic.",
            "On Mondays, I repair the oboe in the attic.",
            "On Mondays, I rehearse on the flute in the attic.",
            "I rehearse on the oboe in the attic.",
            "I rehearsed on the oboe in the attic on Mondays.",
        ],
    );
}

#[test]
fn plans_require_an_intention_and_do_not_establish_completion() {
    let source = "Jun Lee intends to store the concert posters in the glass case.";
    check(
        "Where does Jun Lee plan to store the concert posters?",
        None,
        false,
        source,
        &[
            "Jun Lee stores the concert posters in the glass case.",
            "Jun Lee planned to store the concert posters in the glass case.",
            "Jun Lee intends to store the concert posters.",
            "Jun Lee intends to store the concert poster cases in the glass case.",
            "Jun Lee intends to photograph the concert posters in the glass case.",
        ],
    );
    assert!(!supports(
        "Where did Jun Lee store the concert posters?",
        &evidence(source, None),
        false
    ));
}

#[test]
fn a_field_label_does_not_supply_its_own_value() {
    check(
        "What is the kiln model number?",
        None,
        false,
        "Kiln model number: LX-36.",
        &[
            "Kiln model name: LX-36.",
            "Kiln serial number: LX-36.",
            "Furnace model number: LX-36.",
            "Kiln model number: TBD.",
            "Kiln model number: model number.",
            "Kiln model number is listed.",
            "Kiln model number is.",
        ],
    );
}

#[test]
fn reversing_subject_and_object_misses_the_requested_event() {
    check(
        "Where did Eloise Trent photograph Gail Trent?",
        None,
        false,
        "Eloise Trent photographed Gail Trent beside the gallery.",
        &[
            "Gail Trent photographed Eloise Trent beside the gallery.",
            "Eloise Trent photographed Gail Trent's sculpture beside the gallery.",
            "Eloise Trent planned to photograph Gail Trent beside the gallery.",
            "Eloise Trent photographed Gail Trent on Saturday.",
            "Eloise Trent photographed Gail Trent beside the gallery or at the station.",
        ],
    );
}

#[test]
fn a_reported_identifier_needs_one_readout_between_the_field_and_its_scope() {
    check(
        "Which stock code did the parts register give for the upper hinge?",
        None,
        false,
        "The parts register lists stock code Q-19 for the upper hinge.",
        &[
            "The parts register lists stock code for the upper hinge.",
            "The parts register lists stock code forthcoming for the upper hinge.",
            "The parts register lists stock code Q-19 R-39 for the upper hinge.",
            "The sales register lists stock code Q-19 for the upper hinge.",
            "The parts register lists stock code Q-19 for the lower hinge.",
            "The parts register lists batch code Q-19 for the upper hinge.",
            "The parts register checked stock code Q-19 for the upper hinge.",
            "The parts register should list stock code Q-19 for the upper hinge.",
            "The parts register does not list stock code Q-19 for the upper hinge.",
            "The upper hinge lists stock code Q-19 for the parts register.",
        ],
    );
}

#[test]
fn a_future_location_has_its_own_gap_before_the_matching_circumstance() {
    check(
        "Where will the clerks assemble after training?",
        None,
        false,
        "The clerks will assemble beside the side entrance after training.",
        &[
            "The clerks will assemble after training.",
            "The clerks will assemble after the side entrance.",
            "The clerks will assemble beside the side entrance before training.",
            "The clerks will assemble beside the side entrance after inspection.",
            "The clerks assembled beside the side entrance after training.",
            "The clerks might assemble beside the side entrance after training.",
            "The supervisors will assemble beside the side entrance after training.",
            "The clerks will disperse beside the side entrance after training.",
            "The clerks will assemble beside the side entrance after training if invited.",
        ],
    );
    let source = evidence("The clerks will assemble beside the side entrance after training.", None);
    assert!(!supports("Where will the clerks assemble?", &source, false));
}

#[test]
fn an_implicit_directive_requires_a_generic_audience_and_matching_scope() {
    let quote = "Bring a spare battery for the dawn patrol.";
    check(
        "What should volunteers bring for the dawn patrol?",
        None,
        false,
        quote,
        &[
            "Bring for the dawn patrol.",
            "Bring the usual for the dawn patrol.",
            "Bring a spare battery for the afternoon patrol.",
            "Do not bring a spare battery for the dawn patrol.",
            "Avoid a spare battery for the dawn patrol.",
            "We brought a spare battery for the dawn patrol.",
        ],
    );
    let source = evidence(quote, None);
    for query in [
        "What should Elsa Myers bring for the dawn patrol?",
        "What should I bring for the dawn patrol?",
        "What will volunteers bring for the dawn patrol?",
        "What should volunteers bring?",
    ] {
        assert!(!supports(query, &source, false), "{query:?}");
    }
}

#[test]
fn a_scoped_plan_binds_the_action_object_and_purpose() {
    check(
        "Where does Rina Lake plan to stack the lecterns after rehearsal?",
        None,
        false,
        "Rina Lake intends to stack the lecterns behind the stage after rehearsal.",
        &[
            "Rina Lake intends to stack the chairs behind the stage after rehearsal.",
            "Rina Lake intends to stack the lecterns behind the stage before rehearsal.",
            "Rina Lake will stack the lecterns behind the stage after rehearsal.",
            "Rina Lake intends to stack the lecterns after rehearsal.",
            "Cleo Lake intends to stack the lecterns behind the stage after rehearsal.",
        ],
    );
}
