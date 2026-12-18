use std::collections::{BTreeMap, HashSet};

use super::*;
use crate::persona::cases;
use crate::persona::types::Split;

#[test]
fn profiles_keep_the_legacy_checkpoint_dimensions_and_gold_strength() {
    fn dimensions(gold: &[Gold]) -> BTreeMap<(&str, &'static str), usize> {
        let mut counts = BTreeMap::new();
        for row in gold {
            for (dimension, populated) in [
                ("probe", true),
                ("ranked", !row.groups.is_empty()),
                ("snippets", !row.snippet_groups.is_empty()),
                ("required rules", !row.required_rules.is_empty()),
                ("required text", !row.required_text.is_empty()),
                ("forbidden source", !row.forbidden.is_empty()),
                ("forbidden text", !row.forbidden_text.is_empty()),
                ("abstention", row.kind == Kind::Absent),
                ("ambiguity", row.kind == Kind::Ambiguous),
                ("conflict", row.kind == Kind::Conflict),
            ] {
                if populated {
                    *counts.entry((row.category, dimension)).or_default() += 1;
                }
            }
        }
        counts
    }

    let (_, reference) = cases::generate(42, Split::Heldout, 0, 0);
    let mut profile_queries = HashSet::new();
    for persona in 0..SCENES.len() {
        let (history, gold) = generate(42, persona, 11);
        assert_eq!(gold.len(), 44);
        assert_eq!(dimensions(&gold), dimensions(&reference));
        assert!(history.steps.windows(2).all(|pair| pair[0].at_ms <= pair[1].at_ms));

        let queries: HashSet<_> = history
            .steps
            .iter()
            .filter_map(|step| step.input["query"].as_str().map(str::to_owned))
            .collect();
        assert!(queries.is_disjoint(&profile_queries));
        profile_queries.extend(queries);

        let writes: BTreeMap<_, _> = history.steps.iter().filter(|s| !s.probe).map(|s| (s.id.as_str(), s)).collect();
        let hop = gold.iter().find(|row| row.category == "multi_hop").unwrap();
        assert_eq!(hop.groups.len(), 2);
        let origin = writes[hop.groups[0][0].as_str()];
        let destination = writes[hop.groups[1][0].as_str()];
        assert_ne!(origin.session, destination.session);
        assert_eq!(origin.input["about"][1], destination.input["about"][0]);
        assert_ne!(origin.input["about"][0], destination.input["about"][0]);

        for row in gold.iter().filter(|row| row.category == "absence") {
            assert!(row.groups.is_empty() && row.snippet_groups.is_empty());
            assert_eq!(row.forbidden.len(), 1);
            let near_miss = writes[row.forbidden[0].as_str()];
            let probe = history.steps.iter().find(|step| step.id == row.id).unwrap();
            assert_eq!(near_miss.input["about"][0], probe.input["about"][0]);
            assert!(near_miss.at_ms <= probe.at_ms);
        }
    }
}

#[test]
fn chronology_pins_both_valid_time_and_knowledge_time() {
    for persona in 0..SCENES.len() {
        let (history, _) = generate(42, persona, 0);
        let get = |id| history.steps.iter().find(|step| step.id == id).unwrap();
        let before_notice = get("address-before-notice");
        let later_read = get("address-knowledge-snapshot");
        let effective = &before_notice.input["as_of"];
        assert_eq!(*effective, get("address-amendment").input["valid_from"]);
        assert_eq!(*effective, get("address-at-boundary").input["as_of"]);
        assert_eq!(*effective, later_read.input["as_of"]);
        assert_eq!(
            later_read.input["known_at_revision"]["$revision"].as_str(),
            Some(before_notice.id.as_str())
        );
        assert!(before_notice.at_ms < get("address-amendment").at_ms);
        assert!(later_read.at_ms > get("address-amendment").at_ms);
        assert_eq!(get("milestone-yesterday").at_ms - get("milestone-last").at_ms, DAY);
    }
}
