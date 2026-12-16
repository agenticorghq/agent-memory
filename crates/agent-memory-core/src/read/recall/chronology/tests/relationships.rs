use super::*;

#[test]
fn dated_headings_apply_to_the_local_occurrences() {
    let start = day(2024, 8, 3);
    let end = day(2024, 8, 7);
    let now = end + DAY;
    let first = event(
        801,
        start,
        "2024-08-03 — Priya Rao checked the packing list and dispatched the motor.",
    );
    let last = event(802, end, "August 7 was the day that Leo Holt installed the motor.");
    let query = "How many days between Priya Rao sending the motor and Leo Holt mounting it?";
    assert_eq!(select(query, now, &[&last, &first]), Some(Selection::Pair([first.rid, last.rid])));
    for text in [
        "2024-08-03 — Priya Rao checked the packing list and later dispatched the motor.",
        "2024-08-03 — Priya Rao checked the packing list; the motor was dispatched.",
        "2024-08-03 — Priya Rao checked the packing list and Hana dispatched the motor.",
        "2024-08-03 — Priya Rao checked the packing list and they dispatched the motor.",
        "2024-08-02 — Priya Rao dispatched the motor.",
        "August 3 or August 4 — Priya Rao dispatched the motor.",
        "2024-08-03 — Priya Rao planned to dispatch the motor.",
    ] {
        let other = event(803, start, text);
        assert!(!matches!(select(query, now, &[&other, &last]), Some(Selection::Pair(_))), "{text}");
    }
}

#[test]
fn a_framed_comparison_binds_its_actor_and_checks_both_dates() {
    let start = day(2024, 8, 3);
    let end = day(2024, 8, 7);
    let now = end + DAY;
    let first = event(811, start, "2024-08-03 — Casey Wu tested the cable for West Hall.");
    let last = event(812, end, "August 7 was the day Casey Wu installed the cable for West Hall.");
    let query = "For West Hall, which came first for Casey Wu, testing the cable or installing it?";
    assert_eq!(select(query, now, &[&first, &last]), Some(Selection::Pair([first.rid, last.rid])));
    for text in [
        "Leo Holt installed the cable for Casey Wu at West Hall on August 7.",
        "Casey Wu installed the cable for East Hall on August 7.",
        "Casey Wu installed the switch for West Hall on August 7.",
        "Casey Wu planned to install the cable for West Hall on August 7.",
    ] {
        let other = event(813, end, text);
        assert_eq!(select(query, now, &[&first, &other]), Some(Selection::Unsupported), "{text}");
    }
    let other = event(814, end - DAY, "Casey Wu installed the cable for West Hall on August 6.");
    assert_eq!(select(query, now, &[&first, &last, &other]), Some(Selection::Unsupported));
}

#[test]
fn a_directional_argument_cannot_be_filled_by_the_opposite_role() {
    let start = day(2024, 8, 3);
    let end = day(2024, 8, 7);
    let now = end + DAY;
    let first = event(821, start, "Iris prepared the packet on August 3.");
    let last = event(822, end, "Iris dispatched the packet from East Hall to West Hall on August 7.");
    let query = "How many days between Iris preparing the packet and sending it to West Hall?";
    assert_eq!(select(query, now, &[&first, &last]), Some(Selection::Pair([first.rid, last.rid])));
    for text in [
        "Iris dispatched the packet from West Hall to East Hall on August 7.",
        "Iris dispatched the packet to East Hall for West Hall on August 7.",
        "Iris dispatched the packet from West Hall on August 7.",
    ] {
        let other = event(823, end, text);
        assert_eq!(select(query, now, &[&first, &other]), Some(Selection::Unsupported), "{text}");
    }
}

#[test]
fn a_day_lookup_binds_approval_to_its_actor_and_subject() {
    let date = day(2024, 8, 7);
    let now = date + DAY;
    let proof = event(831, date, "August 7 was the day that Mara Kim approved the budget for West Hall.");
    let query = "What did Mara Kim sign off on for West Hall yesterday?";
    assert_eq!(select(query, now, &[&proof]), Some(Selection::Events(vec![proof.rid])));
    for text in [
        "East Hall approved the budget for West Hall on Mara Kim's behalf on August 7.",
        "Mara Kim signed the attendance sheet for West Hall on August 7.",
        "Mara Kim was scheduled to approve the budget for West Hall on August 7.",
        "Mara Kim approved the budget for West Hall on August 6.",
        "On August 7, the log says that Mara Kim approved the budget for West Hall.",
    ] {
        let other = event(832, date, text);
        assert_eq!(select(query, now, &[&other]), Some(Selection::Unsupported), "{text}");
    }
    let denied = event(833, date, "Mara Kim did not approve the budget for West Hall on August 7.");
    assert_eq!(select(query, now, &[&proof, &denied]), Some(Selection::Unsupported));
    let prior = event(834, date - DAY, "Mara Kim did not approve the budget for West Hall on August 6.");
    assert_eq!(select(query, now, &[&proof, &prior]), Some(Selection::Events(vec![proof.rid])));
    assert_eq!(
        select("What did Mara Kim sign off on for West Hall yesterday or today?", now, &[&proof]),
        Some(Selection::Unsupported)
    );
}

#[test]
fn a_day_lookup_binds_the_named_object_to_the_local_occurrence() {
    let date = day(2024, 8, 7);
    let proof = event(841, date, "Mara Kim calibrated the bench gauge on August 7.");
    let distractor = event(842, date, "Mara Kim calibrated the door sensor for the bench gauge on August 7.");
    let query = "What did Mara Kim do with the bench gauge yesterday?";
    assert_eq!(
        select(query, date + DAY, &[&distractor, &proof]),
        Some(Selection::Events(vec![proof.rid]))
    );
    assert_eq!(select(query, date + DAY, &[&distractor]), Some(Selection::Unsupported));
}

#[test]
fn completed_activities_share_a_location_in_a_duration_question() {
    let a = day(2024, 4, 4);
    let b = day(2024, 4, 14);
    let first = event(920, a, "The drain cleaning was completed at Harbor Square.");
    let last = event(921, b, "The safety test was completed at Harbor Square.");
    let q = "How many calendar days separated the drain cleaning and the safety test at Harbor Square?";
    assert_eq!(select(q, b + DAY, &[&first, &last]), Some(Selection::Pair([first.rid, last.rid])));
}
#[test]
fn a_particle_in_a_question_names_the_action_and_leaves_the_object_open() {
    let then = day(2024, 4, 14);
    let source = "Alma Holt put up the diversion boards along the route from the library to the station on 2024-04-14.";
    let q = "What did Alma Holt put up on the route from the library to the station yesterday?";
    let lookup = |text: &str| select(q, then + DAY, &[&event(924, then, text)]);
    assert_eq!(lookup(source), Some(Selection::Events(vec![MemRid(924)])));
    for changed in [
        source.replace("Alma", "Don"),
        source.replace("put up", "took down"),
        source.replace("put up", "put away"),
        source.replace("from the library to the station", "from the station to the library"),
    ] {
        assert_eq!(lookup(&changed), Some(Selection::Unsupported), "{changed}");
    }
}
#[test]
fn removal_can_name_the_surface_when_no_other_origin_is_stated() {
    let a = day(2024, 4, 4);
    let b = day(2024, 4, 14);
    let first = "Eve Hart took down the old signs on the east workshop wall on April 4.";
    let last = event(931, b, "On April 14, Eve Hart installed the new signs on the east workshop wall.");
    let q = "How many days between Eve Hart taking the old signs off the east wall and installing the new ones?";
    let lookup = |text: &str| select(q, b + DAY, &[&event(930, a, text), &last]);
    assert_eq!(lookup(first), Some(Selection::Pair([MemRid(930), MemRid(931)])));
    assert_eq!(lookup(&first.replace("east", "west")), Some(Selection::Unsupported));
    assert_eq!(
        lookup(&first.replace("signs on", "signs from the west wall on")),
        Some(Selection::Unsupported)
    );
}
#[test]
fn labels_in_ordering_questions_can_name_a_test_and_a_sign_off() {
    let a = day(2024, 4, 4);
    let b = day(2024, 4, 14);
    let first = event(940, a, "Kai Ross recorded the ambient effects for the River Dawn show on April 4.");
    let last = event(
        941,
        b,
        "On April 14, Kai Ross signed off on the final broadcast mix of the River Dawn show.",
    );
    let query = "For River Dawn, place Kai Ross's ambient recording and final mix sign-off in chronological order.";
    assert_eq!(
        select(query, b + DAY, &[&first, &last]),
        Some(Selection::Observations([first.rid, last.rid]))
    );
}
#[test]
fn location_and_test_label_can_scope_both_endpoints() {
    let a = day(2024, 4, 4);
    let b = day(2024, 4, 14);
    let first = event(
        942,
        a,
        "Lei Kim installed the portable beacon at Lake Harbor for the winter exercise on April 4.",
    );
    let last = event(
        943,
        b,
        "On April 14 Lei Kim completed the crew's radio coverage test of the Lake Harbor beacon.",
    );
    let query = "Give the order of the installation and the radio coverage test for Lei Kim's Lake Harbor beacon.";
    assert_eq!(
        select(query, b + DAY, &[&first, &last]),
        Some(Selection::Observations([first.rid, last.rid]))
    );
}
