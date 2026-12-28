//! Authored requests and gold checks grouped by split. Each checkpoint is scored independently.
use super::archive::{background, mix};
use super::types::{Gold, History, Kind, Split, Step};
use agent_memory_proto::time::{format_day, format_ms};
use serde_json::{json, Value};

const DAY: i64 = 86_400_000;

struct Profile {
    name: &'static str,
    partner: &'static str,
    old_home: &'static str,
    new_home: &'static str,
}

const COAST: [Profile; 4] = [
    Profile {
        name: "Nora Halden",
        partner: "Tess Murrow",
        old_home: "Whitby",
        new_home: "Scarborough",
    },
    Profile {
        name: "Eli Vann",
        partner: "Idris Goff",
        old_home: "Falmouth",
        new_home: "Penzance",
    },
    Profile {
        name: "Mae Tolland",
        partner: "Ravi Dent",
        old_home: "Poole",
        new_home: "Swanage",
    },
    Profile {
        name: "Isaac Perrin",
        partner: "Clara Neve",
        old_home: "Brixham",
        new_home: "Teignmouth",
    },
];
const STAGE: [Profile; 4] = [
    Profile {
        name: "Daria Kosik",
        partner: "Leon Madar",
        old_home: "Brno",
        new_home: "Olomouc",
    },
    Profile {
        name: "Enzo Bellini",
        partner: "Mina Ratti",
        old_home: "Asti",
        new_home: "Alba",
    },
    Profile {
        name: "Greta Laursen",
        partner: "Kasper Boel",
        old_home: "Odense",
        new_home: "Nyborg",
    },
    Profile {
        name: "Sven Mlakar",
        partner: "Anja Zupan",
        old_home: "Kranj",
        new_home: "Celje",
    },
];
const MARKET: [Profile; 4] = [
    Profile {
        name: "Yara Azevedo",
        partner: "Bruno Leal",
        old_home: "Viseu",
        new_home: "Guarda",
    },
    Profile {
        name: "Marisol Rojas",
        partner: "Nicolás Rivas",
        old_home: "Arica",
        new_home: "Iquique",
    },
    Profile {
        name: "Iñaki Soria",
        partner: "Alicia Pelaez",
        old_home: "Haro",
        new_home: "Logroño",
    },
    Profile {
        name: "Valeria Luz",
        partner: "Rosa Peña",
        old_home: "Tacna",
        new_home: "Moquegua",
    },
];

/// These text families and their names are disjoint across the three splits.
struct Story {
    work_session: &'static str,
    handoff_session: &'static str,
    old_preference: String,
    new_preference: String,
    ask_preference: String,
    compatibility: String,
    ask_compatibility: String,
    old_residence: String,
    new_residence: String,
    ask_residence: String,
    fact: String,
    ask_fact: String,
    first_hop: String,
    second_hop: String,
    ask_hop: String,
    ordered_events: [String; 2],
    ask_order: String,
    ask_duration: String,
    ask_relative: String,
    conflicting_reports: [String; 2],
    ask_conflict: String,
    ambiguous_options: [String; 2],
    ask_ambiguous: String,
    near_misses: [(String, String); 3],
}

fn story(split: Split, p: &Profile, moved: &str, first: &str, second: &str) -> Story {
    let Profile {
        name,
        partner,
        old_home,
        new_home,
    } = *p;
    match split {
        Split::Fit => Story {
            work_session: "clinic-rota",
            handoff_session: "harbor-briefing",
            old_preference: format!("For the dawn shifts at the coastal wildlife clinic, {name} has been trying genmaicha in the flask."),
            new_preference: format!("The genmaicha trial has ended. Make {name}'s dawn shift flask with chicory coffee from now on."),
            ask_preference: format!("Which drink should I put in the flask for {name}'s next opening shift?"),
            compatibility: format!("{name} likes blackcurrant cordial on afternoon rounds at the clinic."),
            ask_compatibility: format!("What does {name} like to drink on afternoon rounds?"),
            old_residence: format!("The clinic contact sheet still lists {name} as living in {old_home}."),
            new_residence: format!("I heard back from {name} about the contact sheet. Their home is in {new_home}, and the move took place on {moved}."),
            ask_residence: format!("Which town should the clinic use as {name}'s home address?"),
            fact: format!("{name} hangs the spare chest waders from the green peg beside the wash station."),
            ask_fact: format!("Where should I look for the extra waders {name} put away?"),
            first_hop: format!("{name} and {partner} share the estuary survey rota. Direct questions about {name}'s survey partner to {partner}."),
            second_hop: format!("The key to the east tide-gauge cabinet stays with {partner} between survey rounds."),
            ask_hop: format!("Who shares the estuary survey with {name}, and which cabinet can that person unlock?"),
            ordered_events: [
                format!("On {first}, {name} finished the dock inspection and put the checklist on file."),
                format!("On {second}, {name} reopened the floating dock after the inspection."),
            ],
            ask_order: format!("Did {name} reopen the floating dock before or after inspecting it?"),
            ask_duration: format!("How many days elapsed between {name}'s dock inspection and the reopening?"),
            ask_relative: format!("Which dock milestone did {name} finish yesterday?"),
            conflicting_reports: [
                format!("The harbor clerk's signed log says {name}'s Sunday clinic skiff was moored at the south jetty all morning."),
                format!("The duty warden's signed report says {name}'s Sunday clinic skiff never used the south jetty and stayed at the west slip all morning."),
            ],
            ask_conflict: format!("Do the Sunday mooring reports agree on where {name}'s clinic skiff spent the morning?"),
            ambiguous_options: [
                format!("{name} booked the map room for the first-aid orientation."),
                format!("{name} booked the loft for the tide safety orientation."),
            ],
            ask_ambiguous: format!("Which room did {name} book for orientation?"),
            near_misses: [
                (format!("{partner} keeps a radio certification card with the clinic's boat papers."), format!("What radio certification does {name} hold?")),
                (format!("{name}'s Sunday clinic skiff has a spare propeller in the rigging shed."), format!("What is the horsepower of {name}'s Sunday clinic skiff?")),
                (format!("{name} gave away the clinic's old brass thermometer at the volunteer exchange."), format!("Which volunteer received the brass thermometer from {name}?")),
            ],
        },
        Split::Confirm => Story {
            work_session: "restoration-walkthrough",
            handoff_session: "front-of-house",
            old_preference: format!("While the aisles are being painted, reserve a back-balcony seat for {name} during theater rehearsals."),
            new_preference: format!("Painting is over. When the crew watches a rehearsal, {name} wants an aisle seat instead of the balcony reservation."),
            ask_preference: format!("Where should we book {name} to sit at the upcoming dress rehearsal?"),
            compatibility: format!("Please print rehearsal notes in large type for {name}; this helps anywhere in the theater."),
            ask_compatibility: format!("How does {name} want the rehearsal notes printed?"),
            old_residence: format!("{name} signed the restoration volunteer register with {old_home} as their town of residence."),
            new_residence: format!("Update the volunteer register for {name}: resident of {new_home} since {moved}. We only received the paperwork today."),
            ask_residence: format!("Where is {name} resident according to our restoration records?"),
            fact: format!("When {name} is off duty, the numbered paint swatches for the theater are in the brass drawer underneath the box office counter."),
            ask_fact: format!("Where did {name} file the numbered samples of paint colors?"),
            first_hop: format!("On the theater restoration crew, {name} nominated {partner} as rigging lead."),
            second_hop: format!("All requests to access the upper lighting bridge go to {partner}, who signs the clearance slips."),
            ask_hop: format!("Name the rigging lead picked by {name} and the area that person can authorize us to enter."),
            ordered_events: [
                format!("{name} logged the final varnish coat on the stage floor on {first}."),
                format!("The cast got the stage floor back from {name} on {second} for their first blocking rehearsal."),
            ],
            ask_order: format!("Which came first: {name} releasing the floor for blocking or applying the final varnish?"),
            ask_duration: format!("How long did the stage stand between {name}'s last varnish coat and the cast's return for blocking?"),
            ask_relative: format!("What happened with {name} and the stage floor one day ago?"),
            conflicting_reports: [
                format!("The usher's headcount submitted to {name} puts the invited audience at exactly 47 after the doors shut."),
                format!("The stage manager's headcount submitted to {name} puts the same invited audience at exactly 36 after the doors shut."),
            ],
            ask_conflict: format!("Can we report one confirmed audience count from the two headcounts sent to {name}?"),
            ambiguous_options: [
                format!("{name} reserved Studio Red for the lighting team's induction."),
                format!("{name} assigned the actors' induction to the upstairs rehearsal room."),
            ],
            ask_ambiguous: format!("Remind me where {name} scheduled induction."),
            near_misses: [
                (format!("{partner} passed the theater's mobile scaffold training in spring."), format!("Has {name} been certified to use the theater's mobile scaffold?")),
                (format!("The display near {name}'s swatches includes a photo of the old proscenium arch."), format!("Who designed the old proscenium arch in {name}'s theater?")),
                (format!("{name} requested two safety rails for the workshop staircase."), format!("How much did {name} pay for the safety rails?")),
            ],
        },
        Split::Heldout => Story {
            work_session: "cooperative-stocktake",
            handoff_session: "market-stall",
            old_preference: format!("Until stocktake closes, {name} wants the grocery cooperative's produce order on paper slips."),
            new_preference: format!("Stocktake is finished and {name} has changed the produce ordering routine: send a shared spreadsheet, since the printed slips are being retired."),
            ask_preference: format!("How should the next produce order get to {name}?"),
            compatibility: format!("{name} likes a voice call for urgent delivery changes at the grocery cooperative."),
            ask_compatibility: format!("If a delivery changes at short notice, how does {name} want to be told?"),
            old_residence: format!("{name} listed {old_home} as home on the grocery cooperative membership form."),
            new_residence: format!("A note for the membership desk: {name} has been living in {new_home} since {moved}. Please correct the form; it went out before we heard about the move."),
            ask_residence: format!("What town was {name} living in according to the cooperative records?"),
            fact: format!("{name} keeps the spare set of price board letters in the blue envelope beneath the manual scale."),
            ask_fact: format!("I need more characters for the price board. Where did {name} leave the backup set?"),
            first_hop: format!("{name} handed responsibility for the bulk-bin labels to {partner} at the grocery cooperative."),
            second_hop: format!("For corrections to the mill delivery ledger, {partner} holds the signed master copy in the stall office."),
            ask_hop: format!("Who now looks after the bulk-bin labels for {name}, and what original ledger does that person keep?"),
            ordered_events: [
                format!("The freezer alarm went offline for a scheduled check. {name} took it out of service on {first}."),
                format!("As of {second}, {name} had tested the freezer alarm and restored it to service."),
            ],
            ask_order: format!("Put the freezer alarm shutdown and restoration by {name} in chronological order."),
            ask_duration: format!("For how many days was the cooperative freezer alarm offline while {name} checked it?"),
            ask_relative: format!("Do you remember what {name} did to the cooperative's freezer alarm yesterday?"),
            conflicting_reports: [
                format!("The cooperative driver told {name} that Sunday's single flour delivery arrived before noon."),
                format!("The receiving volunteer told {name} that Sunday's single flour delivery did not arrive until after noon."),
            ],
            ask_conflict: format!("Can I settle whether the Sunday flour shipment arrived before noon based on the reports to {name}?"),
            ambiguous_options: [
                format!("{name} put volunteer orientation for home delivery in the packing room."),
                format!("{name} gave the community kitchen to the cash desk group for their volunteer orientation."),
            ],
            ask_ambiguous: format!("Where is the volunteer orientation that {name} organized?"),
            near_misses: [
                (format!("{partner} chose the orchard vendor for the cooperative's apples at last month's market."), format!("Which orchard vendor did {name} choose?")),
                (format!("{name} carried the flour delivery slips into the cooperative's stall office."), format!("What was the price per sack on the cooperative flour invoice that {name} carried in?")),
                (format!("{name} set aside a Saturday slot for a cooperative jam-making demonstration."), format!("Who did {name} hire to teach the jam-making demonstration?")),
            ],
        },
        Split::Audit => unreachable!("the audit has its own scenarios"),
    }
}

pub(super) struct Draft {
    pub(super) start: i64,
    pub(super) steps: Vec<Step>,
    pub(super) gold: Vec<Gold>,
}

impl Draft {
    pub(super) fn stamp(&self, day: i64) -> String {
        format_ms(self.start + day * DAY)
    }

    pub(super) fn write(&mut self, day: i64, session: &str, id: &str, input: Value) {
        self.step(day, session, id, "Remember", input, false);
    }

    fn step(&mut self, day: i64, session: &str, id: &str, method: &'static str, input: Value, probe: bool) {
        self.steps.push(Step {
            at_ms: self.start + day * DAY,
            session: session.into(),
            id: id.into(),
            method,
            input,
            probe,
        });
    }

    pub(super) fn recall(&mut self, day: i64, session: &str, mut input: Value, gold: Gold) {
        input["k"] = json!(10);
        input["max_tokens"] = json!(1000);
        self.step(day, session, &gold.id, "Recall", input, true);
        self.gold.push(gold);
    }
}

pub(super) fn evidence(id: &str, category: &'static str, groups: &[&[&str]]) -> Gold {
    Gold {
        id: id.into(),
        category,
        groups: groups.iter().map(|g| g.iter().map(|&id| id.into()).collect()).collect(),
        ..Gold::default()
    }
}

pub(super) fn fact(text: String, about: &[&str]) -> Value {
    json!({"text": text, "about": about})
}

pub(super) fn residence(text: String, name: &str, town: &str, valid_from: String) -> Value {
    json!({"text": text, "triple": {"subject": name, "predicate": "LIVES_IN", "object": town}, "valid_from": valid_from})
}

/// Generate independent fixture requests and gold. `size` counts the additional background writes.
pub fn generate(seed: u64, split: Split, persona: usize, size: usize) -> (History, Vec<Gold>) {
    let (profiles, offset) = match split {
        Split::Fit => (&COAST, 0),
        Split::Confirm => (&STAGE, 1_000),
        Split::Heldout => (&MARKET, 2_000),
        Split::Audit => {
            return match std::env::var(super::authored::PATH) {
                Ok(path) => super::authored::load(&path, persona, size),
                Err(_) => super::audit::generate(seed, persona, size),
            }
        }
    };
    let seed_hash = mix(seed);
    let profile = &profiles[(persona % profiles.len() + seed_hash as usize % profiles.len()) % profiles.len()];
    let Profile {
        name,
        partner,
        old_home,
        new_home,
    } = *profile;
    let start = 1_735_689_600_000 + (offset + ((seed_hash ^ mix(persona as u64)) % 980) as i64) * DAY;
    let mut d = Draft {
        start,
        steps: Vec::new(),
        gold: Vec::new(),
    };
    let Story {
        work_session,
        handoff_session,
        old_preference,
        new_preference,
        ask_preference,
        compatibility,
        ask_compatibility,
        old_residence,
        new_residence,
        ask_residence,
        fact: authored_fact,
        ask_fact,
        first_hop,
        second_hop,
        ask_hop,
        ordered_events: [event_first, event_second],
        ask_order,
        ask_duration,
        ask_relative,
        conflicting_reports: [report_first, report_second],
        ask_conflict,
        ambiguous_options: [option_first, option_second],
        ask_ambiguous,
        near_misses,
    } = story(
        split,
        profile,
        &format_day(start + 4 * DAY),
        &format_day(start + 7 * DAY),
        &format_day(start + 9 * DAY),
    );
    let review = "afternoon-check-in";
    let contact = "contact-records";
    // A longer prefix adds older history. Shared records retain their age and their payload
    // at every scale. At 100k writes the archive extends almost two years into the past.
    for i in (0..size).rev() {
        let age = (i as i64 + 1) * 600_000;
        d.steps.push(Step {
            at_ms: start - age,
            session: format!("logbook-{}", age / DAY),
            id: format!("background-{i}"),
            method: "Remember",
            input: background(split, seed_hash, persona, i),
            probe: false,
        });
    }

    d.write(
        1,
        work_session,
        "preference-trial",
        json!({"text": old_preference, "about": [name], "kind": "preference"}),
    );
    d.write(
        1,
        contact,
        "residence-original",
        residence(old_residence, name, old_home, d.stamp(1)),
    );
    d.write(2, work_session, "routine", fact(authored_fact, &[name]));
    d.write(2, work_session, "partner-assigned", fact(first_hop, &[name, partner]));
    d.write(3, handoff_session, "partner-duty", fact(second_hop, &[partner]));
    d.write(
        3,
        work_session,
        "compatible-preference",
        json!({"text": compatibility, "about": [name], "kind": "preference"}),
    );
    d.write(
        4,
        work_session,
        "preference-updated",
        json!({"text": new_preference, "about": [name], "kind": "preference", "replaces": {"$ref": "preference-trial"}}),
    );

    // At the first read the move has happened but the member has not reported it.
    d.recall(
        5,
        review,
        json!({"query": ask_residence, "about": [name], "as_of": d.stamp(4)}),
        Gold {
            required_text: vec![old_home.into()],
            forbidden_text: vec![new_home.into()],
            ..evidence("residence-before-report", "temporal", &[&["residence-original"]])
        },
    );
    d.write(
        6,
        contact,
        "residence-corrected",
        residence(new_residence, name, new_home, d.stamp(4)),
    );
    d.write(
        7,
        work_session,
        "timeline-start",
        json!({"text": event_first, "about": [name], "kind": "event"}),
    );
    d.write(7, handoff_session, "account-one", fact(report_first, &[name]));
    d.write(7, work_session, "orientation-one", fact(option_first, &[name]));
    d.write(8, work_session, "account-two", fact(report_second, &[name]));
    d.write(8, handoff_session, "orientation-two", fact(option_second, &[name]));
    d.write(
        9,
        handoff_session,
        "timeline-end",
        json!({"text": event_second, "about": [name], "kind": "event"}),
    );

    for (i, (text, _)) in near_misses.iter().enumerate() {
        let subject = match (i, split) {
            (0, _) => partner,
            (1, Split::Fit) => "Clinic skiff",
            (2, Split::Fit) => "Volunteer exchange",
            (1, Split::Confirm) => "Proscenium arch",
            (2, Split::Confirm) => "Workshop staircase",
            (1, Split::Heldout) => "Stall office",
            (2, Split::Heldout) => "Jam-making demonstration",
            _ => unreachable!("every story has three nearby facts"),
        };
        d.write(9, work_session, &format!("nearby-fact-{i}"), fact(text.clone(), &[subject]));
    }

    for (id, as_of, source, town, other_source, other_town) in [
        (
            "residence-before-effective",
            Some(d.stamp(3)),
            "residence-original",
            old_home,
            "residence-corrected",
            new_home,
        ),
        (
            "residence-effective-boundary",
            Some(d.stamp(4)),
            "residence-corrected",
            new_home,
            "residence-original",
            old_home,
        ),
        (
            "residence-after-effective",
            Some(d.stamp(5)),
            "residence-corrected",
            new_home,
            "residence-original",
            old_home,
        ),
        (
            "residence-current",
            None,
            "residence-corrected",
            new_home,
            "residence-original",
            old_home,
        ),
    ] {
        let mut input = json!({"query": ask_residence, "about": [name]});
        if let Some(at) = as_of {
            input["as_of"] = json!(at);
        }
        d.recall(
            10,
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

    d.recall(
        10,
        review,
        json!({"query": ask_preference, "about": [name], "kinds": ["preference"]}),
        Gold {
            forbidden: vec!["preference-trial".into()],
            ..evidence("preference-current", "preference", &[&["preference-updated"]])
        },
    );
    d.recall(
        10,
        review,
        json!({"query": ask_preference, "about": [name], "kinds": ["preference"], "as_of": d.stamp(3)}),
        Gold {
            forbidden: vec!["preference-updated".into()],
            ..evidence("preference-historical", "preference", &[&["preference-trial"]])
        },
    );
    d.recall(
        10,
        review,
        json!({"query": ask_compatibility, "about": [name], "kinds": ["preference"]}),
        evidence("preference-compatible", "preference", &[&["compatible-preference"]]),
    );
    d.recall(
        10,
        review,
        json!({"query": ask_fact, "about": [name]}),
        evidence("routine-fact", "fact", &[&["routine"]]),
    );
    d.recall(
        10,
        review,
        json!({"query": ask_hop, "about": [name]}),
        evidence("cross-session-handoff", "multi_hop", &[&["partner-assigned"], &["partner-duty"]]),
    );
    for (id, query) in [("timeline-order", ask_order), ("timeline-duration", ask_duration)] {
        d.recall(
            10,
            review,
            json!({"query": query, "about": [name], "kinds": ["event"]}),
            evidence(id, "temporal", &[&["timeline-start"], &["timeline-end"]]),
        );
    }
    d.recall(
        10,
        review,
        json!({"query": ask_relative, "about": [name], "kinds": ["event"]}),
        evidence("timeline-relative", "temporal", &[&["timeline-end"]]),
    );
    d.recall(
        10,
        review,
        json!({"query": ask_conflict, "about": [name]}),
        Gold {
            kind: Kind::Conflict,
            ..evidence("conflicting-accounts", "conflict", &[&["account-one"], &["account-two"]])
        },
    );
    d.recall(
        10,
        review,
        json!({"query": ask_ambiguous, "about": [name]}),
        Gold {
            kind: Kind::Ambiguous,
            ..evidence(
                "underspecified-orientation",
                "ambiguity",
                &[&["orientation-one"], &["orientation-two"]],
            )
        },
    );
    for (i, (_, query)) in near_misses.into_iter().enumerate() {
        let source = format!("nearby-fact-{i}");
        d.recall(
            10,
            review,
            json!({"query": query, "about": [name]}),
            Gold {
                id: format!("absence-{i}"),
                category: "absence",
                kind: Kind::Absent,
                forbidden: vec![source],
                ..Gold::default()
            },
        );
    }

    // Repeat the exact valid-time question after correction using the knowledge
    // snapshot returned before the report. Bind the real revision, never a clock guess.
    d.recall(
        10,
        review,
        json!({"query": ask_residence, "about": [name], "as_of": d.stamp(4),
            "known_at_revision":{"$revision":"residence-before-report"}}),
        Gold {
            required_text: vec![old_home.into()],
            forbidden_text: vec![new_home.into()],
            forbidden: vec!["residence-corrected".into()],
            ..evidence("c-revision-known-at", "temporal_revision", &[&["residence-original"]])
        },
    );
    super::continuity::append(&mut d.steps, &mut d.gold, start + 12 * DAY, split);
    append_capacity(&mut d, split);
    (
        History {
            preload: size,
            steps: d.steps,
        },
        d.gold,
    )
}

fn append_capacity(d: &mut Draft, split: Split) {
    let (ascii, utf8) = match split {
        Split::Fit => (
            [
                "Leave the garden ledger by the window.",
                "The east stair needs a new handrail.",
                "Give the reading group the side room.",
            ],
            [
                "Le café ouvre à neuf heures.",
                "Déposer le cahier près de la fenêtre.",
                "Réserver la salle côté jardin.",
            ],
        ),
        Split::Confirm => (
            [
                "Hang the spare coats by the back door.",
                "Read the guest list from the lectern.",
                "Leave the curtain half open.",
            ],
            [
                "Die Bühne bleibt bis morgen geschlossen.",
                "Die Schlüssel liegen in der Schublade.",
                "Die Gäste warten unter dem Vordach.",
            ],
        ),
        Split::Heldout => (
            [
                "The pottery shelf is ready for inspection.",
                "Water the thyme before closing time.",
                "Take the empty baskets back to the shed.",
            ],
            [
                "La próxima reunión será en el patio.",
                "Guardar las tazas en el cajón azul.",
                "Dejar la lámpara junto a la báscula.",
            ],
        ),
        Split::Audit => unreachable!("the audit supplies its own capacity text"),
    };
    append_capacity_cases(d, ascii, utf8, |len, multibyte| capacity_filler(len, split, multibyte));
}

pub(super) fn append_capacity_cases(d: &mut Draft, ascii: [&str; 3], utf8: [&str; 3], make_filler: impl Fn(usize, bool) -> String) {
    for (encoding, markers) in [("ascii", ascii), ("utf8", utf8)] {
        for (total, marker) in (262_143..=262_145).zip(markers) {
            let id = format!("capacity-{encoding}-{total}");
            let filler = make_filler(total - marker.len(), encoding == "utf8");
            let input = json!({"events": [{"episode": {"messages": [
                {"role": "user", "text": filler}, {"role": "user", "text": marker}
            ]}}]});
            d.step(30, "document-import", &id, "Capacity", input, true);
            let expected = if total <= 262_144 { "intact" } else { "rejected" };
            d.gold.push(Gold {
                id,
                category: "capacity",
                required_text: vec![expected.into()],
                ..Gold::default()
            });
        }
    }
}

fn capacity_filler(len: usize, split: Split, multibyte: bool) -> String {
    let paragraphs = match (split, multibyte) {
        (Split::Fit, false) => [
            "The caretaker opened the windows before the meeting. ",
            "The volunteers moved the tables away from the notice board. ",
            "The chairs were arranged in rows facing the garden doors. ",
        ],
        (Split::Fit, true) => [
            "Le café de la place ouvre après la réunion. ",
            "Les bénévoles préparent les chaises et les tables. ",
            "Près de la fenêtre, on trouve de vieilles affiches. ",
        ],
        (Split::Confirm, false) => [
            "The guide lowered the blinds beside the gallery steps. ",
            "A rehearsal pianist played quietly in the foyer. ",
            "A tray of white cups stood beside the program stand. ",
        ],
        (Split::Confirm, true) => [
            "Auf der Bühne standen drei leere Stühle. ",
            "Die Sängerin probte ihr Lied im Foyer. ",
            "Über der Tür hing noch das alte Plakat. ",
        ],
        (Split::Heldout, false) => [
            "There was time to clean the bench before the next class. ",
            "An apron dried on a hook beside the old broom closet. ",
            "Late sunlight fell across the tubs on the windowsill. ",
        ],
        (Split::Heldout, true) => [
            "La encargada abrió las ventanas antes de la clase. ",
            "Quedó un delantal secándose junto al armario. ",
            "Al fondo se veían las bandejas de la mañana. ",
        ],
        (Split::Audit, _) => unreachable!("the audit supplies its own capacity text"),
    };
    fill_capacity(len, paragraphs)
}

pub(super) fn fill_capacity(len: usize, paragraphs: [&str; 3]) -> String {
    const CLOSE: &str = "End of room notes.";
    const ROOM: &str = "The room is ready. ";
    const DOORS: &str = "Doors are open. ";
    let mut text = String::with_capacity(len);
    for paragraph in paragraphs.into_iter().cycle() {
        if text.len() + paragraph.len() + CLOSE.len() + ROOM.len() * DOORS.len() > len {
            break;
        }
        text.push_str(paragraph);
    }
    // These complete ASCII sentences have coprime byte lengths (19 and 16), so they
    // can fill every remaining length in this range without clipping a code point.
    let left = len - text.len() - CLOSE.len();
    let doors = (0..ROOM.len())
        .find(|&n| (left - n * DOORS.len()).is_multiple_of(ROOM.len()))
        .unwrap();
    let room = (left - doors * DOORS.len()) / ROOM.len();
    for _ in 0..doors {
        text.push_str(DOORS);
    }
    for _ in 0..room {
        text.push_str(ROOM);
    }
    text.push_str(CLOSE);
    debug_assert_eq!(text.len(), len);
    text
}
