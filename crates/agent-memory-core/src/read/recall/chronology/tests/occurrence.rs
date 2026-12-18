//! Tests for the action, its date and the local witness.

use super::*;

#[test]
fn paraphrased_and_elided_actions_can_use_their_own_explicit_dates() {
    let now = day(2024, 6, 12);
    let repair = event(501, day(2024, 6, 4), "On June 4, 2024, Marin mended the cracked lens.");
    let dispatch = event(502, day(2024, 6, 8), "Marin dispatched the cracked lens on 2024-06-08.");
    let unrelated = event(503, dispatch.valid_from, "Bela shipped the cracked lens on 2024-06-08.");
    let query = "How many calendar days elapsed after Marin fixing the cracked lens before dispatching it?";
    assert_eq!(
        select(query, now, &[&dispatch, &repair, &unrelated]),
        Some(Selection::Pair([repair.rid, dispatch.rid]))
    );
    assert_eq!(select(query, now, &[&repair, &unrelated]), Some(Selection::Unsupported));
    assert_eq!(
        select(
            "How many days after Marin dispatching the cracked lens did she fix it?",
            now,
            &[&dispatch, &repair]
        ),
        Some(Selection::Unsupported)
    );
}

#[test]
fn a_date_must_attach_to_the_action_and_agree_with_the_projected_day() {
    let now = day(2024, 6, 12);
    let disassembly = event(511, day(2024, 6, 8), "I removed the shelter on June 8.");
    let query = "How many days passed between installing the shelter and removing it?";
    for text in [
        "I installed the shelter on June 3.",
        "According to the log, I installed the shelter on June 3.",
        "The log confirms that I installed the shelter on June 3.",
    ] {
        let installation = event(512, day(2024, 6, 3), text);
        assert_eq!(
            select(query, now, &[&disassembly, &installation]),
            Some(Selection::Pair([installation.rid, disassembly.rid])),
            "{text}"
        );
    }
    for text in [
        "On June 3, the log says that I installed the shelter.",
        "In the notice published on June 3, I installed the shelter.",
        "I installed the shelter after the storm on June 3.",
        "I installed the shelter because the storm hit on June 3.",
        "I installed the shelter built on June 3.",
        "I installed the shelter around June 3.",
        "I installed the shelter on June 2.",
        "I installed the shelter on June 3 or June 4.",
    ] {
        let report = event(513, day(2024, 6, 3), text);
        assert!(
            matches!(
                select(query, now, &[&disassembly, &report]),
                Some(Selection::Observations(_) | Selection::Unsupported)
            ),
            "{text}"
        );
    }
}

#[test]
fn repeated_actions_in_one_row_still_ambiguate_the_event_endpoint() {
    let now = day(2024, 6, 12);
    let returns = event(
        530,
        day(2024, 6, 8),
        "Eli returned the parcel on June 8 and returned the parcel on June 10.",
    );
    let sent = event(531, day(2024, 6, 3), "Eli mailed the parcel on June 3.");
    assert_eq!(
        select(
            "How many days between mailing the parcel and returning it?",
            now,
            &[&sent, &returns]
        ),
        Some(Selection::Unsupported)
    );
}

#[test]
fn dated_compound_completion_needs_a_matching_finished_action() {
    let now = day(2024, 9, 8);
    let end = event(601, day(2024, 9, 7), "On September 7, Lee replaced the brass hinges herself.");
    let done = event(602, day(2024, 9, 2), "Lee finished welding the door on September 2.");
    let query = "How many days between Lee finishing the weldwork and replacing the brass hinges?";
    assert_eq!(select(query, now, &[&end, &done]), Some(Selection::Pair([done.rid, end.rid])));
    for text in [
        "Ray finished welding the door on September 2.",
        "Lee began welding the door on September 2.",
        "Lee finished welding the door around September 2.",
    ] {
        let other = event(603, done.valid_from, text);
        assert!(!matches!(select(query, now, &[&other, &end]), Some(Selection::Pair(_))), "{text}");
    }
}

#[test]
fn completed_work_in_a_window_keeps_the_actor_and_topic_together() {
    let done = event(611, -DAY, "Neri installed the fans in the loft.");
    let visitor = event(612, -DAY, "Paz visited Neri in the loft.");
    let split = event(613, -DAY, "Neri repaired the stairs and Paz repainted the loft.");
    let plan = event(614, -DAY, "Neri planned to install the fans in the loft.");
    let query = "What did Neri get done in the loft yesterday?";
    assert_eq!(
        select(query, 0, &[&visitor, &split, &plan, &done]),
        Some(Selection::Events(vec![done.rid]))
    );
}

#[test]
fn named_window_keeps_completed_activity_labels_distinct_from_reports() {
    let query = "Did Aspen Hall have its boiler inspection yesterday?";
    let done = event(539, DAY, "The boiler inspection was completed at Aspen Hall.");
    assert_eq!(select(query, 2 * DAY, &[&done]), Some(Selection::Events(vec![done.rid])));
    for text in [
        "Aspen Hall read the boiler inspection report.",
        "The boiler inspection report was completed at Aspen Hall.",
        "The boiler inspection was proposed at Aspen Hall.",
    ] {
        let report = event(540, DAY, text);
        assert_eq!(select(query, 2 * DAY, &[&report]), Some(Selection::Unsupported), "{text}");
    }
}

#[test]
fn a_counted_day_offset_is_a_single_day_window() {
    let now = day(2024, 6, 8);
    let older = event(521, day(2024, 6, 5), "The pilots tested the radios.");
    let wanted = event(522, day(2024, 6, 6), "The pilots flew the aircraft.");
    let newer = event(523, day(2024, 6, 7), "The pilots parked the aircraft.");
    for query in ["What happened two days before today?", "What happened one day before yesterday?"] {
        assert_eq!(
            select(query, now, &[&older, &newer, &wanted]),
            Some(Selection::Events(vec![wanted.rid])),
            "{query}"
        );
    }
    for query in [
        "What happened about two days before today?",
        "What happened two days before today or yesterday?",
        "What happened two days before today or on June 4?",
        "What happened on Tuesday or two days before today?",
    ] {
        assert_eq!(
            select(query, now, &[&older, &newer, &wanted]),
            Some(Selection::Unsupported),
            "{query}"
        );
    }
}
