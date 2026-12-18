use super::*;

fn matches(query: &str, observation: &str) -> bool {
    Proof::parse(query, &[]).is_some_and(|proof| proof.supports(observation, None, None))
}

#[test]
fn owner_relative_search_preserves_object_and_modifiers() {
    let names = ["Rui Vega".to_owned()];
    let box_query = "I need more violin strings. Where does Rui Vega keep the extra box?";
    assert!(supports(
        box_query,
        &names,
        "Rui Vega keeps the spare box of violin strings in the top cubby."
    ));
    assert!(!supports(
        box_query,
        &names,
        "Rui Vega keeps the spare box of cello strings beside the violin strings."
    ));
    let source = "Rui Vega hangs the spare wool mittens from the iron rail.";
    for query in [
        "Where can I pick up the extra mittens Rui Vega put away?",
        "Where do the mittens for Rui Vega's wool collection go?",
    ] {
        assert!(supports(query, &names, source), "{query}");
    }
    for query in [
        "Where can I pick up the extra hats Rui Vega put away?",
        "Where does Rui Vega keep the cotton mittens?",
        "Where do the mittens for Rui Vega's cotton collection go?",
        "Where does Rui Vega keep the extra hat?",
    ] {
        assert!(!supports(query, &names, source), "{query}");
    }
    assert!(!supports(
        "Where does Rui Vega keep the invoices?",
        &names,
        "Rui Vega keeps the folder for invoices on the side table."
    ));
}

#[test]
fn episode_questions_bind_action_time_and_item() {
    let q = Proof::parse("What did Tom mention about his flute?", &[]).unwrap();
    assert!(q.supports("I repaired my flute yesterday.", Some("Tom Hall"), None));
    assert!(!q.supports("I repaired my flute yesterday.", Some("Jan Hall"), None));
    assert!(!q.supports("I repaired my oboe yesterday.", Some("Tom Hall"), None));
    assert!(!q.supports("I repaired my oboe and Jan's flute.", Some("Tom Hall"), None));
    assert!(matches(
        "Where did Ana put the books?",
        "Ana put the unopened books under the stairs."
    ));
    assert!(matches("When did the shop sell out?", "The shop sold out on the third day."));
    let where_from = "Where did we buy the peaches?";
    assert!(matches(where_from, "We bought a bag of peaches from the river market."));
    assert!(!matches(where_from, "We bought a sketch of peaches from the river market."));
    let where_found = "Where did the missing tokens turn up?";
    assert!(matches(where_found, "Nia found the missing tokens under the desk."));
    assert!(!matches(where_found, "Nia never found the missing tokens under the desk."));
    let action = "What did Hana do with the books?";
    assert!(matches(action, "Hana packed the books in the crate."));
    assert!(!matches(action, "Hana packed the pens with the books."));
    assert!(!matches(action, "Pat packed the books in the crate."));
    let time = "When did the light return?";
    assert!(matches(time, "The log shows that the light returned at noon."));
    assert!(!matches(time, "The log shows that the light failed at noon."));
    assert!(!matches(time, "The log does not show that the light returned at noon."));
}

#[test]
fn reported_state_preserves_the_reporter_and_the_subject() {
    let q = "Which condition does the panel display for the boiler?";
    let s = "The panel reports that the boiler has been cold since Friday.";
    assert!(matches(q, s));
    assert!(matches(q, "The panel recorded the boiler as operational."));
    for (from, to) in [
        ("the boiler", "the boiler room"),
        ("panel", "manual"),
        ("reports", "might report"),
        ("has been cold", "has been"),
        ("the boiler", "the pump next to the boiler"),
    ] {
        assert!(!matches(q, &s.replace(from, to)), "{from} -> {to}");
    }
    assert!(!matches("What temperature does the panel display for the boiler?", s));
}

#[test]
fn physical_custody_is_evidence_for_the_matching_object_only() {
    let q = "Which door can Lou Ramos unlock?";
    let s = "The key to the green door stays with Lou Ramos.";
    assert!(matches(q, s));
    assert!(matches(q, "Lou Ramos has the keys for the north door."));
    for (from, to) in [
        ("the green door", "the door cabinet"),
        ("Lou Ramos", "Lou Ramos Jr"),
        ("key", "label"),
        ("stays", "might stay"),
        ("stays", "is no longer"),
    ] {
        assert!(!matches(q, &s.replace(from, to)));
    }
    assert!(!matches("Which red door can Lou Ramos unlock?", s));
    assert!(!matches("Which door may Lou Ramos unlock?", s));
}

#[test]
fn passive_lookups_bind_the_subject_and_the_participle() {
    let q = "Where is the backup journal kept?";
    assert!(matches(q, "The backup journal is kept in Oslo."));
    assert!(matches(
        "When was the annual report published?",
        "The annual report was published in April."
    ));
    for s in [
        "The backup journal is printed in Oslo.",
        "The backup journal is not kept in Oslo.",
        "The backup key is kept in Oslo.",
        "The backup journal is kept until April.",
    ] {
        assert!(!matches(q, s), "{s}");
    }
}

#[test]
fn a_subject_qualifier_can_narrow_but_not_replace_the_assertion() {
    let q = "Are passenger ferries suspended?";
    assert!(matches(q, "Passenger ferries on the River Lea are suspended until June."));
    assert!(!matches(q, "Inspections on passenger ferries are suspended until June."));
    assert!(!matches(q, "Passenger ferries on the River Lea are delayed until June."));
    let route = "Are London deliveries suspended on Tuesdays?";
    assert!(matches(route, "Deliveries to London are suspended on Tuesdays."));
    assert!(!matches(route, "Deliveries to London are suspended on Wednesdays."));
    assert!(!matches(
        "Are passenger ferries on the canal suspended?",
        "Passenger ferries on the River Lea are suspended."
    ));
}

#[test]
fn label_needs_all_anchors_in_one_phrase() {
    for query in ["copper bracelets", "copper bracelets?", "copper bracelets."] {
        assert!(matches(query, "The catalog lists copper bracelets."));
        assert!(!matches(query, "The catalog lists copper coins."));
        assert!(!matches(query, "Copper spoons, silver bracelets."));
        assert!(!matches(query, "I cataloged copper. Bracelets are next."));
    }
    assert!(matches("青い傘", "青い傘"));
}

#[test]
fn factual_question_needs_the_actor_object_and_slot() {
    let query = "Where did June repair the folding bicycle";
    for yes in [
        "June repaired the folding bicycle in the workshop.",
        "At the workshop, June repaired the folding bicycle.",
        "The folding bicycle was repaired by June in the workshop.",
    ] {
        assert!(matches(query, yes), "{yes}");
    }
    for no in [
        "Taylor repaired the folding bicycle in the workshop.",
        "June repaired the folding chair in the workshop.",
        "June repaired the bicycle in the workshop.",
        "June repaired the folding bicycle.",
        "June repaired the folding bicycle and packed the parts at the workshop.",
        "June repaired the folding bicycle while Taylor was in the workshop.",
        "Taylor repaired June in the folding bicycle workshop.",
        "The workshop repaired the folding bicycle for June.",
        "June repaired the folding bicycle in March.",
        "June repaired the folding bicycle at the workshop?",
        "June considered repairing the folding bicycle in the workshop.",
        "June repaired the folding bicycle in the workshop if the electrician was available.",
        "June did not repair the folding bicycle in the workshop.",
    ] {
        assert!(!matches(query, no), "{no}");
    }
}

#[test]
fn a_person_question_can_bind_the_actor_from_the_statement() {
    assert!(matches("Who delivered the parcel?", "Taylor delivered the parcel."));
    assert!(!matches("Who delivered the parcel?", "The parcel was delivered."));
    assert!(matches("What did Taylor deliver?", "Taylor delivered the parcel."));
    assert!(!matches("What did Taylor deliver?", "Taylor delivered."));
    assert!(matches("Which parcel did Taylor deliver?", "Taylor delivered the marked parcel."));
    assert!(!matches("Which parcel did Taylor deliver?", "Taylor delivered a sealed envelope."));
}

#[test]
fn attribution_uses_the_subject_role_or_the_actual_first_person_author() {
    let names = ["Bo Chan".into(), "Bo".into()];
    let proof = Proof::parse("What did Bo distribute?", &names).unwrap();
    assert!(proof.supports("Bo Chan distributed flyers.", None, None));
    assert!(proof.supports("I distributed flyers.", Some("Bo Chan"), None));
    assert!(!proof.supports("I distributed flyers.", Some("Nora"), None));
    assert!(!proof.supports("Nora distributed flyers to Bo Chan.", None, None));
    assert!(!proof.supports("Distributed flyers.", None, None));
}

#[test]
fn the_model_receives_only_structurally_complete_pairs() {
    let proof = Proof::parse("Where did Ana assemble the maple cabinet?", &[]).unwrap();
    let positive = "Ana completed assembly of the maple cabinet at Pier Studio.";
    assert!(!proof.supports(positive, None, None));
    let accept: Alignment = Some(|_, _| true);
    assert!(proof.supports(positive, None, accept));
    for rejected in [
        "Ana completed assembly of the maple table at Pier Studio.",
        "Ana completed assembly of the cabinet at Pier Studio.",
        "Maya completed assembly of the maple cabinet at Pier Studio.",
        "Ana completed assembly of the maple cabinet.",
        "Ana completed certification of the maple cabinet at Pier Studio.",
    ] {
        assert!(!proof.supports(rejected, None, accept), "{rejected}");
    }
}

#[test]
fn a_clipped_or_unrelated_episode_statement_cannot_supply_a_missing_value() {
    let query = "Where did Taylor deliver the parcel?";
    assert!(!matches(query, "Taylor delivered the parcel. The post office was nearby."));
    assert!(!matches(query, "... Taylor delivered the parcel at Oak..."));
    assert!(matches(query, "... wrapping. Taylor delivered the parcel at Oak Depot. Later..."));
}

#[test]
fn an_answer_is_distinct_from_the_requested_qualifier() {
    let query = "Where did June paint the sign at the station?";
    assert!(!matches(query, "June painted the sign at the station."));
    assert!(matches(query, "At the station, June painted the sign near the ticket office."));
    assert!(!matches(query, "June paints the sign near the ticket office at the station."));
}

#[test]
fn a_stranded_preposition_still_requires_its_own_complement() {
    assert!(matches("What did Mina sit on?", "Mina sat on the step."));
    assert!(!matches("What did Mina sit on?", "Mina sat in the garden."));
}

#[test]
fn symbolic_and_learned_alignment_bind_the_same_nominalization() {
    let proof = Proof::parse("Where did Ana assemble the maple cabinet?", &[]).unwrap();
    let observation = "Ana completed assembly of the maple cabinet at Pier Studio.";
    assert!(!proof.supports(observation, None, None));
    for compare in [learned::symbolic as fn(&str, &str) -> bool, learned::supports] {
        assert!(proof.supports(observation, None, Some(compare)));
        assert!(!proof.supports("Ana completed assembly of the cabinet at Pier Studio.", None, Some(compare)));
        assert!(!proof.supports("Maya completed assembly of the maple cabinet at Pier Studio.", None, Some(compare)));
        assert!(!proof.supports("Ana completed assembly of the maple cabinet.", None, Some(compare)));
    }
}

#[test]
fn selection_keeps_only_the_supporting_episode_index() {
    use crate::model::{episode::EpisodeHit, memory::EpisodeRid};

    fn snippet(text: &str) -> Snippet {
        Snippet {
            hit: EpisodeHit {
                episode: EpisodeRid(1),
                episode_ref: "e-1".into(),
                seq: 0,
                author: None,
                score: 0.0,
                at: 0,
                text: text.into(),
            },
            author_ref: None,
            author_name: None,
            text: text.into(),
        }
    }

    let unmatched = snippet("The folding bicycle was in the workshop.");
    let incomplete = snippet("June repaired the folding bicycle.");
    let supported = snippet("June repaired the folding bicycle in the workshop.");
    let query = "Where did June repair the folding bicycle?";
    assert!(matches!(
        select(query, &[], &[], &[(3, &unmatched), (5, &incomplete)]),
        Decision::Abstain
    ));
    assert!(matches!(
        select(query, &[], &[], &[(3, &unmatched), (5, &incomplete), (8, &supported)]),
        Decision::Supported { memories, snippets, conflict: false } if memories.is_empty() && snippets == [8]
    ));
}

#[test]
fn a_more_specific_object_cannot_rebind_the_requested_head() {
    assert!(matches("Where did Ana put the books?", "Ana put the heavy books on the counter."));
    assert!(!matches("Where did Ana put the books?", "Ana put the book covers on the counter."));
    assert!(!matches(
        "Where did Ana put the red books?",
        "Ana put the green books on the counter."
    ));
    assert!(!matches("Where did Ana put the books?", "Ana put the books on Monday."));
    assert!(!matches(
        "Where did Ana assemble the motor?",
        "Ana denied having assembled the motor at the workshop."
    ));
}

#[test]
fn account_needs_speaker_and_topic() {
    let proof = Proof::parse("What did Yan share about painting?", &[]).unwrap();
    let statement = "I like painting in the morning.";
    assert!(proof.supports(statement, Some("Yan"), None));
    assert!(!proof.supports(statement, Some("Yana"), None));
    assert!(!proof.supports("Mary told Yan about painting.", None, None));
    assert!(!proof.supports("Yan has been painting all week.", Some("Mary"), None));
    assert!(!proof.supports("I like running in the morning.", Some("Yan"), None));
    assert!(proof.supports("Yan takes a painting class on Fridays.", None, None));
}

#[test]
fn a_placement_is_about_a_particular_object_and_owner() {
    let proof = Proof::parse("Where can I find the yellow rope that Yan keeps?", &["Yan".into()]).unwrap();
    assert!(proof.supports("Yan hangs the yellow rope on the hook.", None, None));
    for wrong in [
        "Jon hangs the yellow rope on the hook.",
        "Yan hangs the yellow tape on the hook.",
        "Yan hangs the blue rope on the hook.",
        "Yan will hang the yellow rope on the hook.",
        "Yan hangs the yellow rope on Thursday.",
    ] {
        assert!(!proof.supports(wrong, None, None), "{wrong}");
    }
}

#[test]
fn fronted_context_keeps_the_requested_time_and_location_bound() {
    let q = "Was the entrance locked in the evening?";
    assert!(matches(q, "At the evening inspection, the entrance was locked."));
    assert!(!matches(q, "After the evening inspection, the entrance was locked."));
    assert!(!matches(q, "At the evening inspection, the corridor was locked."));
    let venue = "Where did Hana rent the autumn conference room?";
    assert!(matches(venue, "For the autumn conference, Hana rented Bay House for the room."));
    assert!(!matches(venue, "For the spring conference, Hana rented Bay House for the room."));
    assert!(!matches(venue, "For the autumn conference, Hana rented a projector for the room."));
}

#[test]
fn container_nouns_intransitive_storage_and_temporal_subordinates_keep_object_and_scope() {
    let owner = vec!["Maren Cole".into()];
    let p_container = Proof::parse("Where does someone get replacement receipt paper for Maren Cole's counter?", &owner).unwrap();
    assert!(p_container.supports(
        "The roll of spare receipt paper for Maren Cole's counter lives in the supply drawer behind the register.",
        None,
        None
    ));
    for wrong in [
        "The roll of spare printer ink for Maren Cole's counter lives in the supply drawer behind the register.",
        "The roll of spare receipt paper for Devon Cho's counter lives in the supply drawer behind the register.",
        "The roll of spare receipt paper for Maren Cole's counter lives on Tuesday.",
    ] {
        assert!(!p_container.supports(wrong, None, None), "{wrong}");
    }

    let p_sub = Proof::parse("Where does Maren Cole put wet umbrellas once a storm passes?", &owner).unwrap();
    assert!(p_sub.supports(
        "After a storm passes, Maren Cole hangs wet umbrellas in the tiled drying alcove.",
        None,
        None
    ));
    for wrong in [
        "After a storm passes, Maren Cole hangs dry coats in the tiled drying alcove.",
        "After a storm passes, Devon Cho hangs wet umbrellas in the tiled drying alcove.",
        "Before a storm passes, Maren Cole hangs wet umbrellas on Tuesday.",
    ] {
        assert!(!p_sub.supports(wrong, None, None), "{wrong}");
    }

    // Noun homonyms of storage verbs ("set"), copular "Where's ...", and "go at the end of ..."
    let p_set = Proof::parse(
        "I need more characters for the price board. Where does Maren Cole leave the backup set?",
        &owner,
    )
    .unwrap();
    assert!(p_set.supports(
        "Maren Cole keeps the spare set of price board letters in the blue envelope beneath the scale.",
        None,
        None
    ));
    assert!(!p_set.supports(
        "Maren Cole keeps the spare box of receipts in the blue envelope beneath the scale.",
        None,
        None
    ));

    let p_wheres = Proof::parse(
        "Where's the backup roll of address labels when Maren Cole is out delivering?",
        &owner,
    )
    .unwrap();
    assert!(p_wheres.supports(
        "The roll of spare address labels stays in the grey flap pocket of Maren Cole's vest during her round.",
        None,
        None
    ));
    assert!(!p_wheres.supports(
        "The roll of spare tape stays in the grey flap pocket of Maren Cole's vest during her round.",
        None,
        None
    ));

    let p_go = Proof::parse(
        "Where do the cleaned scoring tools go at the end of Maren Cole's morning bake?",
        &owner,
    )
    .unwrap();
    assert!(p_go.supports(
        "After scoring the morning loaves, Maren Cole hangs the cleaned scoring tools on the two-prong rack next to the peels.",
        None,
        None
    ));
    assert!(!p_go.supports(
        "After scoring the morning loaves, Maren Cole hangs the wooden spoons on the two-prong rack next to the peels.",
        None,
        None
    ));
}
