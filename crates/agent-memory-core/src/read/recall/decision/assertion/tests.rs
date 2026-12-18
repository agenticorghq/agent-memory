use super::*;

fn matches(query: &str, text: &str) -> bool {
    witness_in(query, &["Mara Fischer".into(), "Mara".into()], text, false).is_some()
}

#[test]
fn the_actor_action_object_and_circumstance_each_matter() {
    let query = "Where did Mara Fischer inspect the copper valve after the renovation?";
    for text in [
        "Mara inspected the copper valve at the depot after the renovation.",
        "After the renovation, Mara Fischer performed an inspection of the copper valve in the depot.",
    ] {
        assert!(matches(query, text), "{text}");
    }

    for text in [
        "Mara Fischer's colleague inspected the copper valve at the depot after the renovation.",
        "Mara Fischer watched Ruth inspect the copper valve at the depot after the renovation.",
        "Mara Fischer repaired the copper valve at the depot after the renovation.",
        "Mara Fischer inspected the silver valve beside the copper valve at the depot after the renovation.",
        "Mara Fischer inspected the copper valve cover at the depot after the renovation.",
        "Mara Fischer inspected the copper valve in the depot before the renovation.",
        "Mara Fischer inspected the copper valve after the renovation. The depot was open.",
        "Mara Fischer inspected the copper valve after the renovation in March.",
        "Mara Fischer inspected the copper valve after the renovation at the depot.",
        "Mara Fischer inspected the copper valve at the depot if the renovation ran late.",
        "Mara Fischer planned an inspection of the copper valve at the depot after the renovation.",
        "Mara Fischer might have inspected the copper valve at the depot after the renovation.",
        "Mara Fischer never inspected the copper valve at the depot after the renovation.",
        "Did Mara Fischer inspect the copper valve at the depot after the renovation?",
    ] {
        assert!(!matches(query, text), "{text}");
    }
}

#[test]
fn predicate_particles_and_possessors_keep_their_roles() {
    let query = "Where did Mara Fischer hand back Jules Ward's wooden tray?";
    for text in [
        "Mara Fischer handed back Jules Ward's wooden tray at the counter.",
        "Mara Fischer handed Jules Ward's wooden tray back at the counter.",
    ] {
        assert!(witness_in(query, &[], text, false).is_some(), "{text}");
    }
    for text in [
        "Jules Ward handed back Mara Fischer's wooden tray at the counter.",
        "Mara Fischer handed Jules Ward's wooden tray to Peter at the counter.",
        "Mara Fischer handed back Jules Ward's wooden tray cover at the counter.",
        "Mara Fischer handed back Jules Wade's wooden tray at the counter.",
        "Mara Fischer was handed back Jules Ward's wooden tray at the counter.",
    ] {
        assert!(witness_in(query, &[], text, false).is_none(), "{text}");
    }
    let delivery = "Where did Mara Fischer deliver Jules Ward's wooden tray?";
    assert!(matches(delivery, "Mara dropped off Jules Ward's wooden tray at the counter."));
    assert!(!matches(delivery, "Mara dropped Jules Ward's wooden tray at the counter."));
}

#[test]
fn a_routine_is_positive_and_requires_evidence_of_repetition() {
    let query = "How does Mara Fischer normally sharpen the chisels?";
    assert!(matches(query, "Mara typically sharpens the chisels using a whetstone."));
    for text in [
        "Mara sharpens the chisels using a whetstone.",
        "Mara normally sharpened the chisels using a whetstone.",
        "Mara normally sharpens the scissors using a whetstone.",
        "Mara normally sharpens the chisels.",
        "Mara normally sharpens the chisels using some unspecified equipment.",
        "Mara normally sharpens the chisels whenever the supervisor asks.",
    ] {
        assert!(!matches(query, text), "{text}");
    }
    assert!(!matches(
        "How does Mara Fischer always sharpen the chisels?",
        "Mara typically sharpens the chisels using a whetstone."
    ));
}

#[test]
fn a_preference_keeps_its_bearer_topic_and_circumstance() {
    let query = "What does Mara Fischer prefer when taking field notes?";
    for text in [
        "Mara favors pencil when taking field notes.",
        "When taking field notes, Mara Fischer's preference is pencil.",
    ] {
        assert!(matches(query, text), "{text}");
    }
    for text in [
        "Mara favors pencil when taking interview notes.",
        "Mara favors pencil when taking field notes unless it rains.",
        "Mara favors pencil when not taking field notes.",
        "Mara likes pencil when taking field notes.",
        "Mara favors something when taking field notes.",
        "Mara favors pencil when taking field notes. It might be ink instead.",
        "Mara favors pencil when taking field notes. Mara favors ink when taking field notes.",
        "Mara favors pencil. Rose uses it when taking field notes.",
    ] {
        assert!(!matches(query, text), "{text}");
    }
    assert!(matches(
        "What is Mara Fischer's preferred instrument for drafting?",
        "Mara's favorite instrument for drafting is a graphite pencil."
    ));
    assert!(!matches(
        "What is Mara Fischer's preferred instrument for drafting?",
        "Mara's favorite instrument for engraving is a graphite pencil."
    ));
    assert!(!matches(
        "What instrument does Mara Fischer prefer for drafting?",
        "Mara's favorite instrument for drafting is an instrument."
    ));
    assert!(matches(
        "How does Mara Fischer prefer to label the drawers?",
        "Mara favors labeling the drawers using adhesive tape."
    ));
    assert!(!matches(
        "How does Mara Fischer prefer to label the drawers?",
        "Mara favors cleaning the drawers using adhesive tape."
    ));
}

#[test]
fn a_late_witness_must_be_complete_and_unique() {
    let query = "Where did Mara Fischer carve the wooden sign?";
    let quote = "Mara carved the wooden sign at the community center.";
    let text = format!("{}\n\n{quote}", "The shelves were filled with unfinished projects. ".repeat(11));
    assert_eq!(
        witness_in(query, &["Mara".into(), "Mara Fischer".into()], &text, false),
        Some(quote)
    );
    for text in [
        format!("{quote} Mara carved the wooden sign at the lodge."),
        format!("{quote} Mara carved the wooden sign at the lodge after the festival."),
        format!("{quote} That did not happen."),
        "Mara carved the wooden sign at the…".into(),
        format!("{}{quote}", "a".repeat(4096)),
    ] {
        assert!(!matches(query, &text), "{text}");
    }
}

#[test]
fn a_typed_choice_aligns_purpose_and_preferred_means() {
    let names = ["Rina Cole".into(), "Rina".into()];
    let query = "What does Rina Cole prefer to use for mending a wool sweater?";
    for text in [
        "Rina prefers to mend wool sweaters with a bent tapestry needle.",
        "Rina now prefers a bent tapestry needle rather than a sewing machine for mending wool sweaters.",
        "For mending wool sweaters, Rina Cole prefers a bent tapestry needle instead of a sewing machine.",
    ] {
        assert_eq!(witness_in(query, &names, text, true), Some(text), "{text}");
        assert_eq!(witness_in(query, &names, text, false), None, "{text}");
    }

    for text in [
        "Rina Cole's colleague prefers to mend wool sweaters with a bent tapestry needle.",
        "Rina might prefer to mend wool sweaters with a bent tapestry needle.",
        "Rina does not prefer to mend wool sweaters with a bent tapestry needle.",
        "Rina prefers to wash wool sweaters with a bent tapestry needle.",
        "Rina prefers to mend cotton sweaters with a bent tapestry needle.",
        "Rina prefers to mend wool sweaters.",
        "Rina prefers to mend wool sweaters with it.",
        "Rina prefers to mend wool sweaters with Pip.",
        "Rina prefers to mend wool sweaters with a bent tapestry needle when travelling.",
        "Rina prefers to mend wool sweaters with a bent tapestry needle. She sometimes uses a crochet hook.",
        "Rina prefers nothing rather than a tapestry needle for mending wool sweaters.",
        "Rina prefers a bent tapestry needle for patching jeans rather than a sewing machine for mending wool sweaters.",
    ] {
        assert_eq!(witness_in(query, &names, text, true), None, "{text}");
    }
    let category = "What machine does Rina prefer to use for mending a wool sweater?";
    let contrast = "Rina now prefers a bent tapestry needle rather than a sewing machine for mending wool sweaters.";
    assert_eq!(witness_in(category, &names, contrast, true), None);
}

#[test]
fn a_typed_choice_preserves_time_scope_and_relation() {
    let names = ["Rina".into()];
    let past = "What did Rina prefer to use for repairing a seat before rehearsal?";
    let quote = "Rina preferred to repair seats with canvas before rehearsal.";
    assert_eq!(witness_in(past, &names, quote, true), Some(quote));
    for query in [
        "What does Rina now prefer to use for repairing a seat before rehearsal?",
        "What did Rina prefer to use for repairing a seat after rehearsal?",
        "What did Rina prefer to buy for repairing a seat before rehearsal?",
        "What beverage did Rina prefer to use for repairing a seat before rehearsal?",
    ] {
        assert_eq!(witness_in(query, &names, quote, true), None, "{query}");
    }
}
