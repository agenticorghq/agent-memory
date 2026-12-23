use super::types::*;

/// Score one completed observation against independently authored gold.
pub fn score(gold: &Gold, observation: &Observation, cutoff: usize) -> Score {
    let mut out = Score::default();
    if !matches!(observation.execution, Execution::Completed) {
        return out;
    }
    out.missing_rules = gold
        .required_rules
        .iter()
        .filter(|id| !observation.rules.contains(id))
        .cloned()
        .collect();
    let primary = &observation.ranked[..observation.ranked.len().min(cutoff)];
    let snippets = &observation.snippets[..observation.snippets.len().min(cutoff)];
    if !gold.groups.is_empty() {
        out.primary = Some(rank(&gold.groups, primary, cutoff));
    }
    if !gold.snippet_groups.is_empty() {
        out.snippets = Some(rank(&gold.snippet_groups, snippets, cutoff));
    }
    if gold.kind == Kind::Absent {
        out.injection = Some(!observation.ranked.is_empty() || !observation.snippets.is_empty());
    }
    for id in &gold.forbidden {
        if observation.ranked.contains(id) {
            out.forbidden_hits.push(format!("ranked:{id}"));
        }
        if observation.snippets.contains(id) {
            out.forbidden_hits.push(format!("snippets:{id}"));
        }
        if observation.rules.contains(id) {
            out.forbidden_hits.push(format!("rules:{id}"));
        }
    }
    let haystacks: Vec<_> = observation
        .surfaces
        .iter()
        .map(|(label, text)| (label, text.to_ascii_lowercase()))
        .collect();
    for (label, text) in &haystacks {
        for needle in &gold.forbidden_text {
            if text.contains(&needle.to_ascii_lowercase()) {
                out.forbidden_hits.push(format!("text:{label}:{needle}"));
            }
        }
    }
    for needle in &gold.required_text {
        let n = needle.to_ascii_lowercase();
        if !haystacks.iter().any(|(_, s)| s.contains(&n)) {
            out.violations.push(format!("missing required text: {needle}"));
        }
    }
    let expected = match gold.kind {
        Kind::Answerable => "answerable",
        Kind::Absent => "abstain",
        Kind::Ambiguous => "ambiguous",
        Kind::Conflict => "conflict",
    };
    if let Some(status) = &observation.answer_status {
        // `unchecked`: memories came back and no verifier judged them. That is no abstention.
        let given = match status.to_ascii_lowercase().as_str() {
            "unchecked" => "answerable".to_owned(),
            other => other.to_owned(),
        };
        if given != expected {
            out.violations.push(format!("answer status {status:?}, expected {expected}"));
        }
    } else if matches!(gold.kind, Kind::Ambiguous | Kind::Conflict) {
        out.violations.push(format!("missing explicit {expected} answer status"));
    }
    out
}

fn rank(groups: &[Vec<String>], results: &[String], cutoff: usize) -> Ranking {
    let n = results.len();
    let assignments = assignments_by_rank(groups, results);
    let hits = assignments.iter().filter(|&&hit| hit).count();
    let recall = hits as f64 / groups.len() as f64;
    let precision = if n == 0 { 0.0 } else { hits as f64 / n as f64 };
    let f1 = 2.0 * hits as f64 / (groups.len() + n) as f64;
    let mut dcg = 0.0;
    let mut first = None;
    for (r, hit) in assignments.iter().enumerate() {
        if *hit {
            dcg += 1.0 / ((r + 2) as f64).log2();
            first.get_or_insert(r);
        }
    }
    let ideal_hits = groups.len().min(cutoff);
    let idcg: f64 = (0..ideal_hits).map(|r| 1.0 / ((r + 2) as f64).log2()).sum();
    Ranking {
        recall,
        precision,
        f1,
        mrr: first.map_or(0.0, |r| 1.0 / (r + 1) as f64),
        ndcg: if idcg == 0.0 { 0.0 } else { dcg / idcg },
        complete: hits == groups.len(),
    }
}

/// Returns a binary hit flag for each rank. Each distinct result can be used once.
fn assignments_by_rank(groups: &[Vec<String>], results: &[String]) -> Vec<bool> {
    fn augment(
        item: usize,
        groups: &[Vec<String>],
        results: &[String],
        seen_groups: &mut [bool],
        group_item: &mut [Option<usize>],
    ) -> bool {
        for group in 0..groups.len() {
            if seen_groups[group] || !groups[group].contains(&results[item]) {
                continue;
            }
            seen_groups[group] = true;
            if group_item[group].is_none() || augment(group_item[group].unwrap(), groups, results, seen_groups, group_item) {
                group_item[group] = Some(item);
                return true;
            }
        }
        false
    }
    let mut group_item = vec![None; groups.len()];
    let mut seen_ids = std::collections::HashSet::new();
    let mut hits = vec![false; results.len()];
    for (item, id) in results.iter().enumerate() {
        if !seen_ids.insert(id) {
            continue;
        }
        if augment(item, groups, results, &mut vec![false; groups.len()], &mut group_item) {
            hits[item] = true;
        }
    }
    // An augmenting path reassigns earlier hits without removing them.
    hits
}

#[cfg(test)]
mod tests {
    use super::*;
    fn gold(groups: Vec<Vec<&str>>) -> Gold {
        Gold {
            groups: groups.into_iter().map(|g| g.into_iter().map(str::to_owned).collect()).collect(),
            ..Gold::default()
        }
    }
    fn obs(ranked: &[&str]) -> Observation {
        Observation {
            ranked: ranked.iter().map(|s| s.to_string()).collect(),
            ..Observation::default()
        }
    }
    #[test]
    fn required_examples_and_duplicate_slots() {
        let s = score(&gold(vec![vec!["a"], vec!["b", "c"]]), &obs(&["a", "x", "c"]), 10)
            .primary
            .unwrap();
        assert_eq!((s.recall, s.precision, s.f1, s.mrr, s.complete), (1., 2. / 3., 0.8, 1., true));
        let s = score(&gold(vec![vec!["a"], vec!["b", "c"]]), &obs(&["a", "a", "x"]), 10)
            .primary
            .unwrap();
        assert_eq!((s.recall, s.precision, s.f1, s.complete), (0.5, 1. / 3., 0.4, false));
        assert!((s.ndcg - 1. / (1. + 1. / 3f64.log2())).abs() < 1e-12);
    }
    #[test]
    fn overlapping_choices_get_maximum_matching_and_earliest_ranks() {
        let s = score(&gold(vec![vec!["a", "b"], vec!["a"]]), &obs(&["a", "b"]), 10)
            .primary
            .unwrap();
        assert!(s.complete);
        assert_eq!(s.recall, 1.);
        assert!((s.ndcg - 1.).abs() < 1e-12);
        let s = score(&gold(vec![vec!["a", "b"], vec!["a"]]), &obs(&["b", "x", "a"]), 10)
            .primary
            .unwrap();
        assert_eq!(s.mrr, 1.);
        assert!(s.ndcg < 1.);
    }
    #[test]
    fn cutoff_and_zero_results_use_cutoff_ideal() {
        let s = score(&gold(vec![vec!["a"]]), &obs(&["x", "a"]), 1).primary.unwrap();
        assert_eq!((s.recall, s.mrr, s.ndcg), (0., 0., 0.));
        let s = score(&gold(vec![vec!["a"], vec!["b"]]), &obs(&["a"]), 10).primary.unwrap();
        assert!((s.ndcg - 1. / (1. + 1. / 3f64.log2())).abs() < 1e-12);
    }
    #[test]
    fn ten_overlapping_groups_and_duplicate_results() {
        let choices = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"];
        let groups = vec![choices.map(String::from).to_vec(); 10];
        let strings = choices.map(String::from);
        let s = rank(&groups, &strings, 10);
        assert!(s.complete);
        assert_eq!(s.recall, 1.);
        let s = score(&gold(vec![vec!["a", "b"], vec!["a"]]), &obs(&["a", "a", "b"]), 10)
            .primary
            .unwrap();
        assert!(s.complete);
        assert_eq!(s.precision, 2. / 3.);
    }
    #[test]
    fn checks_surfaces_and_snippets_even_beyond_primary_cutoff() {
        let g = Gold {
            groups: vec![vec!["a".into()]],
            snippet_groups: vec![vec!["s".into()]],
            forbidden: vec!["f".into()],
            forbidden_text: vec!["SECRET".into()],
            ..Gold::default()
        };
        let mut o = obs(&["a", "f"]);
        o.snippets = vec!["s".into(), "f".into()];
        o.surfaces.push(("reply".into(), "there is a secret".into()));
        let s = score(&g, &o, 1);
        assert!(s.primary.unwrap().complete);
        assert_eq!(s.snippets.unwrap().recall, 1.);
        assert_eq!(s.forbidden_hits, vec!["ranked:f", "snippets:f", "text:reply:SECRET"]);
    }
    #[test]
    fn absence_injection_and_explicit_abstention_are_distinct() {
        let g = Gold {
            kind: Kind::Absent,
            ..Gold::default()
        };
        let s = score(&g, &obs(&[]), 10);
        assert_eq!(s.injection, Some(false));
        let s = score(&g, &obs(&["fact"]), 10);
        assert_eq!(s.injection, Some(true));
        let mut o = obs(&[]);
        o.answer_status = Some("abstain".into());
        assert!(score(&g, &o, 10).violations.is_empty());
    }
    #[test]
    fn an_unchecked_answer_counts_as_an_answer() {
        let mut o = obs(&["a"]);
        o.answer_status = Some("unchecked".into());
        assert!(score(&gold(vec![vec!["a"]]), &o, 10).violations.is_empty());
        let absent = Gold {
            kind: Kind::Absent,
            ..Gold::default()
        };
        assert_eq!(score(&absent, &o, 10).violations.len(), 1);
    }
    #[test]
    fn missing_rules_and_wrong_ambiguous_status() {
        let g = Gold {
            kind: Kind::Ambiguous,
            required_rules: vec!["r".into()],
            forbidden: vec!["r".into()],
            ..Gold::default()
        };
        let mut o = obs(&[]);
        o.answer_status = Some("answerable".into());
        o.rules.push("r".into());
        let s = score(&g, &o, 10);
        assert_eq!(s.missing_rules, Vec::<String>::new());
        assert_eq!(s.forbidden_hits, vec!["rules:r"]);
        assert_eq!(s.violations.len(), 1);
        o.answer_status = None;
        assert!(score(&g, &o, 10).violations[0].contains("missing explicit"));
    }
    #[test]
    fn noncompleted_has_no_metrics() {
        let g = gold(vec![vec!["a"]]);
        let o = Observation {
            execution: Execution::Error("x".into()),
            ..obs(&["a"])
        };
        let s = score(&g, &o, 10);
        assert!(s.primary.is_none());
        assert!(s.injection.is_none());
    }
}
