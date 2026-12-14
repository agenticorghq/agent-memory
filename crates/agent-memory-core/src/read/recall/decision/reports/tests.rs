use super::*;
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
    compare(a, b, options, count.as_deref(), |heads, left, right| {
        addresses_question(&query_tokens, &required, left, right, heads, options)
    })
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
    let disagrees = |b: &str| {
        records::disagree(
            &fts::unicode61(query),
            &terms(query),
            None,
            (a, &terms(a), true),
            (b, &terms(b), true),
        )
    };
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
    assert!(!records::disagree(
        &fts::unicode61(q),
        &terms(q),
        None,
        (a, &terms(a), true),
        (b, &terms(b), true)
    ));
    assert!(!records::disagree(
        &fts::unicode61(q),
        &terms(q),
        None,
        (&a.replace("morning", "returning"), &terms(&a.replace("morning", "returning")), true),
        (&b.replace("evening", "new"), &terms(&b.replace("evening", "new")), true)
    ));
}
