use super::*;

fn ask(query: &str, topic_without: &[&str], rows: &[&str]) -> Option<Vec<usize>> {
    let mut topic = super::super::terms(query);
    for name in topic_without {
        for stem in fts::terms(name) {
            topic.remove(&stem);
        }
    }
    supported(query, &topic, rows.iter().copied())
}

#[test]
fn same_observation_must_supply_the_slot_and_its_referent() {
    let query = "What is the operating voltage of Nora’s desk lamp?";
    let rows = [
        "Nora's desk lamp has an adjustable arm.",
        "The sound mixer has an operating voltage of 24 volts.",
        "Nora's desk lamp is adjustable. The ceiling light's operating voltage is 120 volts.",
        "Nora's desk lamp is adjustable, and the ceiling light's operating voltage is 120 volts.",
        "Operating voltage for Nora's desk lamp: 12 volts.",
    ];
    assert_eq!(ask(query, &["Nora"], &rows), Some(vec![4]));
    assert_eq!(ask(query, &["Nora"], &rows[..4]), Some(vec![]));
}

#[test]
fn recognizes_possessives_lexical_equivalents_and_intervening_words() {
    assert_eq!(
        ask(
            "Can you tell me what exactly was Vera’s bike frame color?",
            &["Vera"],
            &["Vera's bike frame colour was listed as indigo."],
        ),
        Some(vec![0])
    );
    assert_eq!(
        ask(
            "What is the seal material on Hazel's flask?",
            &["Hazel"],
            &["Hazel's flask seal material is silicone.", "The flask is steel."],
        ),
        Some(vec![0])
    );
    assert_eq!(
        ask(
            "What kind of clasp is on the satchel?",
            &[],
            &["The satchel uses a magnetic clasp."],
        ),
        Some(vec![0])
    );
}

#[test]
fn requires_a_value_even_when_the_property_is_repeated() {
    let query = "What is the finish of the display cabinet?";
    let rows = [
        "What is the finish of the display cabinet?",
        "Lina asked what the finish of the display cabinet is",
        "The finish of the display cabinet was recorded.",
        "The display cabinet's finish is not matte.",
        "The display cabinet's finish is matte, not gloss.",
        "The doors close smoothly. The finish of the display cabinet is satin.",
    ];
    assert_eq!(ask(query, &[], &rows), Some(vec![4, 5]));
    assert!(missing(query, &super::super::terms(query), rows[..4].iter().copied()));
}

#[test]
fn counts_require_a_number_on_the_requested_items() {
    let query = "How many trays does Hilda's kiln hold?";
    let rows = [
        "Hilda's kiln holds trays on several shelves.",
        "Hilda's kiln was built in 2024 and holds trays on shelves.",
        "Hilda's kiln holds 4 trays.",
        "Hilda's kiln holds seven trays.",
    ];
    assert_eq!(ask(query, &["Hilda"], &rows), Some(vec![2, 3]));
    assert_eq!(
        ask(
            "How many trays exactly does the kiln hold?",
            &[],
            &["The kiln holds around 10 trays.", "The kiln holds 8–12 trays."]
        ),
        Some(vec![])
    );
}

#[test]
fn binds_verbal_price_and_duration_to_the_event() {
    let query = "How much did Reed spend on the stapler?";
    let rows = [
        "Reed bought the stapler on June 17.",
        "Reed paid for the stapler with the same card as the $8 charger.",
        "Reed purchased the stapler for $8.50.",
        "Reed paid nine dollars for the stapler.",
    ];
    assert_eq!(ask(query, &["Reed"], &rows), Some(vec![2, 3]));
    let query = "How long did the gasket installation take?";
    let rows = [
        "Gasket installation took place at noon.",
        "Gasket installation began at 2; 3 hours later the testing was over.",
        "Gasket installation took roughly 2 hours.",
    ];
    assert_eq!(ask(query, &[], &rows), Some(vec![2]));
}

#[test]
fn binds_person_answers_to_active_or_passive_author_relations() {
    assert_eq!(
        ask(
            "Who authored the hiking leaflet?",
            &[],
            &[
                "The hiking leaflet was written in 2018.",
                "Yvonne wrote the hiking leaflet.",
                "The hiking leaflet was written by Yvonne.",
            ],
        ),
        Some(vec![1, 2])
    );
}

#[test]
fn extracts_the_property_after_a_reporting_verb() {
    let rows = ["The mallet has a wooden handle.", "The mallet's head material is brass."];
    for query in [
        "What did they report as the head material of the mallet?",
        "What exactly does the report list as the head material for the mallet?",
        "Do the records give the mallet's head material?",
    ] {
        assert_eq!(ask(query, &[], &rows), Some(vec![1]), "{query}");
        assert_eq!(ask(query, &[], &rows[..1]), Some(vec![]), "{query}");
    }
    let rows = ["The kiln holds four trays.", "The trays are rectangular."];
    assert_eq!(
        ask("What did they record as the number of trays for the kiln?", &[], &rows),
        Some(vec![0])
    );
}

#[test]
fn uses_a_property_from_the_preceding_information_request() {
    let rows = ["The scale weight is in its manual.", "The scale's battery type is alkaline."];
    for query in [
        "I need the scale's battery type. What did they record?",
        "The battery type of the scale is what I am trying to identify. Do we know it?",
        "The scale needs service. What is its battery type?",
    ] {
        assert_eq!(ask(query, &["scale"], &rows), Some(vec![1]), "{query}");
    }
}

#[test]
fn does_not_inherit_a_property_from_an_unrelated_statement() {
    for query in [
        "I repaired the scale's screen. What did they record?",
        "I need to replace the scale's battery. Do we know it?",
        "I need the scale's serial number. Where was it bought?",
        "Can you record the score of the match?",
    ] {
        assert_eq!(ask(query, &[], &[]), None, "{query}");
    }
}

#[test]
fn lets_other_retrieval_paths_handle_broad_choices_and_multi_hop_questions() {
    for query in [
        "Which station did we visit on Monday?",
        "What is the name of the owner of Sophia's guesthouse?",
        "What neighborhood is the library where Ruth works in?",
        "¿Cuál es la dirección de la tienda?",
        "List everything about the equipment.",
    ] {
        assert_eq!(ask(query, &[], &["The excursion ended in Bath"]), None, "{query}");
    }
}

#[test]
fn dimensional_questions_require_a_measurement() {
    let source = [
        "The bookcase arrived on the 20th.",
        "The bookcase is two feet wide.",
        "The bookcase width is 61 cm.",
    ];
    assert_eq!(ask("How wide is the bookcase?", &[], &source), Some(vec![1, 2]));
    assert_eq!(ask("How tall is the bookcase?", &[], &source), Some(vec![]));
}
