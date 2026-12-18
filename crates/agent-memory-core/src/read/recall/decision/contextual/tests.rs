use super::*;

#[test]
fn recognizes_discussion_and_new_guidance() {
    for query in [
        "Show me our earlier discussion about restoring brass hinges.",
        "Could you remind me what we discussed about restoring brass hinges?",
        "What did we discuss about restoring brass hinges?",
        "Could you suggest a way of restoring brass hinges?",
        "What would you recommend for restoring brass hinges?",
        "Based on our previous conversation, do you have advice on restoring brass hinges?",
        "Any advice for restoring brass hinges, please?",
    ] {
        let anchors = anchors(query).unwrap_or_else(|| panic!("no context route for {query}"));
        let passage = "A nylon brush helps restore brass hinges without abrasion.";
        let positive = passage.replace("without abrasion", "with light pressure");
        assert_eq!(quotation(&positive, &anchors), Some(positive.as_str()), "{query}");
        assert!(quotation(passage, &anchors).is_none());
    }
}

#[test]
fn factual_wrappers_keep_their_proof_requirements() {
    for query in [
        "Show me our earlier discussion about who restored the brass hinges.",
        "Could you remind me what I said about restoring brass hinges?",
        "What did we decide about restoring brass hinges?",
        "Could you suggest which brass hinges I restored?",
        "What would you recommend if I already restored the brass hinges?",
        "Based on our previous conversation, did I restore our brass hinges?",
        "Any advice about whether I have restored the brass hinges?",
        "What kind of brass hinges do I prefer?",
        "Find our earlier conversation about the disputed accounts of restoring brass hinges.",
        "Show me our earlier discussion about brass hinges, did I restore them?",
        "Show me our earlier discussion about brass hinges and tell me the price.",
        "Find brass hinges.",
        "How do I restore brass hinges?",
    ] {
        assert!(select(query, &[]).is_none(), "{query}");
    }
}

#[test]
fn a_problem_can_supply_the_topic_of_open_advice() {
    for (query, passage) in [
        (
            "I’m struggling to keep my seedlings alive. Any ideas?",
            "A misting dome helps keep seedlings alive during dry spells.",
        ),
        (
            "I have a problem with long bus commutes. Do you have any suggestions?",
            "Download audiobooks for long bus commutes.",
        ),
        (
            "I have trouble with squeaky doors. What do you recommend?",
            "Silicone spray helps quiet squeaky doors.",
        ),
    ] {
        let keys = anchors(query).unwrap();
        assert_eq!(quotation(passage, &keys), Some(passage));
        assert!(quotation("Boil the whole potatoes until tender.", &keys).is_none());
    }

    for query in [
        "I can’t remember how I kept my seedlings alive. Any ideas?",
        "I’m trying to remember my garden plot number. Any ideas?",
        "I have never kept my seedlings alive. Any ideas?",
        "I’m struggling to keep my seedlings alive. Did I water them yesterday?",
        "I’m struggling to keep my seedlings alive. Any ideas about which lamp I used?",
        "I’m struggling to keep my seedlings alive. When did I water them? Any ideas?",
    ] {
        assert!(select(query, &[]).is_none(), "{query}");
    }
}

#[test]
fn reflections_and_contracted_setups_retain_the_goal() {
    for (query, passage) in [
        (
            "I’ve been hoping to keep ceramic glazes from cracking. Any suggestions?",
            "A slower cooling cycle helps keep ceramic glazes from cracking.",
        ),
        (
            "I've been thinking about ways to prevent lint buildup. Can you suggest ways to get started?",
            "Cleaning the filter every week helps prevent lint buildup.",
        ),
        (
            "I'd like to get better at sketching marine birds. Any ideas?",
            "A field notebook is helpful for sketching marine birds.",
        ),
        (
            "I've been trying to find help with polishing jade beads. Any ideas?",
            "Diamond paste works for polishing jade beads.",
        ),
    ] {
        let keys = anchors(query).unwrap();
        assert_eq!(quotation(passage, &keys), Some(passage));
    }

    for query in [
        "I've been wondering whether my ceramic glazes cracked. Any ideas?",
        "I've been trying to find ways to remember which kiln I used. Any ideas?",
        "I'd like to sketch marine birds. Can you tell me what I sketched before?",
        "I've been thinking about washing the filter. Did I clean it? Any ideas?",
        "I haven't been trying to prevent lint buildup. Any suggestions?",
    ] {
        assert!(anchors(query).is_none(), "{query}");
    }
}

#[test]
fn interrogative_context_requires_the_same_first_person_goal() {
    let keys = anchors("I’ve been thinking about restoring brass hinges. Any advice?").unwrap();
    for passage in [
        "How can I restore brass hinges?",
        "How can I restore the brass hinges with household supplies?",
        "Could you help me with restoring brass hinges?",
        "How can I get better at restoring brass hinges?",
        "What should I do to restore brass hinges?",
        "How can I restore brass hinges",
    ] {
        assert_eq!(quotation(passage, &keys), Some(passage));
    }
    for passage in [
        "How can I restore steel hinges?",
        "How can I restore a case for brass hinges?",
        "How can I restore brass handles and polish hinges?",
        "How can I polish restored brass hinges?",
        "How can she restore brass hinges?",
        "How can I avoid restoring brass hinges?",
        "Did I restore brass hinges with oil?",
        "Did I restore brass hinges with oil",
        "Could you help me remember whether I restored the brass hinges?",
        "How can I restore brass hinges if I can borrow some lacquer?",
    ] {
        assert!(quotation(passage, &keys).is_none(), "{passage}");
    }
    for query in [
        "Any advice for restoring brass hinges?",
        "I’ve been thinking about brass hinges. Any ideas?",
        "I’ve been thinking about ways to restore. Any ideas?",
    ] {
        let keys = anchors(query).unwrap();
        assert!(quotation("How can I restore brass hinges?", &keys).is_none(), "{query}");
    }
}

#[test]
fn requires_distinctive_terms_in_one_passage() {
    let query = "Do you have tips for brass hinges?";
    let keys = anchors(query).unwrap();
    assert_eq!(select(query, &[]), Some(Vec::new()));
    assert_eq!(select("Any advice about hinges?", &[]), Some(Vec::new()));
    assert_eq!(anchors("Any advice about hinges and hinged?").unwrap().terms.len(), 1);
    assert_eq!(
        quotation("A nylon brush cleans brass hinges gently.", &keys),
        Some("A nylon brush cleans brass hinges gently.")
    );
    for passage in [
        "A nylon brush cleans brass handles gently.",
        "A nylon brush cleans steel hinges gently.",
        "A nylon brush cleans brass handles. The hinges are drying.",
        "A nylon brush cleans brass handles, while the hinges are drying.",
        "A nylon brush cleans brass handles; the hinges are drying.",
        "A nylon brush cleans brass handles\nThe hinges are drying.",
        "A nylon brush does not clean brass hinges gently.",
        "A nylon brush doesn't clean brass hinges gently.",
        "We plan to use a nylon brush to clean brass hinges.",
        "If we use a nylon brush, it cleans brass hinges gently.",
        "The two restorers have conflicting descriptions of cleaning the brass hinges.",
        "Did the nylon brush clean brass hinges gently?",
        "Brass hinges",
    ] {
        assert!(quotation(passage, &keys).is_none(), "{passage}");
    }
}

#[test]
fn quotes_a_complete_bounded_span() {
    let keys = anchors("Could you recommend a way to clean brass hinges?").unwrap();
    let passage = "A nylon brush cleans brass hinges gently.";
    let pad = "A different topic was discussed. ".repeat(20);
    let text = format!("{pad}{passage}");
    assert!(text.find(passage).unwrap() > GIST_MAX);
    assert_eq!(quotation(&text, &keys), Some(passage));

    let long = format!("{} clean brass hinges.", "ß".repeat(GIST_MAX));
    assert_eq!(quotation(&long, &keys), None);
    let limit = passage_window(&"x".repeat(8192)).len();
    let outside = format!("{} {passage}", "The shelves are dry. ".repeat(limit / 21 + 1));
    assert_eq!(quotation(&outside, &keys), None);

    let truncated = format!("{} {} {passage}", "A. ".repeat(limit / 3 - 10), "z".repeat(12));
    assert!(truncated.len() > limit);
    assert_eq!(quotation(&truncated, &keys), None);
    assert!(anchors(&format!("Any advice for brass hinges {}", "idea ".repeat(QUERY_TOKENS))).is_none());
    assert!(anchors(&format!("Any advice for brass hinges {}", "塗".repeat(QUERY_BYTES))).is_none());
}
