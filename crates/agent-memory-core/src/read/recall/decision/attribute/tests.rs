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
fn agentive_noun_preserves_the_action_and_additional_modifiers() {
    let q = "What is the developing agent of Finch Film?";
    let rows = [
        "For Finch Film, the developer is phenidone.",
        "For Finch Film, the fixer is thiosulfate.",
        "For Moss Film, the developer is hydroquinone.",
    ];
    assert_eq!(ask(q, &[], &rows), Some(vec![0]));
    assert_eq!(
        ask("What is the secondary developing agent of Finch Film?", &[], &rows),
        Some(vec![])
    );
}

#[test]
fn field_labels_preserve_owner_compound_and_reporter() {
    let rows = [
        "For Lake Hall, the entry code is 674.",
        "For Pine Hall, the exit code is 979.",
        "For Pine Hall, the entry code is 823.",
    ];
    for q in [
        "Regarding Pine Hall, what was recorded under entry code?",
        "Can you check the entry code that they reported for Pine Hall?",
        "For Pine Hall, which value was listed under entry code?",
    ] {
        assert_eq!(ask(q, &[], &rows), Some(vec![2]), "{q}");
    }
    for q in [
        "Can you check the entry code Casey reported for Pine Hall?",
        "For Pine Hall, what is recorded under roof code?",
    ] {
        assert!(ask(q, &[], &rows).is_none_or(|x| x.is_empty()), "{q}");
    }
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
    let rows = [
        "The east hall had five empty chairs.",
        "The east hall had five tables and empty chairs.",
        "The west hall had four empty chairs.",
    ];
    assert_eq!(ask("How many chairs in the east hall were empty?", &[], &rows), Some(vec![0]));
    let rows = [
        "The first shipment had three faulty units.",
        "The second shipment had three faulty units.",
    ];
    assert_eq!(ask("How many items in the first shipment were faulty?", &[], &rows), Some(vec![0]));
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

#[test]
fn long_object_qualifiers_remain_part_of_the_question() {
    let query = "What is the price of the refurbished floor polisher from the community center for the summer maintenance workshop?";
    let rows = [
        "The refurbished floor polisher from the community center for the summer maintenance workshop was delivered on 16 June.",
        "The refurbished floor polisher from the community center for the summer maintenance workshop has a price sheet.",
        "The refurbished floor polisher from the community center for the winter maintenance workshop costs $180.",
        "The refurbished floor polisher from the community center for the summer maintenance workshop costs $180.",
    ];
    assert_eq!(ask(query, &[], &rows), Some(vec![3]));
}

#[test]
fn money_and_duration_follow_the_requested_relation() {
    let rows = [
        "Rudy handed the clarinet over to the instrument shop for a quote.",
        "The instrument shop quoted a turnaround of 12 days to mend the clarinet.",
        "The instrument shop quoted $95 to mend the clarinet.",
    ];
    assert_eq!(
        ask("What price did the instrument shop quote to mend the clarinet?", &[], &rows),
        Some(vec![2])
    );
    let rows = [
        "The shop repaired the turntable in November.",
        "The warranty on the turntable was filed with a 90-day service notice.",
        "The turntable includes a three-year guarantee.",
        "The turntable is guaranteed for 24 months.",
    ];
    assert_eq!(ask("How long is the warranty on the turntable?", &[], &rows), Some(vec![2, 3]));
}

#[test]
fn a_perfect_question_requires_a_statement_about_the_action() {
    let query = "Has the review board approved the workshop layout?";
    let rows = [
        "The workshop layout was sent to the review board for approval.",
        "The review board discussed whether to approve the workshop layout.",
        "The review board plans to approve the workshop layout next Monday.",
        "The review board approved the workshop layout on Monday.",
        "The review board has not approved the workshop layout.",
        "The review board noted that a vendor approved the workshop layout.",
    ];
    assert_eq!(ask(query, &[], &rows), Some(vec![3, 4]));
}

#[test]
fn asks_for_the_date_of_the_requested_event() {
    let query = "On what date is the registrar due to inspect the repaired trailer?";
    let rows = [
        "The registrar will inspect the repaired trailer once the staff return on 3 June.",
        "The repaired trailer was delivered to the registrar on 5 May for an inspection.",
        "The registrar is scheduled to inspect the repaired trailer on 7 May.",
        "On May 7, the registrar is due to inspect the repaired trailer.",
    ];
    assert_eq!(ask(query, &[], &rows), Some(vec![2, 3]));
}

#[test]
fn a_reporter_cannot_supply_ownership_to_another_persons_property() {
    let query = "What is the finish on Dario's sideboard?";
    let mut topic = super::super::terms(query);
    topic.remove(&fts::stem("dario"));
    let question = parse(query, &topic).unwrap();
    let names = ["Dario".to_owned()];
    assert!(question
        .support("Dario reports that Mira's sideboard finish is satin.", &names, true)
        .is_none());
    assert!(question
        .support("Mira reports that Dario's sideboard finish is satin.", &names, true)
        .is_some());
}

#[test]
fn recognizes_a_performer_when_the_role_is_explicit() {
    let rows = [
        "The organizer asked the actor playing Cassius in the spring production to arrive early.",
        "Monica plays Cassius in the spring production.",
        "Cassius is played by Selma in the spring production.",
    ];
    assert_eq!(ask("Who plays Cassius in the spring production?", &[], &rows), Some(vec![1, 2]));
}

#[test]
fn action_specific_dates_and_transfers_need_local_evidence() {
    let query = "Did Rae sell the painting?";
    assert_eq!(
        ask(query, &["Rae"], &["Rae sold the painting.", "Blake sold the painting to Rae."]),
        Some(vec![0])
    );
    for (q, yes, no) in [
        (
            "When does the pass expire?",
            "The pass expires on June 1.",
            "We purchased the pass on June 1.",
        ),
        (
            "When was the old piano delivered?",
            "The old piano was delivered on 3 July.",
            "An offer for the old piano was made on 3 July.",
        ),
        (
            "Did Jamie sell the portrait?",
            "Jamie sold the portrait.",
            "Jamie hoped to sell the portrait.",
        ),
        (
            "At what rate did the pump operate?",
            "The pump operated at a rate of 18 litres per minute.",
            "The pump operated all summer.",
        ),
        (
            "What ratio of water and syrup did we use?",
            "The ratio of water and syrup we used was two to one.",
            "We used water and syrup.",
        ),
    ] {
        assert_eq!(ask(q, &[], &[no, yes]), Some(vec![1]), "{q}");
    }
}

#[test]
fn a_measure_belongs_to_the_requested_event_and_performer() {
    let rows = [
        "Hugo fired the clay owl at 980°C.",
        "Hugo fired the clay owl at 1760 degrees Fahrenheit.",
        "Hugo fired the clay owl after the spare kiln reached 980°C.",
        "Hugo discussed the clay owl. Fran fired the clay owl at 980°C.",
        "Hugo intends to fire the clay owl at 980°C.",
        "Hugo fired the clay owl at 8 in the morning.",
    ];
    for query in [
        "What temperature did Hugo fire the clay owl at?",
        "At what temperature did Hugo fire the clay owl?",
    ] {
        assert_eq!(ask(query, &["Hugo"], &rows), Some(vec![0, 1]), "{query}");
        assert_eq!(ask(query, &["Hugo"], &rows[2..]), Some(vec![]), "{query}");
    }
}

#[test]
fn asks_for_the_occurrence_in_either_voice() {
    let rows = [
        "The hygienist cleared the treatment room.",
        "The treatment room was cleared by the hygienist.",
        "The hygienist did not clear the treatment room.",
        "The hygienist intends to clear the treatment room.",
        "The hygienist said that the porter cleared the treatment room.",
        "The hygienist cleared the trolley near the treatment room.",
        "The treatment room was cleared for the hygienist.",
    ];
    for query in [
        "Did the hygienist clear the treatment room?",
        "Has the hygienist cleared the treatment room?",
    ] {
        assert_eq!(ask(query, &[], &rows), Some(vec![0, 1, 2]), "{query}");
        assert_eq!(ask(query, &[], &rows[3..]), Some(vec![]), "{query}");
    }
    assert_eq!(ask("Has the treatment room been cleared?", &[], &rows[..2]), Some(vec![0, 1]));
}

#[test]
fn dates_and_units_must_be_attached_to_the_requested_value() {
    for (query, yes, no) in [
        (
            "What year was the projection booth built?",
            "The projection booth was built in 1986.",
            "The projection booth was built after the inspector relocated in 1986.",
        ),
        (
            "How much does the counterweight weigh?",
            "The counterweight weighs 12.5kg.",
            "The counterweight has a label for a 12.5kg bracket.",
        ),
        (
            "What's the number of vials in the foam rack?",
            "The foam rack contains seven vials.",
            "The vials in the foam rack are seven inches tall.",
        ),
    ] {
        assert_eq!(ask(query, &[], &[no, yes]), Some(vec![1]), "{query}");
    }
}

#[test]
fn a_named_possessor_can_qualify_the_measured_subject() {
    let rows = [
        "Owen's postage meter accepts 25-cent coins.",
        "Zoe's postage meter accepts 25-cent coins.",
        "Owen's postage meter is next to a 25-cent sticker.",
    ];
    let query = "What coin denomination does Owen's postage meter currently accept?";
    assert_eq!(ask(query, &["Owen"], &rows), Some(vec![0]));
    assert_eq!(ask(query, &["Owen"], &rows[1..]), Some(vec![]));
}

#[test]
fn linked_and_elapsed_questions_keep_their_own_decision_paths() {
    for query in [
        "Which ceramicist made the tile and what studio employs her?",
        "What is the maker's name and what city does she work in?",
        "How long after the cart arrived did unloading start?",
    ] {
        assert_eq!(ask(query, &[], &[]), None, "{query}");
    }
}

#[test]
fn a_copula_before_a_named_subject_does_not_create_an_action() {
    let q = "Can you tell me what the water temperature actually is for Lake Rose?";
    let good = "For Lake Rose, the water temperature is twenty degrees Celsius.";
    let other = "For Lake Moon, the water temperature is twenty degrees Celsius.";
    let missing = "Lake Rose has an automated water temperature sensor.";
    assert_eq!(ask(q, &[], &[good, other, missing]), Some(vec![0]));
}

#[test]
fn counted_subjects_require_an_attached_action_and_local_count() {
    let rows = [
        "Eight volunteers staffed the garden showcase.",
        "The volunteers staffed the garden showcase for eight hours.",
        "Eight volunteers watched while the interns staffed the garden showcase.",
        "The volunteers staffed the garden showcase, which had eight exhibits.",
        "Six people staffed the garden showcase and volunteers attended.",
    ];
    assert_eq!(ask("How many volunteers staffed the garden showcase?", &[], &rows), Some(vec![0]));
}

#[test]
fn event_confirmation_requires_more_than_a_reservation() {
    let rows = [
        "The monthly tour went ahead.",
        "Eli booked the monthly tour.",
        "The monthly tour might go ahead.",
        "The monthly tour guide went ahead.",
    ];
    assert_eq!(ask("Did the monthly tour go ahead?", &[], &rows), Some(vec![0]));
    let rows = [
        "The monthly tour occurred.",
        "A postponement of the monthly tour occurred.",
        "The monthly tour was scheduled.",
    ];
    assert_eq!(ask("Did the monthly tour happen?", &[], &rows), Some(vec![0]));
    let rows = ["The monthly tour took place.", "The monthly tour will take place."];
    assert_eq!(ask("Did the monthly tour take place?", &[], &rows), Some(vec![0]));
}

#[test]
fn categories_require_a_value_in_the_observation() {
    let rows = ["The cable grade is C7.", "The cable is coiled.", "Mina checked the cable grade."];
    assert_eq!(ask("Which grade is the cable?", &[], &rows), Some(vec![0]));
}

#[test]
fn payment_amount_binds_the_payer_and_the_purchase() {
    let rows = [
        "Maren purchased the field recorder for $1,275.",
        "Maren paid 1275 dollars for the field recorder.",
        "Maren paid $1275 for a case for the field recorder.",
        "Maren paid $1275 for the microphone and reserved the field recorder.",
        "Maren's assistant paid $1275 for the field recorder.",
        "Maren will pay $1275 for the field recorder.",
        "Maren paid for the field recorder in March.",
        "Maren requested a quote for the field recorder.",
    ];
    for query in [
        "How much did Maren pay for the field recorder?",
        "What did Maren pay for the field recorder?",
    ] {
        assert_eq!(ask(query, &["Maren"], &rows), Some(vec![0, 1]), "{query}");
    }
}

#[test]
fn capacity_and_amount_require_local_compatible_units() {
    let rows = [
        "The rain barrel has a capacity of 500 litres.",
        "The rain barrel holds 500L.",
        "The rain barrel is 500 millimetres deep.",
        "The rain barrel has a label that lists its capacity.",
        "The rain barrel is beside a cistern that holds 750 litres.",
        "The rain barrel's capacity was checked after holding a workshop for 20 people.",
    ];
    assert_eq!(ask("What is the rain barrel's capacity?", &[], &rows), Some(vec![0, 1]));
    assert_eq!(ask("How deep is the rain barrel?", &[], &rows), Some(vec![2]));
    assert_eq!(ask("How many centimetres deep is the rain barrel?", &[], &rows), Some(vec![2]));
    let rows = [
        "The generator used 5.2L of biodiesel.",
        "The generator used biodiesel for five hours.",
        "The generator used five litres of gasoline before switching to biodiesel.",
        "The generator's fuel hose was replaced.",
    ];
    assert_eq!(ask("How much biodiesel did the generator use?", &[], &rows), Some(vec![0]));
}

#[test]
fn a_decision_and_its_execution_are_separate_actions() {
    let rows = [
        "The council decided to move the clinic.",
        "The council chose to move the clinic.",
        "The council discussed a request to move the clinic.",
        "The council planned to decide whether to move the clinic.",
        "The council chose to move the clinic entrance.",
        "The advisory council decided to move the clinic.",
        "The council moved the clinic.",
    ];
    assert_eq!(ask("Did the council decide to move the clinic?", &[], &rows), Some(vec![0, 1]));
    assert_eq!(ask("Did the council move the clinic?", &[], &rows), Some(vec![6]));
    assert_eq!(ask("Was the clinic moved?", &[], &rows), Some(vec![6]));
}

#[test]
fn a_predicative_measure_needs_its_subject_and_its_unit_dimension() {
    let rows = [
        "The ballast is 4.5 kg.",
        "The ballast is a 4.5 kg counterweight.",
        "The ballast is beside a counterweight that is 4.5 kg.",
        "The ballast will be 4.5 kg.",
        "The ballast is not 4.5 kg.",
        "The ballast is 4.5 metres.",
        "The ballast is 4.5 pounds.",
        "The ballast is estimated to be 4.5 kg.",
        "The ballast's case is 4.5 kg.",
    ];
    assert_eq!(ask("What is the weight of the ballast", &[], &rows), Some(vec![0]));
    assert_eq!(ask("How heavy is the ballast?", &[], &rows), Some(vec![0]));
    assert_eq!(ask("How wide is the ballast?", &[], &rows), Some(vec![]));
    assert_eq!(
        ask(
            "What voltage is the adapter?",
            &[],
            &["The adapter is 24 V.", "The adapter is 24 W."]
        ),
        Some(vec![0])
    );
}

#[test]
fn a_construction_and_a_material_label_bind_the_same_facet() {
    let rows = [
        "The garden bench is constructed from larch.",
        "The garden bench's material is oak.",
        "The garden bench's leg is constructed from larch.",
        "The garden bench is beside a larch planter.",
        "The garden bench is made from larch if enough is available.",
        "The garden bench is to be made of larch.",
        "The garden bench is made of an unspecified material.",
    ];
    for query in ["What is the material of the garden bench?", "What is the garden bench made of?"] {
        assert_eq!(ask(query, &[], &rows), Some(vec![0, 1]), "{query}");
    }
}

#[test]
fn nominal_facet_binds_to_the_bearer_instead_of_the_neighboring_object() {
    let rows = [
        "The writing desk has a satin finish.",
        "Finish of the writing desk: satin.",
        "The writing desk faces the sideboard's satin finish.",
        "The cabinet for the writing desk has a satin finish.",
        "The writing desk has a drawer with a satin finish.",
        "The writing desk arrived next to a cabinet, which has a satin finish.",
        "The writing desk has a finish pending inspection.",
        "The cabinet's finish is satin beside the writing desk.",
        "The writing desk has a satin finish if the sample was approved.",
        "If the new varnish can be ordered, the writing desk's finish is satin.",
    ];
    assert_eq!(ask("What is the finish of the writing desk?", &[], &rows), Some(vec![0, 1]));
}

#[test]
fn only_the_speaker_can_attest_a_first_person_episode_assertion() {
    let query = "What is Alina's stool made of?";
    let mut topic = super::super::terms(query);
    topic.remove(&fts::stem("alina"));
    let parsed = parse(query, &topic).unwrap();
    let names = ["Alina".into()];
    let snippet = "My stool is made of ash.";
    assert!(parsed.support_snippet(snippet, &names, true).is_some());
    assert!(parsed.support_snippet(snippet, &names, false).is_none());
    assert!(parsed
        .support_snippet("Alina says that Rowan's stool is made of ash.", &names, false)
        .is_none());
    assert!(parsed
        .support_snippet("Rowan says that Alina's stool is made of ash.", &names, false)
        .is_some());
}

#[test]
fn a_named_bearer_can_supply_the_whole_construction_subject() {
    let query = "What is the Atrium Bench made of?";
    let mut topic = super::super::terms(query);
    for stem in fts::terms("Atrium Bench") {
        topic.remove(&stem);
    }
    let question = parse(query, &topic).unwrap();
    let names = ["Atrium Bench".into()];
    assert!(question.support("The Atrium Bench is made of oak.", &names, false).is_some());
    assert!(question.support("The Atrium Bench's leg is made of oak.", &names, false).is_none());
}
