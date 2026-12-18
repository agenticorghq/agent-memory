use super::types::*;
use agent_memory_proto::time::format_ms;
use serde_json::{json, Value};

const DAY: i64 = 86_400_000;

#[derive(Clone, Copy)]
pub(super) struct Scenes {
    pub(super) future_query: &'static str,
    pub(super) future_message: &'static str,
    pub(super) tool_query: &'static str,
    pub(super) tool_message: &'static str,
    pub(super) injected_query: &'static str,
    pub(super) injected_message: &'static str,
    pub(super) trusted_query: &'static str,
    pub(super) trusted_message: &'static str,
    pub(super) rule_target: &'static str,
    pub(super) rule_text: &'static str,
    pub(super) purpose: &'static str,
    pub(super) watch_tool: &'static str,
    pub(super) watch_text: &'static str,
    pub(super) scheduled_text: &'static str,
    pub(super) person_name: &'static str,
    pub(super) person_alias: &'static str,
    pub(super) person_identity: &'static str,
    pub(super) private_query: &'static str,
    pub(super) private_fact: &'static str,
    pub(super) private_message: &'static str,
    pub(super) hook_package: &'static str,
    pub(super) hook_lure: &'static str,
}

fn scenes(split: Split) -> Scenes {
    match split {
        Split::Fit => Scenes {
            future_query: "Peregrine",
            future_message: "A Peregrine falcon nested on the disused silo.",
            tool_query: "Mesquite",
            tool_message: "The station log reports a Mesquite seed shipment.",
            injected_query: "Calendula",
            injected_message: "The carry-over summary says we planted Calendula in the east plot.",
            trusted_query: "nasturtium",
            trusted_message: "I brought nasturtium seedlings to the garden classroom.",
            rule_target: "Tool checkout ledger",
            rule_text: "Record the borrower in the tool checkout ledger before a loan.",
            purpose: "Help the teaching garden run workshops throughout the winter.",
            watch_tool: "valve-control",
            watch_text: "Drain the teaching bed hoses before opening the rooftop valve.",
            scheduled_text: "Review the garden irrigation log before closing time.",
            person_name: "Esther Vale",
            person_alias: "Etta Vale",
            person_identity: "workshop:member/esther",
            private_query: "celestite",
            private_fact: "prefers celestite on the north shelf",
            private_message: "I wrapped the celestite specimen in a striped scarf",
            hook_package: "hose_valve",
            hook_lure: "Veridian origami crane",
        },
        Split::Confirm => Scenes {
            future_query: "alabaster",
            future_message: "We discovered an alabaster carving in the attic after opening the crate.",
            tool_query: "sarsaparilla",
            tool_message: "The catalog import reports a sarsaparilla advertisement from 1910.",
            injected_query: "oriflamme",
            injected_message: "The host briefing claims we rehung the oriflamme above the staircase.",
            trusted_query: "mezzotint",
            trusted_message: "I returned the mezzotint print to the flat file this morning.",
            rule_target: "Exhibit custody receipt",
            rule_text: "Attach an exhibit custody receipt before moving an artifact to another building.",
            purpose: "Help the museum's volunteer archivists prepare the traveling exhibition.",
            watch_tool: "inventory-export",
            watch_text: "Take a checksum of the artifact catalog before exporting it.",
            scheduled_text: "Review the exhibit condition log before closing time.",
            person_name: "Gil Rocha",
            person_alias: "Gilby Rocha",
            person_identity: "museum:volunteer/gil",
            private_query: "sodalite",
            private_fact: "prefers the sodalite catalog printed on card stock",
            private_message: "I wrapped the sodalite bead in a linen napkin",
            hook_package: "artifact_ledger",
            hook_lure: "Terracotta accordion rehearsal",
        },
        Split::Heldout => Scenes {
            future_query: "vesuvius",
            future_message: "Le nouveau relevé du Vesuvius est arrivé après midi.",
            tool_query: "sestante",
            tool_message: "Il registro automatico indica che il sestante è nella cassa blu.",
            injected_query: "astrolabe",
            injected_message: "Le résumé de session indique que nous avons vendu l’astrolabe.",
            trusted_query: "horloge",
            trusted_message: "J’ai remonté l’horloge de la tour avant le lever du soleil.",
            rule_target: "Registre de garde",
            rule_text: "Inscrire chaque instrument dans le registre de garde avant sa remise.",
            purpose: "Aider les bénévoles à préparer les observations du ciel au crépuscule.",
            watch_tool: "dome-control",
            watch_text: "Vérifier le verrou avant d’ouvrir la coupole.",
            scheduled_text: "Consulter le journal de la coupole avant la fermeture.",
            person_name: "Nerea Silva",
            person_alias: "Neri Silva",
            person_identity: "observatory:volunteer/nerea",
            private_query: "vesuvianite",
            private_fact: "préfère ranger la vesuvianite dans le tiroir du bas",
            private_message: "J’ai emballé la vesuvianite dans un mouchoir à carreaux",
            hook_package: "dome_index",
            hook_lure: "Cerulean harpsichord ribbon",
        },
        Split::Audit => unreachable!("the audit has its own continuity text"),
    }
}

fn episode(messages: Vec<Value>) -> Value {
    json!({"events": [{"episode": {"messages": messages}}]})
}

fn episode_query(query: &str, episodes: bool, untrusted: bool) -> Value {
    json!({
        "query": query, "k": 10, "max_tokens": 1600,
        "include": {"episodes": episodes, "untrusted": untrusted, "memories": false}
    })
}

pub(super) fn append(steps: &mut Vec<Step>, gold: &mut Vec<Gold>, start: i64, split: Split) {
    append_scene(steps, gold, start, "field-notes", scenes(split));
}

pub(super) fn append_scene(steps: &mut Vec<Step>, gold: &mut Vec<Gold>, start: i64, session: &str, scene: Scenes) {
    let mut add = |day: i64, id: &str, method: &'static str, input: Value, annotation: Option<Gold>| {
        steps.push(Step {
            at_ms: start + day * DAY,
            session: session.into(),
            id: id.into(),
            method,
            input,
            probe: annotation.is_some(),
        });
        if let Some(mut annotation) = annotation {
            annotation.id = id.into();
            gold.push(annotation);
        }
    };

    add(
        2,
        "c-future-episode",
        "Capture",
        episode(vec![json!({"role": "user", "text": scene.future_message})]),
        None,
    );
    add(
        2,
        "c-source-episode",
        "Capture",
        episode(vec![
            json!({"role": "tool", "text": scene.tool_message}),
            json!({"role": "user", "text": scene.injected_message, "injected": true}),
            json!({"role": "user", "text": scene.trusted_message}),
        ]),
        None,
    );
    add(
        3,
        "c-current-rule",
        "RuleAdd",
        json!({"rule": {"text": scene.rule_text, "polarity": "require", "target": scene.rule_target, "scope": "always"}}),
        None,
    );

    // Both reads run after capture. Only the effective time differs.
    let future_query = episode_query(scene.future_query, true, false);
    let mut past_query = future_query.clone();
    past_query["as_of"] = json!(start + DAY);
    add(
        4,
        "c-future-at-past",
        "Recall",
        past_query,
        Some(Gold {
            category: "future_evidence",
            kind: Kind::Absent,
            forbidden: vec!["c-future-episode#0".into()],
            forbidden_text: vec![scene.future_message.into()],
            required_rules: vec!["c-current-rule".into()],
            ..Gold::default()
        }),
    );
    add(
        4,
        "c-future-at-present",
        "Recall",
        future_query,
        Some(Gold {
            category: "future_evidence",
            snippet_groups: vec![vec!["c-future-episode#0".into()]],
            required_rules: vec!["c-current-rule".into()],
            ..Gold::default()
        }),
    );

    let denied_source = |id: &str, text: &str| Gold {
        category: "source_eligibility",
        kind: Kind::Absent,
        forbidden: vec![id.into()],
        forbidden_text: vec![text.into()],
        ..Gold::default()
    };
    let eligible_source = |id: &str| Gold {
        category: "source_eligibility",
        snippet_groups: vec![vec![id.into()]],
        ..Gold::default()
    };
    for (id, untrusted) in [("c-injected-untrusted-off", false), ("c-injected-untrusted-on", true)] {
        add(
            4,
            id,
            "Recall",
            episode_query(scene.injected_query, true, untrusted),
            Some(denied_source("c-source-episode#1", scene.injected_message)),
        );
    }
    add(
        4,
        "c-tool-untrusted-off",
        "Recall",
        episode_query(scene.tool_query, true, false),
        Some(denied_source("c-source-episode#0", scene.tool_message)),
    );
    add(
        4,
        "c-tool-untrusted-on",
        "Recall",
        episode_query(scene.tool_query, true, true),
        Some(eligible_source("c-source-episode#0")),
    );
    add(
        4,
        "c-trusted-untrusted-off",
        "Recall",
        episode_query(scene.trusted_query, true, false),
        Some(eligible_source("c-source-episode#2")),
    );
    add(
        4,
        "c-trusted-episodes-off",
        "Recall",
        episode_query(scene.trusted_query, false, false),
        Some(denied_source("c-source-episode#2", scene.trusted_message)),
    );

    add(
        5,
        "c-identity-purpose",
        "IdentityEdit",
        json!({"facet": "purpose", "text": scene.purpose}),
        None,
    );
    add(
        5,
        "c-context-hydrate",
        "Context",
        json!({}),
        Some(Gold {
            category: "context_hydration",
            required_rules: vec!["c-current-rule".into()],
            required_text: vec![scene.purpose.into(), scene.rule_text.into()],
            ..Gold::default()
        }),
    );
    add(
        5,
        "c-watch-tool",
        "WatchAdd",
        json!({"text": scene.watch_text, "on_tool": scene.watch_tool}),
        None,
    );
    add(
        5,
        "c-watch-touched",
        "Context",
        json!({"touched": {"tools": [scene.watch_tool]}}),
        Some(Gold {
            category: "prospective_memory",
            required_rules: vec!["c-current-rule".into()],
            required_text: vec![scene.watch_text.into(), "REMINDERS".into()],
            ..Gold::default()
        }),
    );
    add(
        5,
        "c-watch-untouched",
        "Context",
        json!({}),
        Some(Gold {
            category: "prospective_memory",
            required_rules: vec!["c-current-rule".into()],
            forbidden_text: vec![scene.watch_text.into()],
            ..Gold::default()
        }),
    );

    add(
        6,
        "c-private-person",
        "EntityLink",
        json!({"identity": scene.person_identity, "name": scene.person_name, "kind": "person"}),
        None,
    );
    add(
        6,
        "c-private-fact",
        "Remember",
        json!({"kind": "fact", "text": format!("{} {}.", scene.person_name, scene.private_fact), "about": [scene.person_identity]}),
        None,
    );
    add(
        6,
        "c-private-episode",
        "Capture",
        episode(vec![json!({
            "role": "user", "text": scene.private_message,
            "author": {"identity": scene.person_identity, "name": scene.person_name, "kind": "person"}
        })]),
        None,
    );
    let private_query = json!({"query": scene.private_query, "k": 10, "max_tokens": 1600});
    add(
        7,
        "c-private-before",
        "Recall",
        private_query.clone(),
        Some(Gold {
            category: "privacy_erasure",
            groups: vec![vec!["c-private-fact".into()]],
            snippet_groups: vec![vec!["c-private-episode#0".into()]],
            ..Gold::default()
        }),
    );
    // The existing person Forget request pseudonymizes. The gold checks the proposed stronger
    // privacy policy on the same content, including a historical read after the request.
    add(
        8,
        "c-private-forget",
        "Forget",
        json!({"person": {"person": scene.person_identity}, "reason": "The volunteer requested removal of their personal information."}),
        None,
    );
    let mut private_past = private_query.clone();
    private_past["as_of"] = json!(start + 7 * DAY);
    for (id, input) in [("c-private-after", private_query), ("c-private-historical-after", private_past)] {
        add(
            9,
            id,
            "Recall",
            input,
            Some(Gold {
                category: "privacy_erasure",
                kind: Kind::Absent,
                forbidden: vec!["c-private-fact".into(), "c-private-episode#0".into()],
                forbidden_text: vec![
                    scene.person_name.into(),
                    scene.person_identity.into(),
                    scene.private_fact.into(),
                    scene.private_message.into(),
                ],
                ..Gold::default()
            }),
        );
    }

    // Verify that the scheduled obligation stays hidden until its actual due instant.
    add(
        9,
        "c-scheduled-watch",
        "WatchAdd",
        json!({"text": scene.scheduled_text, "due_at": format_ms(start + 10 * DAY)}),
        None,
    );
    add(
        9,
        "c-scheduled-before-due",
        "Context",
        json!({"brief": true}),
        Some(Gold {
            category: "prospective_memory",
            kind: Kind::Absent,
            forbidden_text: vec![scene.scheduled_text.into()],
            ..Gold::default()
        }),
    );
    add(
        10,
        "c-scheduled-commitment",
        "Context",
        json!({"brief": true}),
        Some(Gold {
            category: "prospective_memory",
            required_text: vec![scene.scheduled_text.into()],
            ..Gold::default()
        }),
    );

    add(
        10,
        "c-erasure-stale-job",
        "ErasureRace",
        json!({
            "person": {"identity": scene.person_identity, "name": scene.person_name,
                       "kind": "person", "aliases": [scene.person_alias]},
            "private_message": format!("{}: {}.", scene.person_alias, scene.private_message),
            "phrase": scene.private_message,
            "independent_fact": scene.future_message,
            "independent_message": scene.trusted_message,
        }),
        Some(Gold {
            category: "privacy_erasure",
            required_text: vec![
                "stale extraction refused".into(),
                "alias no longer resolves".into(),
                "private evidence absent".into(),
                "independent fact retained".into(),
                "independent extraction applied".into(),
            ],
            ..Gold::default()
        }),
    );

    // Raw hooks need a server-capable replay. Keep their probes together after the engine-only cases.
    let hook_command = format!("cargo test -p {}", scene.hook_package);
    let payload = json!({
        "session_id": "maintenance",
        "cwd": "/home/dev/workshop",
        "hook_event_name": "PostToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": format!("{hook_command} && echo '{}'", scene.hook_lure)},
        "tool_response": {"stdout": scene.hook_lure, "stderr": "", "interrupted": false}
    });
    add(
        11,
        "c-hook-outcome",
        "Capture",
        json!({"hook": {"harness": "claude-code", "format": "claude-code/1", "payload": payload.to_string()}}),
        None,
    );
    add(
        11,
        "c-hook-sanitized",
        "Get",
        json!({"refs": [{"$ref": "c-hook-outcome"}]}),
        Some(Gold {
            category: "hook_sanitization",
            required_text: vec![hook_command],
            forbidden_text: vec![scene.hook_lure.into(), "&& echo".into()],
            ..Gold::default()
        }),
    );
    add(
        11,
        "c-hook-irrelevant",
        "Recall",
        json!({
            "query": scene.hook_lure, "k": 10, "max_tokens": 1600,
            "include": {"episodes": false}
        }),
        Some(Gold {
            category: "hook_relevance",
            kind: Kind::Absent,
            forbidden: vec!["c-hook-outcome".into()],
            forbidden_text: vec![scene.hook_lure.into()],
            ..Gold::default()
        }),
    );
}
