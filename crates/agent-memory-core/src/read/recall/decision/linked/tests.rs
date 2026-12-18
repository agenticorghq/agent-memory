use super::{handoff::Question, request};

#[test]
fn a_coordinated_request_binds_the_recipient_before_using_their_location() {
    let text = "Who did Pia Voss give the case file to, and then where did they leave it?";
    let q = request(text).unwrap();
    assert_eq!(q.second, "where did they leave it?");
    let sender = vec!["Pia Voss".into()];
    let recipient = vec!["Ned Bell".into()];
    let first = Question::parse(q.first, &sender).unwrap();
    assert!(first.binds("Pia Voss gave the case file to Ned Bell.", &recipient));
    assert!(first.binds("Pia Voss gave Ned Bell the case file.", &recipient));
    assert!(first.binds("The case file was given to Ned Bell by Pia Voss.", &recipient));
    for text in [
        "Ned Bell gave the case file to Pia Voss.",
        "The case file was given to Pia Voss by Ned Bell.",
        "Pia Voss gave the case file to Ned Bell's assistant.",
        "Pia Voss showed the case file to Ned Bell.",
        "Pia Voss gave the shipping file to Ned Bell.",
        "Pia Voss did not give the case file to Ned Bell.",
        "Pia Voss gave the case file to Ivo Bell. She works with Ned Bell.",
        "Did Pia Voss give the case file to Ned Bell?",
    ] {
        assert!(!first.binds(text, &recipient), "{text}");
    }
    let text = "Ned Bell left the case file in the lockbox.";
    assert_eq!(first.placement(q.second, text, &recipient), Some(true));
    for (from, to) in [
        ("Ned Bell", "Pia Voss"),
        ("Ned Bell", "Ned Bell's assistant"),
        ("case file", "case file label"),
        ("left", "opened"),
        ("in the lockbox", "on Friday"),
        ("in the lockbox", "by mistake"),
        ("in the lockbox", "at random"),
        ("left", "might have left"),
    ] {
        assert_eq!(
            first.placement(q.second, &text.replace(from, to), &recipient),
            Some(false),
            "{from} -> {to}"
        );
    }
}

#[test]
fn a_delegated_task_has_to_match_the_bridge_and_its_arguments() {
    let q = request("Who did Glen ask to file the signed forms, then where does she keep her signed copies?").unwrap();
    let first = Question::parse(q.first, &["Glen".into()]).unwrap();
    let bridge = vec!["Mai Fox".into()];
    let given = "Glen asked Mai Fox to file the signed forms.";
    assert!(first.binds(given, &bridge));
    assert!(first.binds("Mai Fox was asked by Glen to file the signed forms.", &bridge));
    assert!(first.binds("Glen asked Mai Fox to file the signed forms at the county office.", &bridge));
    assert!(!first.binds(
        "Glen asked Mai Fox to file the signed forms checklist at the county office.",
        &bridge
    ));
    assert!(!first.binds("Glen asked Mai Fox to file the signed forms if sent to the county office.", &bridge));
    assert!(!first.binds(&given.replace("signed forms", "blank forms"), &bridge));
    assert!(!first.binds(&given.replace("file", "check"), &bridge));
    assert!(!first.binds(&given.replace("Mai Fox", "Ned Bell"), &bridge));
    let location = "Mai Fox keeps her signed copies inside the blue cabinet.";
    assert_eq!(first.placement(q.second, location, &bridge), Some(true));
    assert_eq!(
        first.placement(q.second, &location.replace("signed", "blank"), &bridge),
        Some(false)
    );
    assert_eq!(first.placement(q.second, &location.replace("her", "his"), &bridge), Some(false));
}

#[test]
fn coordinated_method_and_embedded_owner_focus_require_matching_bridge_and_channel() {
    let q = request("Who handles the scoring appeals Gareth Okafor refers, and how does that person accept submissions?").unwrap();
    assert!(q.method);
    assert_eq!(q.second, "how does that person accept submissions?");
    let owner = vec!["Gareth Okafor".into()];
    let owner_tokens = std::collections::HashSet::from(["gareth".into(), "okafor".into()]);
    let first_keys = super::anchors(q.first, &owner);
    assert_eq!(super::focus(q.first, &first_keys, &owner_tokens), vec!["score", "appeal"]);
    let bridge = vec!["Devon Cho".into()];
    let second_keys = super::anchors(q.second, &bridge);
    assert!(super::method_witness(
        "Devon Cho accepts appeal submissions through the league portal.",
        &second_keys,
        &bridge
    ));
    assert!(!super::method_witness(
        "Devon Cho accepts appeal submissions on Tuesday.",
        &second_keys,
        &bridge
    ));
    assert!(!super::method_witness(
        "Maren Cole accepts appeal submissions through the league portal.",
        &second_keys,
        &bridge
    ));
    assert!(!super::method_witness(
        "Devon Cho accepts fee complaints through the league portal.",
        &second_keys,
        &bridge
    ));
}
