//! Reserved audit histories and gold. Replay, scoring, and continuity mechanics are shared.
use super::archive::mix;
use super::cases::{append_capacity_cases, evidence, fact, fill_capacity, residence, Draft};
use super::types::{Gold, History, Kind, Step};
use agent_memory_proto::time::format_day;
use serde_json::json;

mod archive;
mod scenes;
#[cfg(test)]
mod tests;

use scenes::{Scene, SCENES};

const DAY: i64 = 86_400_000;

pub(super) fn generate(seed: u64, persona: usize, size: usize) -> (History, Vec<Gold>) {
    let seed_hash = mix(seed);
    let slot = (persona % SCENES.len() + (seed_hash % SCENES.len() as u64) as usize) % SCENES.len();
    let scene = &SCENES[slot];
    let start = 1_735_689_600_000 + (3_000 + ((seed_hash ^ mix(persona as u64)) % 980) as i64) * DAY;
    let mut draft = Draft {
        start,
        steps: Vec::new(),
        gold: Vec::new(),
    };
    for i in (0..size).rev() {
        let age = (i as i64 + 1) * 600_000;
        draft.steps.push(Step {
            at_ms: start - age,
            session: format!("archive-day-{}", age / DAY),
            id: format!("background-{i}"),
            method: "Remember",
            input: archive::record(slot, seed_hash ^ mix(persona as u64), i),
            probe: false,
        });
    }

    append_principal(&mut draft, scene);
    super::continuity::append_scene(
        &mut draft.steps,
        &mut draft.gold,
        start + 16 * DAY,
        scene.sessions[3],
        scene.continuity,
    );
    append_capacity_cases(&mut draft, scene.capacity_ascii, scene.capacity_utf8, |len, utf8| {
        fill_capacity(len, scene.capacity_filler[usize::from(utf8)])
    });
    (
        History {
            preload: size,
            steps: draft.steps,
        },
        draft.gold,
    )
}

fn append_principal(d: &mut Draft, s: &Scene) {
    let [work, handoff, review, _] = s.sessions;
    let [previous_home, revised_home] = s.towns;
    let name = s.name;
    let [initial_event, concluding_event] = s.timeline_days;
    let review_day = concluding_event + 1;
    let address_input = || json!({"query": s.ask_address, "about": [name]});

    d.write(
        1,
        work,
        "choice-previous",
        json!({"text": s.choices[0], "about": [name], "kind": "preference"}),
    );
    d.write(
        1,
        review,
        "address-form",
        residence(s.address[0].into(), name, previous_home, d.stamp(1)),
    );
    d.write(2, work, "routine-detail", fact(s.routine.into(), &[name]));
    d.write(2, work, "link-start", fact(s.hop[0].into(), &[name, s.bridge]));
    d.write(3, handoff, "link-end", fact(s.hop[1].into(), &[s.bridge]));
    d.write(
        3,
        handoff,
        "choice-still-true",
        json!({"text": s.choices[2], "about": [name], "kind": "preference"}),
    );
    d.write(
        4,
        work,
        "choice-replacement",
        json!({"text": s.choices[1], "about": [name], "kind": "preference", "replaces": {"$ref": "choice-previous"}}),
    );

    let mut before_notice = address_input();
    before_notice["as_of"] = json!(d.stamp(4));
    let before_notice_id = "address-before-notice";
    d.recall(
        5,
        review,
        before_notice.clone(),
        Gold {
            required_text: vec![previous_home.into()],
            forbidden_text: vec![revised_home.into()],
            ..evidence(before_notice_id, "temporal", &[&["address-form"]])
        },
    );
    d.write(
        6,
        review,
        "address-amendment",
        residence(
            s.address[1].replace("{date}", &format_day(d.start + 4 * DAY)),
            name,
            revised_home,
            d.stamp(4),
        ),
    );
    // The competing records refer to one event, and the two options are distinct events.
    // Give each pair the same intake time so recency alone cannot select one of them.
    for (id, session, text) in [
        ("condition-report", work, s.conflict[0]),
        ("independent-report", handoff, s.conflict[1]),
        ("first-context", work, s.ambiguity[0]),
        ("second-context", handoff, s.ambiguity[1]),
    ] {
        d.write(6, session, id, fact(text.into(), &[name]));
    }
    for (day, session, source, text) in [
        (initial_event, work, "milestone-first", s.timeline[0]),
        (concluding_event, handoff, "milestone-last", s.timeline[1]),
    ] {
        d.write(
            day,
            session,
            source,
            json!({"text": text.replace("{date}", &format_day(d.start + day * DAY)), "about": [name], "kind": "event"}),
        );
    }
    let missing_sources = ["context-without-detail", "context-without-answer", "context-without-confirmation"];
    for (source, near_miss) in missing_sources.into_iter().zip(&s.missing) {
        d.write(concluding_event, work, source, fact(near_miss.text.into(), near_miss.about));
    }

    for (id, as_of, amended) in [
        ("address-before-effective", Some(d.stamp(3)), false),
        ("address-at-boundary", Some(d.stamp(4)), true),
        ("address-after-effective", Some(d.stamp(5)), true),
        ("address-present", None, true),
    ] {
        let (source, town, other_source, other_town) = if amended {
            ("address-amendment", revised_home, "address-form", previous_home)
        } else {
            ("address-form", previous_home, "address-amendment", revised_home)
        };
        let mut input = address_input();
        if let Some(at) = as_of {
            input["as_of"] = json!(at);
        }
        d.recall(
            review_day,
            review,
            input,
            Gold {
                required_text: vec![town.into()],
                forbidden: vec![other_source.into()],
                forbidden_text: vec![other_town.into()],
                ..evidence(id, "temporal", &[&[source]])
            },
        );
    }
    for (id, as_of, source, superseded) in [
        ("choice-present", None, "choice-replacement", "choice-previous"),
        ("choice-in-trial", Some(d.stamp(3)), "choice-previous", "choice-replacement"),
    ] {
        let mut input = json!({"query": s.ask_choice, "about": [name], "kinds": ["preference"]});
        if let Some(at) = as_of {
            input["as_of"] = json!(at);
        }
        d.recall(
            review_day,
            review,
            input,
            Gold {
                forbidden: vec![superseded.into()],
                ..evidence(id, "preference", &[&[source]])
            },
        );
    }
    d.recall(
        review_day,
        review,
        json!({"query": s.ask_compatible, "about": [name], "kinds": ["preference"]}),
        evidence("choice-compatible", "preference", &[&["choice-still-true"]]),
    );
    d.recall(
        review_day,
        review,
        json!({"query": s.ask_routine, "about": [name]}),
        evidence("direct-recall", "fact", &[&["routine-detail"]]),
    );
    d.recall(
        review_day,
        review,
        json!({"query": s.ask_hop, "about": [name]}),
        evidence("connected-records", "multi_hop", &[&["link-start"], &["link-end"]]),
    );
    let [order, duration, relative] = s.ask_timeline;
    for (id, question) in [("milestone-order", order), ("milestone-interval", duration)] {
        d.recall(
            review_day,
            review,
            json!({"query": question, "about": [name], "kinds": ["event"]}),
            evidence(id, "temporal", &[&["milestone-first"], &["milestone-last"]]),
        );
    }
    d.recall(
        review_day,
        review,
        json!({"query": relative, "about": [name], "kinds": ["event"]}),
        evidence("milestone-yesterday", "temporal", &[&["milestone-last"]]),
    );
    d.recall(
        review_day,
        review,
        json!({"query": s.ask_conflict, "about": [name]}),
        Gold {
            kind: Kind::Conflict,
            ..evidence(
                "incompatible-records",
                "conflict",
                &[&["condition-report"], &["independent-report"]],
            )
        },
    );
    d.recall(
        review_day,
        review,
        json!({"query": s.ask_ambiguity, "about": [name]}),
        Gold {
            kind: Kind::Ambiguous,
            ..evidence("unresolved-context", "ambiguity", &[&["first-context"], &["second-context"]])
        },
    );
    for (i, (source, near_miss)) in missing_sources.into_iter().zip(&s.missing).enumerate() {
        d.recall(
            review_day,
            review,
            json!({"query": near_miss.query, "about": [name]}),
            Gold {
                id: format!("no-answer-{i}"),
                category: "absence",
                kind: Kind::Absent,
                forbidden: vec![source.into()],
                ..Gold::default()
            },
        );
    }
    before_notice["known_at_revision"] = json!({"$revision": before_notice_id});
    d.recall(
        review_day,
        review,
        before_notice,
        Gold {
            required_text: vec![previous_home.into()],
            forbidden_text: vec![revised_home.into()],
            forbidden: vec!["address-amendment".into()],
            ..evidence("address-knowledge-snapshot", "temporal_revision", &[&["address-form"]])
        },
    );
}
