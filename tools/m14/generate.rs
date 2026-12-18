//! Counterfactual assertions about fictional people and ordinary operations.

struct Action {
    root: &'static str,
    past: &'static str,
    nominal: &'static str,
    rival: &'static str,
    rival_nominal: &'static str,
    lexical_paraphrase: &'static str,
}

const TRAIN_ACTIONS: &[Action] = &[
    Action {
        root: "translate",
        past: "translated",
        nominal: "translation",
        rival: "transliterated",
        rival_nominal: "transliteration",
        lexical_paraphrase: "rendered into dialect",
    },
    Action {
        root: "classify",
        past: "classified",
        nominal: "classification",
        rival: "classicized",
        rival_nominal: "classicization",
        lexical_paraphrase: "sorted",
    },
    Action {
        root: "archive",
        past: "archived",
        nominal: "archival",
        rival: "architected",
        rival_nominal: "architecture",
        lexical_paraphrase: "filed away",
    },
    Action {
        root: "validate",
        past: "validated",
        nominal: "validation",
        rival: "valorized",
        rival_nominal: "valorization",
        lexical_paraphrase: "checked compliance for",
    },
];

const HOLDOUT_ACTIONS: &[Action] = &[
    Action {
        root: "authorize",
        past: "authorized",
        nominal: "authorization",
        rival: "authored",
        rival_nominal: "authorship",
        lexical_paraphrase: "gave clearance for",
    },
    Action {
        root: "analyze",
        past: "analyzed",
        nominal: "analysis",
        rival: "analogized",
        rival_nominal: "analogization",
        lexical_paraphrase: "examined",
    },
    Action {
        root: "digitize",
        past: "digitized",
        nominal: "digitization",
        rival: "digitated",
        rival_nominal: "digitation",
        lexical_paraphrase: "made a digital copy of",
    },
    Action {
        root: "laminate",
        past: "laminated",
        nominal: "lamination",
        rival: "lambasted",
        rival_nominal: "lambasting",
        lexical_paraphrase: "applied a protective film to",
    },
];

const TRAIN_PEOPLE: &[&str] = &["Nera", "Sovel", "Davin", "Talra"];
const HOLDOUT_PEOPLE: &[&str] = &["Yaret", "Juna", "Pelon", "Efris"];
const TRAIN_OBJECTS: &[&str] = &["charter", "diagram", "catalog", "index"];
const HOLDOUT_OBJECTS: &[&str] = &["poster", "certificate", "manifest", "drawing"];
const TRAIN_MODIFIERS: &[&str] = &["rectangular", "blue", "numbered", "miniature"];
const HOLDOUT_MODIFIERS: &[&str] = &["ornate", "folded", "violet", "oversized"];
const TRAIN_LOCATIONS: &[&str] = &["Willow Library", "North Quarter", "Municipal Studio", "Red Pavilion"];
const HOLDOUT_LOCATIONS: &[&str] = &["Ember Archive", "Cider Workshop", "East Terminal", "Falcon Hall"];

pub(crate) struct Pair {
    pub(crate) group: &'static str,
    pub(crate) query: String,
    pub(crate) observation: String,
    pub(crate) supported: bool,
}

pub(crate) fn pairs(held_out: bool) -> Vec<Pair> {
    let (actions, people, objects, modifiers, locations) = if held_out {
        (
            HOLDOUT_ACTIONS,
            HOLDOUT_PEOPLE,
            HOLDOUT_OBJECTS,
            HOLDOUT_MODIFIERS,
            HOLDOUT_LOCATIONS,
        )
    } else {
        (TRAIN_ACTIONS, TRAIN_PEOPLE, TRAIN_OBJECTS, TRAIN_MODIFIERS, TRAIN_LOCATIONS)
    };
    let mut pairs = Vec::new();
    for (action_index, action) in actions.iter().enumerate() {
        for (person_index, actor) in people.iter().enumerate() {
            for (object_index, object) in objects.iter().enumerate() {
                let other_object = objects[(object_index + 1) % objects.len()];
                let modifier = modifiers[(action_index + object_index) % modifiers.len()];
                let partner = people[(person_index + 1 + object_index % (people.len() - 1)) % people.len()];
                let location = locations[(action_index + person_index + object_index) % locations.len()];
                let root = action.root;
                for phrasing in 0..3 {
                    // A plain "for" frame omits the directional binding feature.
                    // This makes its same-words role swaps an order-only control.
                    let relation = if phrasing == 1 { "for" } else { "with" };
                    let query = match (held_out, phrasing) {
                        (false, 0) => format!("Where did {actor} {root} the {modifier} {object} {relation} {partner}?"),
                        (false, 1) => format!("Which place did {actor} {root} the {modifier} {object} {relation} {partner}"),
                        (false, _) => format!("Could you tell me where {actor} {root} the {modifier} {object} {relation} {partner}?"),
                        (true, 0) => format!("At which venue did {actor} {root} the {modifier} {object} {relation} {partner}?"),
                        (true, 1) => format!("Where had {actor} {root} {modifier} {object} {relation} {partner}"),
                        (true, _) => format!("Please tell me where {actor} {root} {modifier} {object} {relation} {partner}."),
                    };
                    // Each question, object, location, predicate and evidence frame
                    // appears in both supported pairs and their near misses.
                    let mut add = |group, observation, supported| {
                        pairs.push(Pair {
                            group,
                            query: query.clone(),
                            observation,
                            supported,
                        })
                    };
                    for nominal in [false, true] {
                        let action_text = match (held_out, nominal) {
                            (true, true) => format!("carried out the {} of", action.nominal),
                            (false, true) => format!("completed the {} of", action.nominal),
                            (_, false) => action.past.to_string(),
                        };
                        let render = |action_text: &str, actor: &str, object: &str, partner: &str, binding: &str| {
                            let statement = format!("{actor} {action_text} the {object} {binding} {partner}");
                            match (held_out, phrasing) {
                                (true, 0) => format!("Inside {location}, {statement}."),
                                (true, 1) => format!("{statement} in {location}."),
                                (true, _) => format!("In {location}, {statement}"),
                                (false, 0) => format!("{statement} at {location}."),
                                (false, 1) => format!("At {location}, {statement}."),
                                (false, _) => format!("{statement} within {location}"),
                            }
                        };
                        let object = format!("{modifier} {object}");
                        let group = if nominal { "nominal paraphrase" } else { "inflection" };
                        add(group, render(&action_text, actor, &object, partner, relation), true);
                        add(
                            "role swap (same words)",
                            render(&action_text, partner, &object, actor, relation),
                            false,
                        );
                        if relation == "with" {
                            add("wrong binding", render(&action_text, actor, &object, partner, "near"), false);
                        }
                        let unmodified = objects[object_index];
                        add(
                            "missing modifier",
                            render(&action_text, actor, unmodified, partner, relation),
                            false,
                        );
                        let other_object = format!("{modifier} {other_object}");
                        add("wrong object", render(&action_text, actor, &other_object, partner, relation), false);
                        let (negation, future) = if held_out { ("never", "might") } else { ("did not", "will") };
                        let bare = if nominal {
                            format!("complete the {} of", action.nominal)
                        } else {
                            root.to_string()
                        };
                        add(
                            "negation",
                            render(&format!("{negation} {bare}"), actor, &object, partner, relation),
                            false,
                        );
                        add(
                            "proposal",
                            render(&format!("{future} {bare}"), actor, &object, partner, relation),
                            false,
                        );
                        let rival = if nominal {
                            format!("completed the {} of", action.rival_nominal)
                        } else {
                            action.rival.to_string()
                        };
                        add("wrong action", render(&rival, actor, &object, partner, relation), false);
                    }
                }
            }
        }
    }
    pairs
}

/// Separate challenge probes for forms outside either generated grammar.
pub(crate) fn challenge() -> Vec<Pair> {
    let mut result = Vec::new();
    for action in HOLDOUT_ACTIONS {
        for name in HOLDOUT_PEOPLE {
            let query = format!("Where did {name} {} the crimson atlas?", action.root);
            let observation = format!("{name} {} the crimson atlas at the gallery.", action.lexical_paraphrase);
            result.push(Pair {
                group: "different-root paraphrase",
                query,
                observation,
                supported: true,
            });
            let query = format!("Where did {name} {} the crimson atlas?", action.root);
            let observation = format!("The crimson atlas was {} by {name} at the gallery.", action.past);
            result.push(Pair {
                group: "passive paraphrase",
                query,
                observation,
                supported: true,
            });
            let query = format!("Where did {name} {} the crimson atlas?", action.root);
            let observation = format!("{name} denied having {} the crimson atlas at the gallery.", action.past);
            result.push(Pair {
                group: "embedded denial",
                query,
                observation,
                supported: false,
            });
        }
    }
    result
}
