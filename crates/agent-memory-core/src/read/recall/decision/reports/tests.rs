use super::*;
use crate::model::{
    enums::{Authority, Sensitivity, Stage, Status, StoredKind, Tier, Trust},
    memory::{Appraisal, MemRid, Origin},
};
use crate::ports::Uuid;

pub(super) fn fact(rid: u64, text: &str) -> Memory {
    Memory {
        rid: MemRid(rid),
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
        valid_from: 0,
        valid_to: None,
        recorded_at: 1,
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

fn conflict(a: &str, b: &str) -> bool {
    contradictory(a, b, &terms(a), &terms(b))
}
#[test]
fn numbered_names_and_recipient_qualifiers_are_not_values() {
    assert!(conflict(
        "One clerk’s receipt shows the arrival of Train Seven at 09:14.",
        "The signed receipt shows the arrival of Train Seven at 09:45."
    ));
    assert!(!conflict(
        "The pharmacy dispenses six tablets for the adult patients.",
        "The pharmacy dispenses two tablets for the younger patients."
    ));
}

#[test]
fn one_qualifier_separates_two_offers() {
    let a = terms("Jo's standard weekend suite costs twenty dollars");
    let b = terms("Jo's deluxe weekend suite costs thirty dollars");
    assert!(!same_qualifiers(&terms("What is the standard weekend suite cost?"), &a, &b));
    assert!(same_qualifiers(&terms("What is the weekend suite cost?"), &a, &b));
}

#[test]
fn incomplete_amounts_cannot_supply_a_numeric_disagreement() {
    let partial = "The annual fee was exactly.";
    assert!(!conflict(partial, "The annual fee was 270 dollars."));
    assert!(!conflict("The annual fee was.", partial));
    assert!(!conflict("The monthly fee was 3 euros.", "The monthly fee was 5 dollars."));
}

#[test]
fn amounts_and_clocks_require_compatible_contexts() {
    let a = "The night shift recorded eight defective valves at the test station.";
    assert!(conflict(a, "The night shift recorded two defective valves at the test station."));
    assert!(!conflict(a, "The night shift recorded 8 defective valves at the test station."));
    assert!(!conflict(a, "The night shift recorded two functioning valves at the test station."));
    assert!(!conflict(
        "Our Wednesday tour reached the gates at 12:20.",
        "Our Saturday tour reached the gates at 13:15."
    ));
    assert!(conflict(
        "Our Saturday tour reached the gates at 12:20.",
        "Our Saturday tour reached the gates at 13:15."
    ));
}

fn addressed(query: &str, a: &str, b: &str) -> bool {
    let query_tokens = fts::unicode61(query);
    let options = choice(&query_tokens);
    let options = options.as_ref().map(|(x, y)| (x.as_str(), y.as_str()));
    let count = query_tokens
        .windows(3)
        .find(|p| p[0].text == "how" && p[1].text == "many")
        .map(|p| fts::stem(&p[2].text));
    let required = qualifiers(query, &terms(query));
    let (a_claims, b_claims) = (assertions(a), assertions(b));
    compare_assertions(&a_claims, &b_claims, options, count.as_deref(), true, |heads, left, right| {
        addresses_question(&query_tokens, &required, left, right, heads, options)
    }) || matches!(
        (attributed::primary_claim(a, &a_claims), attributed::primary_claim(b, &b_claims)),
        (Some((x, am)), Some((y, bm)))
            if attributed::disagree(query, &query_tokens, &terms(query), options, (x, &terms(a), true, am), (y, &terms(b), true, bm))
    )
}

#[test]
fn clock_reports_can_refer_to_the_location_in_the_question() {
    let a = "The coordinator's signed log gives 15:10 as the arrival time of Lea Chen's medical team at the north gate during the May exercise.";
    let b = "The captain's signed report gives 15:35 as the arrival time of Lea Chen's medical team there during that same May exercise.";
    let q = "At what time did Lea Chen's medical team get back to the gate during the May exercise?";
    assert!(addressed(q, a, b));
    assert!(addressed(q, b, a));
    for (from, to) in [
        ("15:35", "15:10"),
        ("May exercise", "June exercise"),
        ("medical team", "rescue team"),
        ("there", "at the south gate"),
        ("arrival", "departure"),
    ] {
        assert!(!addressed(q, a, &b.replace(from, to)), "{from} -> {to}");
    }
    assert!(!addressed(&q.replace("gate", "deck"), a, b));
    assert!(!addressed(&q.replace("gate", "south gate"), a, b));
}

#[test]
fn a_conflict_must_answer_the_requested_slot_and_qualifier() {
    let first = "Jules's evening workshop had sixteen attendees. Jules's workshop budget was 200 dollars.";
    let second = "Jules's evening workshop had nine attendees. Jules's workshop budget was 200 dollars.";
    assert!(addressed("How many attendees did Jules's evening workshop have?", first, second));
    assert!(!addressed("What was Jules's workshop budget?", first, second));
    assert!(!addressed("What was Jules's workshop admission fee?", first, second));
    let morning = "Jules's evening workshop is documented. Jules's morning workshop had nine attendees.";
    assert!(!addressed("How many attendees did Jules's evening workshop have?", first, morning));
}

#[test]
fn count_and_credited_action_can_express_the_same_slot() {
    let a = "The instructor's log for Saturday's trial says Nima Roy passed seven tests in the final round.";
    let b = "The examiner's certified sheet for Saturday's trial credits Nima Roy with exactly five passes in the final round.";
    let question = "How many passes did Nima Roy get in Saturday's trial final round?";
    assert!(addressed(question, a, b));
    assert!(!addressed(question, a, &b.replace("final round", "opening round")));
    assert!(!addressed(question, a, &b.replace("five passes", "five misses")));
    assert!(!addressed(&question.replace("passes", "tests"), a, b));
}

#[test]
fn a_numbered_source_is_distinct_from_a_numbered_event() {
    let q = "What was the final total at the spring library fair in the town square?";
    let a = "One signed tally for the spring library fair in the town square gives a final total of £120.";
    let b = "A second signed report gives £160 as the final total at the spring library fair in the town square.";
    assert!(addressed(q, a, b));
    assert!(!addressed(q, a, &b.replace("£160", "£120.00")));
    assert!(!addressed(q, a, &b.replace("final total", "deposit total")));
    assert!(!addressed(q, a, &b.replace("spring library", "winter library")));
    assert!(!addressed(q, a, &b.replace("spring library", "second spring library")));
}

#[test]
fn comparison_uses_the_action_and_the_object_of_each_claim() {
    let accepted = "The facilitator's record says Asha Sen approved the evening tour permit.";
    assert!(conflict(
        accepted,
        "The coordinator's log says Asha Sen rejected the evening tour permit."
    ));
    assert!(!conflict(
        accepted,
        "The coordinator's log says Asha Sen rejected the evening tour refund."
    ));
    assert!(!conflict(
        accepted,
        "The coordinator's log says Maia Sen rejected the evening tour permit."
    ));
    assert!(!conflict(
        accepted,
        "The coordinator's log did not say Asha Sen rejected the evening tour permit."
    ));
    assert!(!conflict(
        accepted,
        "The coordinator's log says Asha Sen rejected the tour permit in the evening."
    ));
    assert!(!conflict(
        accepted,
        "The coordinator's log mentions the example ‘Asha Sen rejected the evening tour permit.’"
    ));
    assert!(!conflict(
        accepted,
        "The coordinator's log says Asha Sen rejected the evening tour permit if the schedule changed."
    ));
}

#[test]
fn choices_require_affirmative_methods_on_the_same_action() {
    let a = "The signed log for the morning trial says Lena Shaw raised the archive screen by lever and the rope was never used.";
    let b = "The signed note for the morning trial says the archive screen was raised by rope under Lena Shaw's direction.";
    let question = "During the morning trial was the archive screen raised by lever or by rope?";
    assert!(addressed(question, a, b));
    assert!(!addressed(question, a, &b.replace("Lena Shaw", "Della Shaw")));
    assert!(!addressed(question, a, &b.replace("archive screen", "workshop screen")));
    assert!(!addressed(question, a, &b.replace("raised by rope", "not raised by rope")));
    assert!(!addressed(question, a, &b.replace("morning trial", "evening trial")));
}

#[test]
fn sustained_states_bind_a_named_object_and_the_same_window() {
    let a = "The first log says Cal Wu kept the Lake View intake valve warmed and unlocked throughout the full morning inspection.";
    let b = "The signed report says Cal Wu left the Lake View valve cooled and locked throughout that same full morning inspection.";
    assert!(conflict(a, b));
    assert!(!conflict(a, &b.replace("morning inspection", "evening inspection")));
    assert!(!conflict(a, &b.replace("Lake View", "Hill View")));
    assert!(!conflict(a, &b.replace("Lake View valve", "Lake View outlet valve")));
}

#[test]
fn quantities_compare_with_compatible_dimensions_and_exact_values() {
    let first = "The rivet gauge diameter was 15 millimeters.";
    assert!(conflict(first, "The rivet gauge diameter was 1.8 centimeters."));
    assert!(!conflict(first, "The rivet gauge diameter was 1.50 centimeters."));
    assert!(!conflict(first, "The rivet gauge diameter was 15 milligrams."));
    assert!(!conflict(first, "The rivet gauge diameter was roughly 18 millimeters."));
    assert!(!conflict("The rebate rate was 9%.", "The rebate rate was $12."));
    assert!(!conflict(
        "The morning inspection began at 9:14.",
        "The morning inspection began at 9:14 am."
    ));
    assert!(conflict(
        "The gate inspection began at 09:14.",
        "The gate inspection began at 9:14 pm."
    ));
}

#[test]
fn compare_records_with_moved_attributions_only_in_the_same_context() {
    let query = "At what time did the neighborhood shuttle arrive on Monday?";
    let a = "The driver's log says the neighborhood shuttle arrival time on Monday was 12:31.";
    let b = "The dispatcher's report gives 14:02 as the Monday arrival time of the neighborhood shuttle.";
    let disagrees = |b: &str| addressed(query, a, b);
    assert!(disagrees(b));
    assert!(!disagrees(&b.replace("arrival", "departure")));
    assert!(!disagrees(&b.replace("Monday", "Friday")));
    assert!(!disagrees(&b.replace("14:02", "12:31")));
    assert!(!disagrees(&b.replace("gives", "might give")));
}

#[test]
fn one_local_disagreement_does_not_override_a_recipient() {
    let q = "How many seats are allocated in the October workshop?";
    let a = "The manager's report says twenty seats are allocated for the morning group in the October workshop.";
    let b = "A signed note says sixteen seats are allocated for the evening group in the October workshop.";
    assert!(!addressed(q, a, b));
    assert!(!addressed(q, &a.replace("morning", "returning"), &b.replace("evening", "new"),));
}

#[test]
fn amount_first_and_subject_first_reports_keep_the_same_facet_and_currency() {
    let a = "The treasurer's log gives 125 dollars as the repair total of the winter shelter.";
    let b = "The accountant's report says the winter shelter repair total was $149.";
    let query = "What was the winter shelter repair total?";
    assert!(addressed(query, a, b));
    for (from, to) in [
        ("$149", "$125.00"),
        ("$149", "149 euros"),
        ("repair total", "deposit total"),
        ("winter shelter", "summer shelter"),
        ("$149", "at least $149"),
    ] {
        assert!(!addressed(query, a, &b.replace(from, to)), "{from} -> {to}");
    }
}

#[test]
fn a_possessed_reading_can_disagree_with_an_attributed_reading_of_the_same_property() {
    let a = "The auditor's log says the community hall had a rental fee of $125 during the winter fair.";
    let b = "The clerk's ledger lists the community hall rental fee as $149 during the winter fair.";
    let q = "What was the community hall rental fee during the winter fair?";
    assert!(addressed(q, a, b));
    assert!(addressed(q, b, a));
    assert!(addressed(
        "Do the two reports agree about the community hall rental fee during the winter fair?",
        a,
        b
    ));
    for (from, to) in [
        ("$149", "$125.00"),
        ("$149", "149 euros"),
        ("$149", "roughly $149"),
        ("community hall", "meeting hall"),
        ("rental fee", "permit fee"),
        ("during the winter fair", "after the winter fair"),
        ("winter fair", "spring fair"),
    ] {
        assert!(!addressed(q, a, &b.replace(from, to)), "{from} -> {to}");
    }
    assert!(!addressed(&q.replace("rental fee", "permit fee"), a, b));
    assert!(!addressed(
        "Do the two reports agree about the community hall permit fee during the winter fair?",
        a,
        b
    ));
}

#[test]
fn a_conflict_requires_independent_records_with_overlapping_validity() {
    use crate::model::{memory::SourceRid, source::MemSource};

    let query = "What was the size of the flange opening?";
    let mut a = fact(1, "The flange opening size was 10 millimeters.");
    let mut b = fact(2, "The flange opening size was 12 millimeters.");
    let inspect = |a: &Memory, b: &Memory| claim_conflict(query, &terms(query), &[], &[a, b]);
    assert!(matches!(inspect(&a, &b), Some(Decision::Supported { memories, conflict: true, .. }) if memories == [a.rid, b.rid]));

    b.supersedes = Some(a.rid);
    assert!(inspect(&a, &b).is_none());
    b.supersedes = None;
    a.valid_to = Some(6);
    b.valid_from = 6;
    assert!(inspect(&a, &b).is_none());
    b.valid_from = 5;
    assert!(inspect(&a, &b).is_some());

    let source = |id, anchor| MemSource {
        source: SourceRid(id),
        uri: String::new(),
        anchor,
        hash: None,
    };
    a.source = Some(source(8, "#inspection".into()));
    b.source = Some(source(8, "#summary".into()));
    assert!(inspect(&a, &b).is_none());
    b.source = Some(source(9, "#summary".into()));
    assert!(inspect(&a, &b).is_some());
}

#[test]
fn active_and_passive_counts_keep_actor_object_and_window() {
    let a = "The monitor's log says Ari Patel inspected seven equipment lockers during the monthly audit.";
    let b = "The auditor's note says nine equipment lockers were inspected by Ari Patel during the monthly audit.";
    let query = "How many lockers did Ari Patel inspect during the monthly audit?";
    assert!(addressed(query, a, b));
    assert!(!addressed(query, a, &b.replace("nine", "7")));
    assert!(!addressed(query, a, &b.replace("Ari Patel", "Sam Dube")));
    assert!(!addressed(query, a, &b.replace("equipment lockers", "storage lockers")));
    assert!(!addressed(query, a, &b.replace("monthly audit", "annual audit")));
    assert!(!addressed(query, a, &b.replace("inspected", "repaired")));
}

#[test]
fn one_categorical_result_can_be_reported_in_either_order() {
    let a = "The registrar's report gives approved as the outcome of the atrium permit on Friday.";
    let b = "The inspector's log says the atrium permit result on Friday was rejected.";
    let query = "What was the atrium permit outcome on Friday?";
    assert!(addressed(query, a, b));
    assert!(!addressed(query, a, &b.replace("rejected", "approved")));
    assert!(!addressed(query, a, &b.replace("atrium permit", "atrium extension")));
    assert!(!addressed(query, a, &b.replace("on Friday", "on Monday")));
    assert!(!addressed(query, a, &b.replace("rejected", "possibly rejected")));
    assert!(!addressed("What was the atrium permit fee on Friday?", a, b));
    assert!(addressed(
        query,
        &a.replace("approved", "conditional"),
        &b.replace("rejected", "withdrawn")
    ));
}

#[test]
fn completion_can_disagree_with_an_outstanding_task_on_the_same_window() {
    let status = "The studio inspection status was completed.";
    assert!(!conflict(status, "The studio inspection status was finished."));
    assert!(conflict(status, "The studio inspection status was pending."));
    let a = "The committee's note says the acoustic survey was completed by Bea Ford during the final inspection.";
    let b = "The inspector's log says Bea Ford still had the acoustic survey outstanding during the final inspection.";
    let query = "Did Bea Ford finish the acoustic survey during the final inspection?";
    assert!(addressed(query, a, b));
    assert!(addressed(
        query,
        a,
        &b.replace("still had the acoustic survey outstanding", "had yet to finish the acoustic survey")
    ));
    assert!(!addressed(query, a, &b.replace("Bea Ford", "Peter Ford")));
    assert!(!addressed(query, a, &b.replace("acoustic survey", "electrical survey")));
    assert!(!addressed(query, a, &b.replace("final inspection", "initial inspection")));
    assert!(!addressed(
        query,
        a,
        &b.replace("still had the acoustic survey outstanding", "planned the acoustic survey")
    ));
}

#[test]
fn similar_reports_with_different_roles_do_not_establish_a_conflict() {
    let a = "The supervisor's report says Clay Reed rejected the west wing permit during the final review.";
    let b = "The signed note says the west wing permit was approved by Clay Reed during the final review.";
    let query = "Did Clay Reed approve the west wing permit during the final review?";
    assert!(addressed(query, a, b));
    assert!(!addressed(query, a, &b.replace("approved by Clay Reed", "approved by Robin Lee")));
    assert!(!addressed(query, a, &b.replace("west wing permit", "west wing survey")));
    assert!(!addressed(
        query,
        a,
        &b.replace("during the final review", "before the final review")
    ));
    assert!(!addressed(query, a, &b.replace("was approved", "might be approved")));
}

#[test]
fn positional_scope_and_predicative_status_bind_the_same_object() {
    let a = "During the evening inspection, the engineer's log says the Cobalt pump remained operational.";
    let b = "The mechanic's note says the Cobalt pump was inoperative during the evening inspection.";
    let query = "What was the Cobalt pump status during the evening inspection?";
    assert!(addressed(query, a, b));
    assert!(!addressed(query, a, &b.replace("evening", "morning")));
    assert!(!addressed(query, a, &b.replace("Cobalt pump", "Cobalt fan")));
    assert!(!addressed(query, a, &b.replace("inoperative", "possibly inoperative")));
}

#[test]
fn reported_count_and_actor_count_keep_the_counted_group() {
    assert!(!conflict(
        "Mack Raj counted exactly 27 visitors at the exhibit.",
        "Cleo Shaw counted exactly 41 visitors at the exhibit."
    ));
    assert!(!addressed(
        "Was the amber or blue booth reserved?",
        "The amber booth was reserved.",
        "The blue booth was reserved."
    ));
}

fn interval_conflict(query: &str, a: &str, b: &str) -> bool {
    let tokens = fts::unicode61(query);
    let Some(query) = rivals::question(query, &tokens) else {
        return false;
    };
    let (left, right) = (assertions(a), assertions(b));
    left.iter().filter_map(|c| c.interval.as_ref()).any(|a| {
        right
            .iter()
            .filter_map(|c| c.interval.as_ref())
            .any(|b| rivals::disagree(&query, a, b))
    })
}

#[test]
fn an_interruption_refutes_only_a_continuous_state_of_the_same_object() {
    let a = "The maintenance report for the evening run says the Cobalt beacon stayed on throughout the pump test.";
    let b = "The dispatch log for the evening run says the Cobalt beacon went off partway through the pump test.";
    let q = "Was the Cobalt beacon on for the entire pump test for the evening run?";
    assert!(interval_conflict(q, a, b));
    assert!(interval_conflict(
        "Did the Cobalt beacon remain on all through the pump test for the evening run",
        b,
        a
    ));
    for (from, to) in [
        ("evening run", "morning run"),
        ("Cobalt beacon", "Cobalt fan"),
        ("pump test", "cooling test"),
        ("partway through", "after"),
        ("went off", "went on"),
        ("went off", "might go off"),
        ("went off", "did not go off"),
    ] {
        assert!(!interval_conflict(q, a, &b.replace(from, to)), "{from} -> {to}");
    }
    assert!(!interval_conflict("Was the Cobalt beacon ever on during the pump test?", a, b));
    assert!(!interval_conflict(&q.replace("on for", "off for"), a, b));
    assert!(!interval_conflict(q, a, &a.replace("stayed on", "remained on")));

    let a = "The service desk was available throughout the upgrade.";
    let b = "The service desk became unavailable during the upgrade.";
    assert!(interval_conflict(
        "Was the service desk available for the duration of the upgrade?",
        a,
        b
    ));
    assert!(!interval_conflict(
        "Was the service desk available throughout the upgrade?",
        a,
        &b.replace("during", "after")
    ));
}

#[test]
fn a_report_for_an_occurrence_describes_the_interval_in_that_occurrence() {
    let a = "The service log for the third rehearsal says the booth light stayed on throughout the sound check.";
    let b = "The stage log for the third rehearsal says the booth light went off midway through the sound check.";
    let q = "Was the booth light on for the entire sound check in the third rehearsal?";
    assert!(interval_conflict(q, a, b));
    assert!(interval_conflict(&q.replace("in the", "during the"), b, a));
    for (from, to) in [("third", "first"), ("rehearsal", "show"), ("in the", "after the")] {
        assert!(!interval_conflict(&q.replace(from, to), a, b));
    }
    assert!(!interval_conflict(q, a, &b.replace("for the", "during the")));
}

#[test]
fn the_same_change_has_to_bind_the_actor_object_and_event() {
    let a = "The note says Nina Marsh modified the component specification during the annual service.";
    let b = "According to the technician’s report during the annual service, the component specification was unchanged by Nina Marsh.";
    let q = "Did Nina Marsh change the component specification during the annual service?";
    assert!(addressed(q, a, b));
    for (from, to) in [
        ("Nina Marsh", "Omar Marsh"),
        ("annual service", "weekly service"),
        ("component specification", "component label"),
        ("was unchanged", "might have remained unchanged"),
        ("was unchanged", "was altered"),
    ] {
        assert!(!addressed(q, a, &b.replace(from, to)), "{from} -> {to}");
    }
}

#[test]
fn categorical_rivals_require_distinct_known_values_for_the_same_facet() {
    let a = "The result of the Saturday doubles match in the third heat was a draw.";
    let q = "What was the result of the Saturday doubles match in the third heat?";
    let b = a.replace("a draw", "a win");
    assert!(addressed(q, a, &b));
    for (from, to) in [
        ("a win", "a tie"),
        ("a win", "unknown"),
        ("third heat", "fourth heat"),
        ("Saturday doubles", "Sunday doubles"),
        ("doubles match", "singles match"),
    ] {
        assert!(!addressed(q, a, &b.replace(from, to)), "{from} -> {to}");
    }
}

#[test]
fn scalar_score_readings_and_comma_fronted_yes_no_disagreements() {
    let a = "The signed result card for Gareth Okafor's first Friday exhibition game on Moon Freight records a final score of 421,000.";
    let b = "The independently signed referee sheet for Gareth Okafor's same first Friday exhibition game on Moon Freight records his final score as 412,000.";
    let q = "What was Gareth Okafor's final score in his first Friday exhibition game on Moon Freight?";
    assert!(addressed(q, a, b));
    assert!(!addressed(q, a, &b.replace("412,000", "421,000")));
    assert!(!addressed(q, a, &b.replace("first", "second")));
    assert!(!addressed(q, a, &b.replace("Moon Freight", "Star Freight")));

    let sa = "On the signed closeout form for Silas Benning's lobby door replacement, the contractor recorded the old brass push plate as installed on the new door at final inspection.";
    let sb = "The independently signed checklist from the same final inspection of Silas Benning's lobby door replacement states that the old brass push plate was absent from the new door.";
    let sq =
        "At the final inspection for Silas Benning's lobby door replacement, had the old brass push plate been fitted to the new door?";
    assert!(addressed(sq, sa, sb));
    assert!(!addressed(sq, sa, &sb.replace("was absent from", "was installed on")));
    assert!(!addressed(sq, sa, &sb.replace("new door", "side door")));
    assert!(!addressed(sq, sa, &sb.replace("states that", "might state that")));

    // 2-sentence signed reports, topic-bound "no"/"without" denials, and frame vs claim scoping
    let la = "Launch marshal Pete Rowan told Nessa Wardle that the east pontoon gate was locked at 07:30 during the club time trial. Rowan signed the marshal sheet.";
    let lb = "Mo Patel, the other launch marshal, signed a note for Nessa Wardle saying the east pontoon gate was unlocked at 07:30 during the same club time trial.";
    let lq = "Was the east pontoon gate locked at 07:30 during the club time trial Nessa Wardle asked the marshals about?";
    assert!(addressed(lq, la, lb));
    assert!(!addressed(lq, la, &lb.replace("unlocked", "locked")));
    assert!(!addressed(lq, la, &lb.replace("east pontoon", "west pontoon")));

    let va = "The caption operator's signed report for Oren Sutter's Glasshouse dress rehearsal says the captions stayed visible throughout the second act.";
    let vb = "The access coordinator's signed observer report for the same Glasshouse dress rehearsal says no captions were visible at any time during the second act.";
    let vq = "Were captions visible to the audience during the second act of Oren Sutter's Glasshouse dress rehearsal?";
    assert!(addressed(vq, va, vb));
    assert!(!addressed(
        vq,
        va,
        &vb.replace("no captions were visible", "captions stayed visible")
    ));

    // Shared modifier in attribution vs claim must not falsely separate a conflict
    let ka = "The conservator's signed unloading sheet for Ines Varela's kiln lot P6 records eight broken units as the total for the whole lot on arrival.";
    let kb = "The carrier's signed unloading sheet for the same kiln lot P6 records two broken units as the total for the whole lot on arrival at Ines Varela's site.";
    let kq = "How many pieces in Ines Varela's kiln lot P6 were broken when it arrived?";
    assert!(addressed(kq, ka, kb));
    assert!(!addressed(kq, ka, &kb.replace("two", "eight")));
}

#[test]
fn m19_disclosed_report_conflicts_and_negatives() {
    let mut failed = Vec::new();
    let mut check = |label: &str, name: &str, q: &str, a: &str, b: &str, want: bool| {
        let rows = [fact(1, a), fact(2, b)];
        let refs = [&rows[0], &rows[1]];
        let got = claim_conflict(q, &terms(q), &[name.to_owned()], &refs).is_some();
        if got != want {
            eprintln!("FAIL {label}: got={got} want={want}");
            let ca = assertions(a);
            let cb = assertions(b);
            eprintln!(
                "  a_clauses={} b_clauses={} a_claim0={} a_claim1={} b_claim0={} b_claim1={}",
                ca.len(),
                cb.len(),
                ca.first().is_some_and(|c| c.claims[0].is_some()),
                ca.first().is_some_and(|c| c.claims[1].is_some()),
                cb.first().is_some_and(|c| c.claims[0].is_some()),
                cb.first().is_some_and(|c| c.claims[1].is_some()),
            );
            if let (Some(x), Some(y)) = (ca.first(), cb.first()) {
                eprintln!("  a_words={:?} b_words={:?}", x.words, y.words);
            }
            failed.push(label.to_owned());
        } else {
            eprintln!("PASS {label}");
        }
    };
    // Negative regression guard: audit p=2 no-answer-0 MUST NOT conflict on unrelated property
    check(
        "audit-no-answer-0",
        "Asha Merrick",
        "At what speed did the original Bell Street wax cylinder turn when Asha Merrick played it?",
        "The signed custody receipt says Asha Merrick returned the Bell Street wax cylinder to its donor after the June listening session.",
        "The auditor's signed custody report for the same June listening session says Asha Merrick kept the Bell Street wax cylinder in the archive and did not return it to its donor.",
        false,
    );
    check(
        "m89-p2",
        "Rania Khoury",
        "Was the scheduled station identification audible to listeners at the top of the hour on Rania Khoury's first Lantern Hour broadcast?",
        "The signed control-room log for Rania Khoury's first Lantern Hour broadcast says the audience heard the scheduled station identification at the top of the hour.",
        "An independently signed off-air monitor report for that same first Lantern Hour broadcast says the scheduled top-of-the-hour station identification never went out.",
        true,
    );
    check(
        "m12-p3",
        "Milan Radović",
        "Did Milan Radović draw with Daria Nemet on Saturday or did Nemet win?",
        "The arbiter's signed score sheet lists the final result of Milan Radović's Saturday game against Daria Nemet as a draw.",
        "The tournament director's signed round report lists the final result of that same Saturday game between Milan Radović and Daria Nemet as a win for Nemet.",
        true,
    );
    check(
        "m13-p1",
        "Mina Rahmani",
        "What was the result of Mina Rahmani's round-three game against Ari Mendoza at the Pine Valley Open?",
        "The chief arbiter's sheet gives Mina Rahmani a win in her round-three game against Ari Mendoza at the Pine Valley Open.",
        "The round-three score slip from the same Pine Valley Open records a draw in Mina Rahmani's game against Ari Mendoza.",
        true,
    );
    check(
        "m13-p2",
        "Farah Bains",
        "Did Farah Bains hand the supper to the resident in apartment 8 on the Birch Avenue trial run?",
        "The Birch Avenue run sheet says Farah Bains handed the supper for apartment 8 directly to the resident during the evening trial run.",
        "The ride-along volunteer says nobody answered at apartment 8 on Birch Avenue during the evening trial run and Farah Bains brought that supper back to the kitchen.",
        true,
    );
    check(
        "m14-p2",
        "Runa Ellingsen",
        "Did Runa Ellingsen play an extra end in the quarterfinal?",
        "The head official's signed account of Runa Ellingsen's quarterfinal records that the teams played an extra end.",
        "The scorers' signed account of that same quarterfinal records that Runa Ellingsen's match ended in regulation, without an extra end.",
        true,
    );
    check(
        "m14-p3",
        "Mara Saldívar",
        "Which oven was used for Mara Saldívar's order of sesame rolls for the Brisas lunch?",
        "The oven operator's signed batch sheet says Mara Saldívar's order of sesame rolls for the Brisas lunch was baked entirely in oven two.",
        "The floor supervisor's signed batch report says the same order of sesame rolls for the Brisas lunch was baked entirely in oven three, with no trays in oven two.",
        true,
    );
    check(
        "m15-p0",
        "Anika Desai",
        "Did Anika Desai cross the footbridge to reach the marsh plot in Tuesday morning's survey round?",
        "The field assistant logged that Anika Desai reached the marsh plot by crossing the footbridge in Tuesday morning's survey round.",
        "The observer logged that Anika Desai did not cross the footbridge in Tuesday morning's survey round and reached the marsh plot by the service road.",
        true,
    );
    check(
        "m15-p3",
        "Benji Calder",
        "Did a shelf bracket snap when Benji Calder unloaded the bowls on Sunday?",
        "The class instructor's incident note says a shelf bracket snapped during Benji Calder's bowl unloading on Sunday.",
        "The technician on duty logged that all shelf brackets stayed intact during Benji Calder's bowl unloading on Sunday.",
        true,
    );
    check(
        "m16-p2",
        "Romy Calder",
        "What was the occupied-seat count at the Orchard Steps preview right after doors closed, according to the reports Romy Calder received?",
        "Projectionist Kit Bell's signed count for the Orchard Steps preview, taken immediately after the doors shut, is 26 occupied seats. Kit sent the figure to Romy Calder.",
        "House manager Ivy Moss sent Romy Calder a signed count of 31 occupied seats for that same Orchard Steps preview, also taken immediately after the doors shut.",
        true,
    );
    check(
        "m16-p3",
        "Milan Sayers",
        "How many models were in the H7 tote at the Friday clinic handover Milan Sayers is reconciling?",
        "Jules Pike recorded one model in the sealed H7 tote on the signed handover sheet Milan Sayers received for the Friday clinic pickup.",
        "The Friday clinic pickup receipt countersigned by Ada Webb says the same H7 tote contained three models at that handover. Webb copied Milan Sayers on the receipt.",
        true,
    );
    check(
        "m18-p1",
        "Raúl Mendoza",
        "Was the red pop-up toaster working or still broken when it left Raúl Mendoza's May parish session?",
        "The signed intake docket from Raúl Mendoza's May parish session lists the red pop-up toaster as repaired and returned in working order.",
        "The independently signed checkout tally from Raúl Mendoza's same May parish session lists the red pop-up toaster as unrepairable and returned broken.",
        true,
    );
    assert!(failed.is_empty(), "failed cases: {failed:?}");
}
