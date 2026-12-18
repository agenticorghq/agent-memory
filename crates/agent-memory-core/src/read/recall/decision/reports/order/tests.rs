use super::super::tests::fact;
use super::*;

const A: &str = "The technician's log for the evening trial says the manifold rinse preceded the valve test.";
const B: &str = "The witness's report for the evening trial says the manifold rinse followed the valve test.";
const Q: &str = "For the evening trial, which came first, the manifold rinse or the valve test?";

fn conflict(q: &str, a: &str, b: &str) -> bool {
    select(q, &[], &[&fact(1, a), &fact(2, b)]).is_some()
}

#[test]
fn a_dispute_returns_the_two_witnesses_in_either_retrieval_order() {
    let (a, b) = (fact(1, A), fact(2, B));
    let extra = fact(3, "The manifold rinse removes salt from the fittings.");
    for (x, y) in [(&a, &b), (&b, &a)] {
        assert!(
            matches!(select(Q, &[], &[&extra, x, y]), Some(Decision::Supported { memories, snippets, conflict: true })
            if memories == [x.rid, y.rid] && snippets.is_empty())
        );
    }
    let equivalent = B.replace("manifold rinse followed the valve test", "valve test followed the manifold rinse");
    assert!(!conflict(Q, A, &equivalent));
    assert!(conflict(
        Q,
        A,
        &B.replace(
            "manifold rinse followed the valve test",
            "valve test was followed by the manifold rinse"
        )
    ));
}

#[test]
fn a_dispute_requires_the_same_scope_and_complete_actual_operations() {
    for (from, to) in [
        ("evening trial", "morning trial"),
        ("manifold rinse", "manifold flush"),
        ("valve test", "outlet valve test"),
        ("valve test", "test"),
        ("rinse followed", "rinse might follow"),
        ("rinse followed", "rinse never followed"),
        ("witness's report", "witness's correction report"),
        ("witness's report", "technician's log"),
    ] {
        assert!(!conflict(Q, A, &B.replace(from, to)), "{from} -> {to}");
    }
    assert!(!conflict(
        "How many days were there between the manifold rinse and valve test?",
        A,
        B
    ));
    assert!(!conflict(&Q.replace("evening trial", "spring trial"), A, B));
}

#[test]
fn a_disputed_completion_before_a_start_must_be_about_the_same_actor_and_phases() {
    let q = "Had Inez Voss installed the coupler when the load test began?";
    let a = "The inspector's log says Inez Voss installed the coupler before the load test began.";
    let b = "The supervisor's report says the load test completed before Inez Voss installed the coupler.";
    assert!(conflict(q, a, b));
    assert!(conflict(
        q,
        b,
        &a.replace("before the load test began", "by the time the load test began")
    ));
    assert!(!conflict(q, a, &b.replace("Inez Voss", "Pia Voss")));
    assert!(!conflict(q, &a.replace("installed", "began installing"), b));
    assert!(!conflict(q, &a.replace("began", "ended"), b));
    assert!(!conflict(q, a, &b.replace("completed before", "ended after")));
}

#[test]
fn superseded_same_or_hidden_witnesses_cannot_complete_the_pair() {
    let a = fact(1, A);
    assert!(select(Q, &[], &[&a]).is_none());
    assert!(select(Q, &[], &[&a, &fact(1, B)]).is_none());
    let mut b = fact(2, B);
    b.supersedes = Some(a.rid);
    assert!(select(Q, &[], &[&a, &b]).is_none());
    b.supersedes = None;
    b.text.push_str(&" ".repeat(GIST_MAX));
    assert!(select(Q, &[], &[&a, &b]).is_none());
}

#[test]
fn indefinite_subject_and_same_session_frame_conflict() {
    let q = "Had Malik Dufresne read out the revised parking proposal when voting began at the Linden Court session?";
    let a = "In the signed Linden Court session minutes, Malik Dufresne read out the revised parking proposal before anyone voted on it.";
    let b = "In a separately signed account of the same Linden Court session, the observer says voting closed before Malik Dufresne read out the revised parking proposal.";
    let names = vec!["Malik Dufresne".to_string()];
    assert!(matches!(
        select(q, &names, &[&fact(1, a), &fact(2, b)]),
        Some(Decision::Supported { conflict: true, .. })
    ));
    // Negative: different session frame cannot conflict.
    assert!(select(q, &names, &[&fact(1, a), &fact(2, &b.replace("Linden Court", "Cedar Court"))]).is_none());
}
