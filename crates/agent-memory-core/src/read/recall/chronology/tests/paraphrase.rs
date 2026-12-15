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
