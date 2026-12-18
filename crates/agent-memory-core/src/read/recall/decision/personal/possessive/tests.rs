use super::*;

fn reading(query: &str, text: &str) -> Option<Answer> {
    let words = words(query)?;
    Question::parse(&words)?.answer(text)
}

#[test]
fn explicit_preferred_properties_can_precede_or_follow_the_copula() {
    let query = "What material are my preferred winter mittens";
    for sentence in [
        "Aluminium is my preferred material for winter mittens",
        "My preferred material for winter mittens is aluminium",
        "Aluminum is still my preferred material for winter mittens",
        "Aluminum has always been my preferred material for winter mittens",
        "My preferred material for winter mittens has long been aluminium",
    ] {
        assert!(
            matches!(reading(query, sentence), Some(Answer::Value(key)) if key == "aluminum"),
            "{sentence}"
        );
    }
}

#[test]
fn scope_owner_and_explicit_preference_must_agree() {
    let query = "What brand are my favourite new touring-skates";
    let good = "Northglide is my favorite brand for new touring skates";
    assert!(matches!(reading(query, good), Some(Answer::Value(key)) if key == "northglide"));
    for (from, to) in [
        ("my", "our"),
        ("my", "her"),
        ("favorite brand", "brand"),
        ("new touring skates", "touring skates"),
        ("new touring skates", "new touring skate boots"),
        ("new touring skates", "new touring skates for wet trails"),
        ("new touring skates", "new figure skates"),
        ("Northglide is", "Northglide might be"),
        ("Northglide is", "Northglide was"),
        ("Northglide", "Unknown"),
        ("Northglide", "Tentative Northglide"),
    ] {
        assert!(reading(query, &good.replace(from, to)).is_none(), "{from} -> {to}");
    }
    assert!(reading(query, "Northglide is the brand of my new touring skates").is_none());
    assert!(reading("What brand are my new touring skates", good).is_none());
    assert!(matches!(
        reading("What brand are my new touring skates", "Northglide is the brand of my new touring skates"),
        Some(Answer::Value(key)) if key == "northglide"
    ));
}

#[test]
fn definite_denials_supply_no_value() {
    let query = "What material is my preferred umbrella canopy";
    for sentence in [
        "Cotton is not my preferred material for umbrella canopy",
        "Cotton isn't my preferred material for umbrella canopy",
        "Cotton is no longer my preferred material for umbrella canopy",
        "Cotton has never been my preferred material for umbrella canopy",
        "Cotton hasn’t been my preferred material for umbrella canopy",
    ] {
        assert!(matches!(reading(query, sentence), Some(Answer::Denied)), "{sentence}");
    }
}

#[test]
fn normalizes_the_spelling_of_explicit_facet_labels() {
    assert!(matches!(
        reading("What colour is my favourite studio chair", "Grey is my favorite color for studio chair"),
        Some(Answer::Value(key)) if key == "gray"
    ));
}
