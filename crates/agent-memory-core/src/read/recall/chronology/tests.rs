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

#[test]
fn shared_actor_and_object_are_bound_to_the_local_action() {
    let now = day(2024, 4, 10);
    let repaired = event(71, now - 4 * DAY, "The loading ramp was repaired by Nora Beck.");
    let removed = event(72, now - 2 * DAY, "Nora Beck removed the loading ramp.");
    let other_repair = event(73, now - 3 * DAY, "Nora Beck fixed the loading ramp.");
    let denial = event(74, now - 4 * DAY, "Nora Beck did not repair the loading ramp.");
    let query = "Which did Nora Beck do first with the loading ramp: mend it or take it down?";
    assert_eq!(
        select(query, now, &[&removed, &repaired]),
        Some(Selection::Observations([repaired.rid, removed.rid]))
    );
    for text in [
        "Nora Beck's colleague repaired the loading ramp.",
        "According to Nora Beck, Morgan repaired the loading ramp.",
        "Nora Beck sorted the tools while Morgan repaired the loading ramp.",
        "Morgan repaired the loading ramp for Nora Beck.",
        "Nora Beck repaired the hinge on the loading ramp.",
        "Nora Beck inspected the loading ramp with the repaired hinge.",
        "Nora Beck may have repaired the loading ramp.",
        "Nora Beck expected to repair the loading ramp.",
        "Repair the loading ramp for Nora Beck.",
    ] {
        let distractor = event(75, repaired.valid_from, text);
        assert_eq!(select(query, now, &[&removed, &distractor]), Some(Selection::Unsupported), "{text}");
    }
    for conflict in [&other_repair, &denial] {
        assert_eq!(select(query, now, &[&removed, &repaired, conflict]), Some(Selection::Unsupported));
    }
}

#[test]
fn ellipsis_keeps_distinct_object_qualifiers_and_does_not_infer_arithmetic() {
    let removed = event(81, -4 * DAY, "Dana removed the frayed cable from the winch.");
    let installed = event(82, -2 * DAY, "Dana installed the replacement cable on the winch.");
    let wrong_object = event(83, -2 * DAY, "Dana installed the replacement pulley on the winch.");
    let wrong_qualifier = event(84, -2 * DAY, "Dana installed the spare cable on the winch.");
    let wrong_location = event(85, -2 * DAY, "Dana installed the replacement cable on the lift.");
    let query = "How many days between Dana taking the frayed cable off the winch and fitting its replacement?";
    assert_eq!(
        select(query, 0, &[&wrong_object, &installed, &removed, &wrong_qualifier, &wrong_location]),
        Some(Selection::Observations([removed.rid, installed.rid]))
    );
    assert_eq!(
        select(query, 0, &[&wrong_object, &removed, &wrong_qualifier, &wrong_location]),
        Some(Selection::Unsupported)
    );
}

#[test]
fn scoped_relative_windows_and_endpoint_dates_stay_hard() {
    let now = day(2024, 4, 11);
    let drew = event(90, now - 8 * DAY, "Sam drew the pattern.");
    let sewed = event(91, now - 4 * DAY, "Sam sewed the fabric.");
    let old = event(92, now - 13 * DAY, "Sam drew the pattern.");
    let today = event(93, now - 2 * DAY, "Sam sewed the fabric.");
    let query = "During last week, how many days between Sam drawing the pattern and sewing the fabric?";
    assert_eq!(
        select(query, now, &[&today, &old, &sewed, &drew]),
        Some(Selection::Pair([drew.rid, sewed.rid]))
    );
    assert_eq!(select(query, now, &[&old, &sewed]), Some(Selection::Unsupported));
    assert_eq!(select(query, now, &[&drew, &today]), Some(Selection::Unsupported));
    assert_eq!(
        select(
            "How many days between Sam sewing the fabric on April 7 and sewing the fabric on April 9?",
            now,
            &[&today, &sewed],
        ),
        Some(Selection::Pair([sewed.rid, today.rid]))
    );
}

#[test]
fn an_indirect_report_cannot_date_an_earlier_occurrence() {
    let now = day(2024, 5, 6);
    let sent = event(101, day(2024, 5, 2), "Jules sent the plans.");
    let recorded = event(102, day(2024, 5, 5), "The log records that Jules achieved the approval on May 3.");
    let anchored = event(
        103,
        day(2024, 5, 3),
        "The log records that Jules achieved the approval on 2024-05-03.",
    );
    let planned = event(104, day(2024, 5, 3), "The log records that Jules planned to achieve the approval.");
    let query = "How many days between Jules sending the plans and achieving the approval?";
    assert_eq!(
        select(query, now, &[&sent, &recorded]),
        Some(Selection::Observations([sent.rid, recorded.rid]))
    );
    assert_eq!(
        select(query, now, &[&sent, &anchored]),
        Some(Selection::Pair([sent.rid, anchored.rid]))
    );
    assert_eq!(select(query, now, &[&sent, &planned]), Some(Selection::Unsupported));
    assert_eq!(
        select(
            "In May, which came first: Jules sending the plans or achieving the approval?",
            now,
            &[&sent, &recorded]
        ),
        Some(Selection::Unsupported)
    );
}

#[test]
fn a_dated_query_uses_the_action_and_actor_at_the_requested_object() {
    let repaired = event(111, -DAY, "Yesterday Parker repaired the mailbox at the stone house.");
    let attribution = event(112, -DAY, "Parker walked past the stone house while Morgan repaired the mailbox.");
    let wrong_object = event(113, -DAY, "Parker repaired the post under the mailbox at the stone house.");
    let wrong_day = event(114, -2 * DAY, "Parker repaired the mailbox at the stone house.");
    let query = "Did Parker mend the mailbox at the stone house yesterday?";
    assert_eq!(
        select(query, 0, &[&attribution, &repaired, &wrong_object, &wrong_day]),
        Some(Selection::Events(vec![repaired.rid]))
    );
    assert_eq!(
        select(query, 0, &[&attribution, &wrong_object, &wrong_day]),
        Some(Selection::Unsupported)
    );
}

#[test]
fn descriptions_of_named_events_need_an_occurrence() {
    let festival = event(121, -5 * DAY, "The neighborhood held the kite festival.");
    let later = event(122, -DAY, "The library hosted the book fair.");
    let query = "Which came first, the kite festival or the book fair?";
    assert_eq!(
        select(query, 0, &[&later, &festival]),
        Some(Selection::Pair([festival.rid, later.rid]))
    );
    for text in [
        "The organizer read the kite festival program.",
        "The organizer read about the kite festival.",
        "The organizer reviewed the kite festival.",
        "The organizer painted the sign for the kite festival.",
    ] {
        let mention = event(123, festival.valid_from, text);
        assert_eq!(select(query, 0, &[&later, &mention]), Some(Selection::Unsupported), "{text}");
    }
}

#[test]
fn compound_activity_keeps_owner_and_object_and_does_not_certify_an_interval() {
    let query = "Put Vera's textile printing and sewing in chronological order.";
    let printing = event(301, -4 * DAY, "Vera printed the textile panels.");
    let sewing = event(302, -DAY, "Vera sewed the panels.");
    let different_owner = event(303, -5 * DAY, "Owen printed the textile panels for Vera.");
    let different_material = event(304, -5 * DAY, "Vera printed postcards for the textile panels.");
    assert_eq!(
        select(query, 0, &[&sewing, &printing]),
        Some(Selection::Observations([printing.rid, sewing.rid]))
    );
    for other in [&different_owner, &different_material] {
        assert_eq!(select(query, 0, &[&sewing, other]), Some(Selection::Unsupported));
    }
}

#[test]
fn ellipsis_with_an_adjective_retains_the_original_noun() {
    let q = "When Dani installed the fresh filters, had she already removed the worn ones?";
    let first = event(311, -5 * DAY, "Dani removed the worn filters.");
    let last = event(312, -DAY, "Dani fastened the fresh filters.");
    let wrong = event(313, -4 * DAY, "Dani removed the worn clips.");
    assert_eq!(
        select(q, 0, &[&first, &last, &wrong]),
        Some(Selection::Observations([first.rid, last.rid]))
    );
    assert_eq!(select(q, 0, &[&wrong, &last]), Some(Selection::Unsupported));
}

#[test]
fn local_modifier_may_move_to_a_place_phrase_but_head_must_match() {
    let q = "How many days between Robin installing the upstairs blinds and removing them?";
    let first = event(321, -6 * DAY, "Robin installed the blinds in the upstairs rooms.");
    let last = event(322, -2 * DAY, "Robin removed the blinds in the upstairs rooms.");
    let wrong = event(323, -2 * DAY, "Robin removed the brackets for the upstairs blinds.");
    assert_eq!(select(q, 0, &[&first, &last]), Some(Selection::Observations([first.rid, last.rid])));
    assert_eq!(select(q, 0, &[&first, &wrong]), Some(Selection::Unsupported));
}

#[test]
fn a_completed_activity_name_survives_gerunds_and_shared_context() {
    let q = "Which came first at West Quay, the mural painting or the safety inspection?";
    let first = event(401, -8 * DAY, "The safety inspection was completed at West Quay.");
    let last = event(402, -2 * DAY, "The mural painting was completed at West Quay.");
    let other = event(403, -2 * DAY, "The mural painting was completed at East Quay.");
    let plan = event(404, -2 * DAY, "The mural painting was scheduled at West Quay.");
    assert_eq!(select(q, 0, &[&last, &first]), Some(Selection::Pair([first.rid, last.rid])));
    for absent in [&other, &plan] {
        assert_eq!(select(q, 0, &[&first, absent]), Some(Selection::Unsupported));
    }
}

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
