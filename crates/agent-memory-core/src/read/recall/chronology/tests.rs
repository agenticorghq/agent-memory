use agent_memory_proto::time::days_from_civil;

use super::*;
use crate::model::{
    enums::{Authority, Sensitivity, Stage, Status, StoredKind, Tier, Trust},
    memory::{Appraisal, Origin},
};
use crate::ports::Uuid;

fn day(year: i64, month: u32, day: u32) -> i64 {
    days_from_civil(year, month, day) * DAY
}

fn event(rid: u64, date: i64, text: &str) -> Memory {
    Memory {
        rid: MemRid(rid),
        id: Uuid([0; 16]),
        r#ref: String::new(),
        authority: Authority::Fact,
        stored_kind: StoredKind::Experience,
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
        valid_from: date,
        valid_to: None,
        recorded_at: date + DAY,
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
fn leap_day_window_uses_the_effective_clock_and_valid_from() {
    let early = event(90, day(2024, 2, 28), "Jordan mixed dye at the workshop.");
    let leap = event(37, day(2024, 2, 29), "Jordan dyed the fabric at the workshop.");
    let later = event(2, day(2024, 3, 1), "Jordan rinsed the fabric.");
    let rows = [&later, &leap, &early];
    let want = Some(Selection::Events(vec![leap.rid]));
    for query in [
        "What did Jordan do yesterday?",
        "Which activity did Jordan do one day ago at the workshop?",
        "What happened on 2024-02-29?",
        "What happened on February 29, 2024?",
        "What took place on Thursday?",
    ] {
        assert_eq!(select(query, later.valid_from, &rows), want, "{query}");
    }
    assert_eq!(
        select("What happened yesterday?", leap.valid_from, &rows),
        Some(Selection::Events(vec![early.rid]))
    );
    assert_eq!(
        select("What happened the day before yesterday?", later.valid_from, &rows),
        Some(Selection::Events(vec![early.rid]))
    );
    assert_eq!(
        select("What happened on 2024-02-30?", later.valid_from, &rows),
        Some(Selection::Unsupported)
    );
    assert_eq!(
        select("What happened on 03/02/2024?", later.valid_from + 5 * DAY, &rows),
        Some(Selection::Unsupported)
    );
}

#[test]
fn ranges_are_chronological_and_exclude_future_state_and_plans() {
    let first = event(30, day(2024, 2, 28), "We built a weather station.");
    let second = event(2, day(2024, 2, 29), "We sent the readings.");
    let future = event(3, day(2024, 3, 1) + 1, "We filed the report.");
    let earlier = event(4, day(2024, 2, 27), "We bought a sensor.");
    let mut state = event(5, day(2024, 2, 29), "The sensor is in the cupboard.");
    state.stored_kind = StoredKind::World;
    let plan = event(6, day(2024, 2, 29), "We planned to visit the station.");
    let rows = [&future, &second, &earlier, &plan, &first, &state];
    let now = day(2024, 3, 1);
    for query in [
        "What happened between February 28 and March 1?",
        "What events happened from 2024-02-28 through 2024-03-01?",
        "What happened since February 28?",
    ] {
        assert_eq!(
            select(query, now, &rows),
            Some(Selection::Events(vec![first.rid, second.rid])),
            "{query}"
        );
    }
    assert_eq!(
        select("What happened before February 29?", now, &rows),
        Some(Selection::Events(vec![earlier.rid, first.rid]))
    );
    assert_eq!(
        select("What happened after February 28?", now, &rows),
        Some(Selection::Events(vec![second.rid]))
    );
}

#[test]
fn pair_endpoints_each_need_direct_evidence() {
    let purchase = event(15, day(2024, 2, 28), "We bought the radio.");
    let repair = event(1, day(2024, 3, 1), "We repaired the radio after the purchase.");
    let unrelated = event(3, day(2024, 3, 2), "We repaired the generator and tested it.");
    let negated = event(4, day(2024, 3, 2), "We did not repair the radio.");
    let now = day(2024, 3, 5);
    for query in [
        "How many days elapsed between repairing the radio and buying the radio?",
        "Which came first: buying the radio or repairing it?",
        "Did we buy the radio before or after repairing it?",
        "Did we buy the radio earlier than repairing it?",
        "How many days after buying the radio did we repair the radio?",
    ] {
        assert_eq!(
            select(query, now, &[&unrelated, &repair, &purchase, &negated]),
            Some(Selection::Pair([purchase.rid, repair.rid])),
            "{query}"
        );
    }
    for query in [
        "How many days passed between buying the radio and repairing the radio?",
        "How many days elapsed between buying the radio and what?",
    ] {
        assert_eq!(
            select(query, now, &[&purchase, &unrelated, &negated]),
            Some(Selection::Unsupported),
            "{query}"
        );
    }
    assert_eq!(
        select(
            "How many business days between buying and repairing the radio?",
            now,
            &[&purchase, &repair]
        ),
        Some(Selection::Unsupported)
    );
    assert_eq!(
        select("How many hours between buying and repairing the radio?", now, &[&purchase, &repair]),
        Some(Selection::Unsupported)
    );
}

#[test]
fn a_milestone_can_use_an_outcome_in_the_source() {
    let done = event(3, -DAY, "Casey signed off on the exhibit at the archive.");
    let activity = event(4, -DAY, "Casey discussed the exhibit with a curator.");
    let query = "Which exhibit milestone did Casey finish yesterday?";
    assert_eq!(select(query, 0, &[&activity, &done]), Some(Selection::Events(vec![done.rid])));
    assert_eq!(select(query, 0, &[&activity]), Some(Selection::Unsupported));
}

#[test]
fn standalone_reference_to_a_shared_object_still_needs_that_object() {
    let paint = event(2, DAY, "I painted the wall.");
    let sand = event(9, 0, "I sanded the wall.");
    let mistake = event(1, -DAY, "I sanded the deck.");
    let query = "How long between sanding and painting the wall?";
    assert_eq!(
        select(query, DAY, &[&paint, &mistake, &sand]),
        Some(Selection::Pair([sand.rid, paint.rid]))
    );
    assert_eq!(select(query, DAY, &[&paint, &mistake]), Some(Selection::Unsupported));

    let delivered = event(13, DAY, "I delivered the telescope.");
    let assembled = event(14, 0, "I assembled the telescope.");
    let unrelated = event(3, DAY, "I delivered the cabinet.");
    let query = "How many days between assembling the telescope and its delivery?";
    assert_eq!(
        select(query, DAY, &[&delivered, &unrelated, &assembled]),
        Some(Selection::Pair([assembled.rid, delivered.rid]))
    );
    assert_eq!(select(query, DAY, &[&unrelated, &assembled]), Some(Selection::Unsupported));
}

#[test]
fn ambiguous_and_identical_endpoints_do_not_produce_a_pair() {
    let start = event(5, 0, "We started the motor.");
    let started_again = event(6, DAY, "We started the motor.");
    let end = event(4, 2 * DAY, "We stopped the motor.");
    let query = "How many days between starting the motor and stopping the motor?";
    assert_eq!(
        select(query, 2 * DAY, &[&start, &started_again, &end]),
        Some(Selection::Unsupported)
    );
    let single = event(1, 0, "We started and stopped the motor.");
    assert_eq!(select(query, DAY, &[&single]), Some(Selection::Unsupported));
}

#[test]
fn equal_instants_have_a_stable_pair_and_zero_calendar_days() {
    let built = event(8, -1, "We built the sensor.");
    let tested = event(4, -1, "We tested the sensor.");
    let query = "Did we build the sensor before testing the sensor?";
    assert_eq!(select(query, 0, &[&built, &tested]), Some(Selection::Pair([tested.rid, built.rid])));
    assert_eq!(elapsed_days(built.valid_from, tested.valid_from), 0);
    assert_eq!(elapsed_days(-1, -DAY), 0);
    assert_eq!(elapsed_days(0, -1), 1);
    assert_eq!(elapsed_days(day(2024, 2, 28), day(2024, 3, 1)), 2);
}

#[test]
fn other_retrieval_intents_are_neutral() {
    let e = event(2, -DAY, "Ana returned the library book.");
    for query in [
        "Where did Ana live two years ago?",
        "What is Ana's first name, Ana or Anita?",
        "Remind me what to pay tomorrow",
        "Why did the power go out yesterday?",
        "Who supervised Ana's instructor before the relocation?",
        "yesterday book history",
        "For how many days was the sensor broken?",
        "How many weeks has the market been closed?",
        "What did Ana say about the library yesterday?",
        "What is the gap between the shelf and the wall?",
    ] {
        assert_eq!(select(query, 0, &[&e]), None, "{query}");
    }
}

#[test]
fn dated_lookup_forms_require_the_requested_event() {
    let now = day(2024, 3, 1);
    let earlier = event(2, now - 2 * DAY, "The band held its rehearsal at the hall.");
    let target = event(3, now - DAY, "The band rehearsal took place at the hall.");
    let unrelated = event(4, now - DAY, "The band held a fundraiser at the hall.");
    for query in [
        "Did the band have its rehearsal yesterday?",
        "On 2024-02-29, was there a band rehearsal at the hall?",
        "Can you find yesterday's band rehearsal at the hall?",
        "Looking back at yesterday only, do we have a record of the rehearsal at the hall?",
        "Was the band rehearsal held the day before today?",
        "I'd like the rehearsal entry for the band dated 2024-02-29. Is there one?",
        "What is the record of the band rehearsal from yesterday?",
    ] {
        assert_eq!(
            select(query, now, &[&earlier, &target, &unrelated]),
            Some(Selection::Events(vec![target.rid])),
            "{query}"
        );
        assert_eq!(select(query, now, &[&earlier, &unrelated]), Some(Selection::Unsupported), "{query}");
    }
}

#[test]
fn compare_two_explicit_events_across_common_question_forms() {
    let feast = event(3, -DAY, "The orchard festival hosted a feast.");
    let ceremony = event(9, -2 * DAY, "The orchard festival opened with a ceremony.");
    let decoy = event(1, -3 * DAY, "The orchard festival held a parade.");
    for query in [
        "Between the orchard festival's opening ceremony and feast, which was the earlier event?",
        "Can you order the orchard festival's feast and opening ceremony from earliest to latest?",
        "There was an opening ceremony and a feast at the orchard festival. How many days lay between those dates?",
        "I have the feast and the opening ceremony in my notes for the orchard festival. In what order did they occur?",
        "The ceremony opened the orchard festival. The orchard festival hosted a feast. How many days fell between those events?",
        "By the time the orchard festival hosted a feast, had it already opened with a ceremony?",
    ] {
        assert_eq!(
            select(query, 0, &[&feast, &decoy, &ceremony]),
            Some(Selection::Pair([ceremony.rid, feast.rid])),
            "{query}"
        );
        assert_eq!(select(query, 0, &[&decoy, &feast]), Some(Selection::Unsupported), "{query}");
    }
}

#[test]
fn action_paraphrases_require_affirmative_and_discriminating_evidence() {
    let repair = event(11, -4 * DAY, "Riley repaired the telescope.");
    let dispatch = event(3, -DAY, "Riley dispatched the lens.");
    let another_repair = event(1, -3 * DAY, "Riley repaired the telescope again.");
    let wrong_action = event(4, -4 * DAY, "Riley inspected the telescope.");
    let wrong_object = event(5, -4 * DAY, "Riley repaired the spotlight.");
    let wrong_actor = event(6, -4 * DAY, "Morgan repaired the telescope.");
    let mixed = event(20, -4 * DAY, "Riley repaired the radio and inspected the telescope.");
    let attribution = event(21, -4 * DAY, "Riley took notes while Morgan repaired the telescope.");
    let plan = event(7, -4 * DAY, "Riley expected to repair the telescope.");
    let denied = event(8, -4 * DAY, "Riley hadn't repaired the telescope.");
    let mention = event(9, -4 * DAY, "Riley photographed the freshly repaired telescope.");
    let future = event(10, DAY, "Riley repaired the telescope.");
    let query = "How many days passed between Riley mending the telescope and Riley sending the lens?";
    assert_eq!(
        select(
            query,
            0,
            &[
                &dispatch,
                &wrong_action,
                &repair,
                &wrong_object,
                &wrong_actor,
                &mixed,
                &attribution,
                &plan,
                &mention,
                &future
            ],
        ),
        Some(Selection::Observations([repair.rid, dispatch.rid]))
    );
    for distractor in [
        &wrong_action,
        &wrong_object,
        &wrong_actor,
        &mixed,
        &attribution,
        &plan,
        &denied,
        &mention,
        &future,
    ] {
        assert_eq!(
            select(query, 0, &[&dispatch, distractor]),
            Some(Selection::Unsupported),
            "{}",
            distractor.text
        );
    }
    for competitor in [&another_repair, &denied] {
        assert_eq!(
            select(query, 0, &[&dispatch, &repair, competitor]),
            Some(Selection::Unsupported),
            "{}",
            competitor.text
        );
    }
    let one = event(12, -DAY, "Riley repaired the telescope and dispatched the lens.");
    assert_eq!(select(query, 0, &[&one]), Some(Selection::Unsupported));
}

#[test]
fn paraphrased_pairs_respect_endpoint_dates_and_shared_scope() {
    let repair = event(61, day(2024, 2, 28), "Riley repaired the telescope.");
    let dispatch = event(40, day(2024, 3, 1), "Riley dispatched the lens.");
    let later = event(34, day(2024, 3, 1), "Riley repaired the telescope.");
    let wrong_actor = event(18, day(2024, 3, 1), "Morgan dispatched the lens.");
    let now = day(2024, 3, 2);
    let query = "For Riley, how many days separated mending the telescope on February 28 from sending the lens on March 1?";
    assert_eq!(
        select(query, now, &[&wrong_actor, &later, &dispatch, &repair]),
        Some(Selection::Observations([repair.rid, dispatch.rid]))
    );
    assert_eq!(select(query, now, &[&wrong_actor, &later, &dispatch]), Some(Selection::Unsupported));
    assert_eq!(select(query, now, &[&wrong_actor, &later, &repair]), Some(Selection::Unsupported));
    assert_eq!(
        select(
            "For Riley, how many days between mending the telescope on February 30 and sending the lens on March 1?",
            now,
            &[&repair, &dispatch]
        ),
        Some(Selection::Unsupported)
    );
}

#[test]
fn a_reference_to_an_earlier_event_does_not_certify_its_timestamp() {
    let dispatched = event(24, -2 * DAY, "I dispatched the parcel.");
    let reference = event(15, -DAY, "I filed a receipt after assembling the stand.");
    let leading = event(19, -DAY, "After assembling the stand, I filed the receipt.");
    let plan = event(14, -DAY, "I planned to file a receipt after assembling the stand.");
    let future = event(12, -DAY, "I filed a receipt before assembling the stand.");
    let instruction = event(11, -DAY, "File a receipt after assembling the stand.");
    let adjective = event(10, -DAY, "File the signed receipt after assembling the stand.");
    let query = "Which came first: dispatching the parcel or assembling the stand?";
    for occurrence in [&reference, &leading] {
        assert_eq!(
            select(query, 0, &[&occurrence, &dispatched]),
            Some(Selection::Observations([dispatched.rid, occurrence.rid]))
        );
        assert_eq!(
            select(
                "How many days between dispatching the parcel and assembling the stand yesterday?",
                0,
                &[&occurrence, &dispatched]
            ),
            Some(Selection::Unsupported)
        );
    }
    for nonoccurrence in [&plan, &future, &instruction, &adjective] {
        assert_eq!(select(query, 0, &[&nonoccurrence, &dispatched]), Some(Selection::Unsupported));
    }
}

#[test]
fn calendar_day_step_queries_keep_the_project_and_outcome() {
    let done = event(60, -DAY, "Riley wrapped up the mural installation.");
    let discussed = event(61, -DAY, "Riley discussed the mural installation.");
    let planned = event(62, -DAY, "Riley intended to finish the mural installation.");
    let mismatched = event(63, -DAY, "Riley wrapped up the ornament installation.");
    let wrong_day = event(64, -2 * DAY, "Riley wrapped up the mural installation.");
    let query = "What step on the mural did Riley complete yesterday?";
    assert_eq!(
        select(query, 0, &[&wrong_day, &mismatched, &planned, &discussed, &done]),
        Some(Selection::Events(vec![done.rid]))
    );
    assert_eq!(
        select(query, 0, &[&wrong_day, &mismatched, &planned, &discussed]),
        Some(Selection::Unsupported)
    );
}

#[test]
fn nominal_actions_need_an_occurrence_not_an_announcement() {
    let second = event(2, -DAY, "Nico opened the depot.");
    let question = "Which came first, the elevator inspection or Nico opening the depot?";
    for text in [
        "Nico finished the elevator inspection.",
        "The elevator inspection was completed by Nico.",
    ] {
        let first = event(1, -3 * DAY, text);
        assert_eq!(
            select(question, 0, &[&second, &first]),
            Some(Selection::Pair([first.rid, second.rid])),
            "{text}"
        );
    }
    for text in [
        "Nico read the elevator inspection report.",
        "Nico planned the elevator inspection.",
        "Nico completed the elevator inspection request.",
    ] {
        let first = event(1, -3 * DAY, text);
        assert_eq!(select(question, 0, &[&second, &first]), Some(Selection::Unsupported), "{text}");
    }
}

#[test]
fn named_events_can_still_be_tentative_or_cancelled() {
    let b = event(2, -DAY, "The summer concert took place.");
    for verb in ["scheduled", "planned", "postponed", "cancelled"] {
        let a = event(1, -3 * DAY, &format!("The club {verb} the spring picnic."));
        assert_eq!(
            select("Which came first, the spring picnic or the summer concert?", 0, &[&a, &b]),
            Some(Selection::Unsupported),
            "{verb}"
        );
    }
}
