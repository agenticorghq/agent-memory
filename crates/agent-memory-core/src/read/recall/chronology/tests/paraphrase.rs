use super::*;

#[test]
fn shared_topic_and_actor_must_bind_to_each_occurrence() {
    let query = "What was the order of the mineral scraping and the protective wax on the bronze plaque Rowan Wu is restoring?";
    let now = day(2024, 5, 16);
    let first = event(
        701,
        day(2024, 5, 10),
        "Rowan Wu scraped the mineral off the bronze plaque on May 10.",
    );
    let last = event(
        702,
        day(2024, 5, 14),
        "Rowan Wu applied the protective wax to the bronze plaque on May 14.",
    );
    assert_eq!(
        select(query, now, &[&last, &first]),
        Some(Selection::Observations([first.rid, last.rid]))
    );
    for text in [
        "Rowan Wu scraped the mineral off the plaque cover on May 10 for the bronze plaque.",
        "Rene Wu scraped the mineral off the bronze plaque for Rowan Wu on May 10.",
        "Rowan Wu planned to scrape the mineral off the bronze plaque on May 10.",
        "Rowan Wu scraped the mineral off the aluminum plaque and inspected the bronze plaque on May 10.",
    ] {
        let other = event(703, first.valid_from, text);
        assert_eq!(select(query, now, &[&other, &last]), Some(Selection::Unsupported), "{text}");
    }
}

#[test]
fn a_nominalized_action_keeps_its_object_and_the_requested_direction() {
    let now = day(2024, 5, 18);
    let gauge = event(711, day(2024, 5, 10), "Uma finished calibrating the bridge gauge on May 10.");
    let sensor = event(712, day(2024, 5, 15), "Lee shipped the sensor on May 15.");
    let query = "How many days after Uma finishing calibration of the bridge gauge did Lee ship the sensor?";
    assert_eq!(
        select(query, now, &[&sensor, &gauge]),
        Some(Selection::Pair([gauge.rid, sensor.rid]))
    );
    let reverse = "How many days after Lee shipping the sensor did Uma finish the calibration of the bridge gauge?";
    assert_eq!(select(reverse, now, &[&sensor, &gauge]), Some(Selection::Unsupported));
    for text in [
        "Uma finished calibrating the weather gauge beside the bridge gauge on May 10.",
        "Uma finished calibrating the weather gauge and reviewed the bridge gauge on May 10.",
        "Tarek finished calibrating the bridge gauge for Uma on May 10.",
        "Uma considered calibrating the bridge gauge on May 10.",
    ] {
        let other = event(713, gauge.valid_from, text);
        assert_eq!(select(query, now, &[&sensor, &other]), Some(Selection::Unsupported), "{text}");
    }
}

#[test]
fn relative_occurrence_dates_follow_the_source_clock_and_local_target_role() {
    let now = day(2024, 5, 15);
    let target_time = now - 3 * DAY;
    let mut repaired = event(721, target_time, "Alba mended the hatch two days before yesterday.");
    repaired.recorded_at = now;
    let query = "What did Alba do to the hatch three days ago?";
    assert_eq!(select(query, now, &[&repaired]), Some(Selection::Events(vec![repaired.rid])));
    assert_eq!(
        select("Three days ago, what did Alba do to the hatch?", now, &[&repaired]),
        Some(Selection::Events(vec![repaired.rid]))
    );
    for text in [
        "Alba mended the hatch one day before yesterday.",
        "Alba mended the latch beside the hatch two days before yesterday.",
        "Alba noticed the hatch. Tariq mended it two days before yesterday.",
        "Alba mended the hatch nearly two days before yesterday.",
    ] {
        let mut other = event(722, target_time, text);
        other.recorded_at = now;
        assert_eq!(select(query, now, &[&other]), Some(Selection::Unsupported), "{text}");
    }
    assert_eq!(
        select("What did Alba do to the hatch about three days ago?", now, &[&repaired]),
        Some(Selection::Unsupported)
    );
}

#[test]
fn an_offset_timestamp_must_agree_with_the_utc_occurrence_day() {
    let now = day(2024, 5, 15);
    let (query, text) = (
        "Did I open the turnstile yesterday?",
        "I opened the turnstile at 2024-05-13T23:30:00-03:00.",
    );
    let projected = event(731, now - DAY, text);
    let wrong = event(732, now - 2 * DAY, text);
    assert_eq!(
        select(query, now, &[&projected, &wrong]),
        Some(Selection::Events(vec![projected.rid]))
    );
    assert_eq!(
        select("Did I open the turnstile two days ago?", now, &[&wrong]),
        Some(Selection::Unsupported)
    );
}

#[test]
fn a_numbered_occurrence_and_implicit_actor_must_agree() {
    let now = day(2024, 5, 16);
    let query = "How many days between Eva Stone's recital rehearsal and her first full performance?";
    let rehearsal = event(741, now - 4 * DAY, "Eva Stone completed her recital rehearsal.");
    let performance = event(742, now - DAY, "Eva Stone made it through her first full performance.");
    assert!(matches!(
        select(query, now, &[&rehearsal, &performance]),
        Some(Selection::Observations(_) | Selection::Pair(_))
    ));
    for text in [
        "Eva Stone made it through her second full performance.",
        "Jo Stone made it through her first full performance in front of Eva Stone.",
        "Eva Stone read the schedule for her first full performance.",
    ] {
        let other = event(743, performance.valid_from, text);
        assert_eq!(select(query, now, &[&rehearsal, &other]), Some(Selection::Unsupported), "{text}");
    }
}

#[test]
fn a_passive_completion_keeps_the_site_of_the_outer_verb() {
    let now = day(2024, 6, 8);
    let start = event(771, day(2024, 6, 2), "The band rehearsal was completed at Pine Hall.");
    let end = event(772, day(2024, 6, 5), "The stage cleaning was completed at Pine Hall.");
    let other = event(773, end.valid_from, "The stage cleaning for Pine Hall was completed at Oak Court.");
    let q = "At Pine Hall, which came first, the stage cleaning or the band rehearsal?";
    assert_eq!(select(q, now, &[&end, &start]), Some(Selection::Pair([start.rid, end.rid])));
    assert_eq!(select(q, now, &[&other, &start]), Some(Selection::Unsupported));
}

#[test]
fn a_possessive_project_is_a_frame_for_observations_and_not_a_venue() {
    let now = day(2024, 6, 8);
    let start = event(
        791,
        now - 2 * DAY,
        "Mira Fox removed the cracked dial from the Atlas Lantern clock.",
    );
    let end = event(792, now - DAY, "Mira Fox fitted the replacement dial to the Atlas Lantern clock.");
    let q = "Which came first in Mira Fox's Atlas Lantern project, removing the cracked dial or fitting its replacement?";
    assert_eq!(select(q, now, &[&end, &start]), Some(Selection::Observations([start.rid, end.rid])));
    for other in [
        "Mira Fox fitted the replacement dial to the River Ferry clock.",
        "Max Field fitted the replacement dial to the Atlas Lantern clock.",
    ] {
        let absent = event(793, now - DAY, other);
        assert_eq!(select(q, now, &[&absent, &start]), Some(Selection::Unsupported), "{other}");
    }
}

#[test]
fn a_venue_with_a_noun_suffix_is_not_the_completed_activity() {
    let now = day(2024, 6, 8);
    for venue in ["Stone Terminal", "High Settlement", "West Crossing"] {
        let start = event(781, now - 2 * DAY, &format!("The drum lesson was completed at {venue}."));
        let end = event(782, now - DAY, &format!("The puppet show was completed at {venue}."));
        let other = event(783, now - DAY, &format!("The puppet show was completed at East Hall for {venue}."));
        let q = format!("At {venue}, which came first, the drum lesson or the puppet show?");
        assert_eq!(
            select(&q, now, &[&end, &start]),
            Some(Selection::Pair([start.rid, end.rid])),
            "{venue}"
        );
        assert_eq!(select(&q, now, &[&other, &start]), Some(Selection::Unsupported), "{venue}");
    }
}

#[test]
fn a_shared_location_and_result_clause_keep_the_occurrence_local() {
    let now = day(2024, 6, 8);
    let sign = event(
        751,
        day(2024, 6, 2),
        "At Cedar Annex, Mira Sen signed the pressure inspection on June 2, clearing the line for restart.",
    );
    let dispatch = event(752, day(2024, 6, 5), "Lee Orr dispatched the crate in Cedar Annex on June 5.");
    let query = "At Cedar Annex, how many days between Mira Sen's signing of the pressure inspection and Lee Orr's dispatch of the crate?";
    assert_eq!(
        select(query, now, &[&dispatch, &sign]),
        Some(Selection::Pair([sign.rid, dispatch.rid]))
    );
    let offset_text =
        "At Cedar Annex, Mira Sen signed the pressure inspection at 2024-06-01T23:30:00-03:00, clearing the line for restart.";
    let offset = event(755, sign.valid_from, offset_text);
    let wrong_day = event(756, sign.valid_from - DAY, offset_text);
    assert_eq!(
        select(query, now, &[&dispatch, &offset]),
        Some(Selection::Pair([offset.rid, dispatch.rid]))
    );
    assert!(!matches!(select(query, now, &[&dispatch, &wrong_day]), Some(Selection::Pair(_))));
    assert_eq!(select(query, now, &[&sign]), Some(Selection::Unsupported));
    for text in [
        "Mira Sen signed the pressure inspection for Cedar Annex on June 2.",
        "Lee Orr signed the pressure inspection for Mira Sen at Cedar Annex on June 2.",
        "Mira Sen signed the pressure inspection form at Cedar Annex on June 2.",
    ] {
        let other = event(753, sign.valid_from, text);
        assert_eq!(select(query, now, &[&dispatch, &other]), Some(Selection::Unsupported), "{text}");
    }
    for text in [
        "At Cedar Annex, Mira Sen signed the pressure inspection, clearing the line for restart on June 2.",
        "On June 2, the log says that Mira Sen signed the pressure inspection at Cedar Annex.",
    ] {
        let other = event(754, sign.valid_from, text);
        assert!(
            !matches!(select(query, now, &[&dispatch, &other]), Some(Selection::Pair(_))),
            "{text}"
        );
    }
}

#[test]
fn reversing_actor_and_object_names_two_distinct_occurrences() {
    let now = day(2024, 6, 8);
    let first = event(761, day(2024, 6, 2), "Aria Chen photographed Ben Malik on June 2.");
    let last = event(762, day(2024, 6, 5), "Aria Chen was photographed by Ben Malik on June 5.");
    let query = "How many days between Aria Chen's photographing of Ben Malik and Ben Malik's photographing of Aria Chen?";
    assert_eq!(select(query, now, &[&last, &first]), Some(Selection::Pair([first.rid, last.rid])));
    assert_eq!(select(query, now, &[&first]), Some(Selection::Unsupported));
    for text in [
        "Aria Chen photographed Ben Malik on June 5.",
        "Ben Malik photographed an assistant for Aria Chen on June 5.",
    ] {
        let other = event(763, last.valid_from, text);
        assert_eq!(select(query, now, &[&first, &other]), Some(Selection::Unsupported), "{text}");
    }
}

#[test]
fn an_explicitly_occurring_nominal_subject_can_prove_a_verbal_request() {
    let now = day(2024, 5, 18);
    let sensor = event(771, day(2024, 5, 15), "Lee shipped the sensor on May 15.");
    let query = "How many days between Uma certifying the bridge gauge and Lee shipping the sensor?";
    let gauge = event(
        772,
        day(2024, 5, 10),
        "The certification of the bridge gauge by Uma took place on May 10.",
    );
    assert_eq!(
        select(query, now, &[&sensor, &gauge]),
        Some(Selection::Pair([gauge.rid, sensor.rid]))
    );
    let nominal_query = "How many days between the certification of the bridge gauge by Uma and Lee shipping the sensor?";
    let verbal = event(774, gauge.valid_from, "Uma certified the bridge gauge on May 10.");
    assert_eq!(
        select(nominal_query, now, &[&sensor, &verbal]),
        Some(Selection::Pair([verbal.rid, sensor.rid]))
    );
    for text in [
        "The review of the certification of the bridge gauge by Uma took place on May 10.",
        "The certification of the bridge gauge by Uma was scheduled for May 10.",
        "The certification of the bridge gauge by Uma was recorded on May 10.",
    ] {
        let other = event(773, gauge.valid_from, text);
        assert_eq!(select(query, now, &[&sensor, &other]), Some(Selection::Unsupported), "{text}");
    }
}

#[test]
fn coordinated_modifiers_and_irregular_install_verbs_resolve_pairs_and_day_lookups() {
    let d1 = day(2024, 5, 5);
    let d2 = day(2024, 5, 10);
    let now = d2 + DAY;
    let draft = event(
        501,
        d1,
        "On May 5, 2024, Gareth Okafor published a draft machine lineup for the spring doubles tournament.",
    );
    let final_ev = event(
        502,
        d2,
        "Gareth Okafor confirmed and published the final machine lineup for the spring doubles tournament on May 10, 2024.",
    );
    let wrong_season = event(
        505,
        d2,
        "Gareth Okafor published the final machine lineup for the autumn doubles tournament on May 10, 2024.",
    );
    let planned_final = event(
        506,
        d2,
        "Gareth Okafor planned to publish the final machine lineup for the spring doubles tournament on May 10, 2024.",
    );
    let order_q = "What was the publication order of Gareth Okafor's draft and final spring doubles machine lineups?";
    let interval_q = "How many days separated Gareth Okafor publishing the draft and final spring doubles machine lineups?";
    let day_q = "What did Gareth Okafor publish yesterday for the spring doubles tournament?";
    assert_eq!(
        select(order_q, now, &[&final_ev, &draft]),
        Some(Selection::Observations([draft.rid, final_ev.rid]))
    );
    assert_eq!(
        select(interval_q, now, &[&final_ev, &draft]),
        Some(Selection::Observations([draft.rid, final_ev.rid]))
    );
    assert_eq!(
        select(day_q, now, &[&final_ev, &draft]),
        Some(Selection::Events(vec![final_ev.rid]))
    );
    for bad in [&wrong_season, &planned_final] {
        assert_eq!(select(order_q, now, &[bad, &draft]), Some(Selection::Unsupported));
        assert_eq!(select(interval_q, now, &[bad, &draft]), Some(Selection::Unsupported));
    }
    assert_eq!(select(day_q, now, &[&draft]), Some(Selection::Unsupported));

    let measured = event(
        503,
        d1,
        "On May 5, 2024, Silas Benning measured the west lobby doorway for a new entrance mat.",
    );
    let laid = event(
        504,
        d2,
        "Silas Benning laid the new entrance mat at the west lobby doorway on May 10, 2024.",
    );
    let other_actor = event(
        507,
        d2,
        "Maren Cole laid the new entrance mat at the west lobby doorway on May 10, 2024.",
    );
    let other_door = event(
        508,
        d2,
        "Silas Benning laid the new entrance mat at the east lobby doorway on May 10, 2024.",
    );
    let s_order = "Put Silas Benning's west lobby doorway measurement and entrance mat installation in date order.";
    let s_interval = "How many days passed between Silas Benning measuring the west lobby doorway and laying the new entrance mat?";
    let s_day = "What did Silas Benning install at the west lobby doorway yesterday?";
    assert_eq!(
        select(s_order, now, &[&laid, &measured]),
        Some(Selection::Pair([measured.rid, laid.rid]))
    );
    assert_eq!(
        select(s_interval, now, &[&laid, &measured]),
        Some(Selection::Pair([measured.rid, laid.rid]))
    );
    assert_eq!(select(s_day, now, &[&laid, &measured]), Some(Selection::Events(vec![laid.rid])));
    assert_eq!(select(s_order, now, &[&other_actor, &measured]), Some(Selection::Unsupported));
    assert_eq!(select(s_interval, now, &[&other_actor, &measured]), Some(Selection::Unsupported));
    assert_eq!(select(s_day, now, &[&other_door, &measured]), Some(Selection::Unsupported));
    assert_eq!(select(s_day, now, &[&other_actor, &measured]), Some(Selection::Unsupported));

    // Colon headings with leading scope ("Closing note for X, May 14, 2024:") & milestone verbs
    let h1 = event(
        511,
        d1,
        "May 5, 2024 — Romy Calder recorded the guide narration for the Canal Houses screening.",
    );
    let h2 = event(
        512,
        d2,
        "Closing note for Canal Houses, May 10, 2024: Romy Calder listened through the audio description with the film and approved the final mix.",
    );
    let h_wrong_date = event(
        513,
        d2,
        "Closing note for Canal Houses, around May 10, 2024: Romy Calder approved the final mix.",
    );
    assert_eq!(
        select(
            "For Canal Houses, which came first for Romy Calder, recording the guide narration or approving the final mix?",
            now,
            &[&h2, &h1]
        ),
        Some(Selection::Pair([h1.rid, h2.rid]))
    );
    assert_eq!(
        select("What did Romy Calder sign off on for Canal Houses yesterday?", now, &[&h2, &h1]),
        Some(Selection::Events(vec![h2.rid]))
    );
    assert_eq!(
        select(
            "What did Romy Calder sign off on for Canal Houses yesterday?",
            now,
            &[&h_wrong_date, &h1]
        ),
        Some(Selection::Unsupported)
    );

    let m_asm = event(514, d2, "Tomas Varela assembled the frame for the lighthouse set on May 10, 2024.");
    assert_eq!(
        select("What did Tomas Varela complete yesterday on the lighthouse set?", now, &[&m_asm]),
        Some(Selection::Events(vec![m_asm.rid]))
    );
}
