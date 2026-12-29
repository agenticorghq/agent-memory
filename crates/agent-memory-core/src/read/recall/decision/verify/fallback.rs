use super::*;

/// How many of its content terms a label must share with a candidate to match it.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Words {
    /// All of them. If a candidate has only some, the verifier judges the label.
    All,
    /// Two, or its only one: the guess when no verifier runs.
    Two,
}

/// Matches a label by its words. `None`: it has to be judged by its meaning, because the closest candidate has only
/// some of its words, or because a phrase of at least [`PHRASE_TERMS`] content terms has too few of them anywhere.
pub(super) fn label_match(
    query: &str,
    scoped: &Scoped<'_>,
    snippets: &[Snippet],
    words: Words,
    operator: &mut Operator,
) -> Option<Decision> {
    let q_terms = content_terms(query);
    if q_terms.is_empty() {
        return Some(Decision::Answerable);
    }
    let needed = if words == Words::All { q_terms.len() } else { q_terms.len().min(2) };
    let mut most = 0;
    let mut matches = |text: &str, extra: &str| {
        let mut terms = content_terms(text);
        if !extra.is_empty() {
            terms.extend(content_terms(extra));
        }
        let shared = q_terms.intersection(&terms).count();
        most = most.max(shared);
        shared >= needed
    };
    let mems: Vec<MemRid> = scoped
        .eligible
        .iter()
        .filter(|m| matches(&m.text, &m.search_extra))
        .map(|m| m.rid)
        .collect();
    let snips: Vec<usize> = (0..snippets.len()).filter(|&i| matches(&snippets[i].text, "")).collect();
    if mems.is_empty() && snips.is_empty() {
        let judge = q_terms.len() >= PHRASE_TERMS || (words == Words::All && most > 0);
        return (!judge).then_some(Decision::Abstain(AbstainReason::LabelLexicalMiss));
    }
    if mems.len() >= 2 && !scoped.explicit_conflicts.is_empty() {
        let matched: HashSet<MemRid> = mems.iter().copied().collect();
        if let Some(&(a, b)) = scoped
            .explicit_conflicts
            .iter()
            .find(|&&(a, b)| matched.contains(&a) && matched.contains(&b))
        {
            *operator = Operator::Conflict;
            return Some(Decision::Supported {
                memories: vec![a, b],
                snippets: vec![],
                conflict: true,
            });
        }
    }
    if q_terms.len() >= 2 {
        return Some(Decision::Answerable);
    }
    Some(Decision::selected(mems, snips))
}

/// A phrase without shared words and without a verifier: the closest memories by cosine, since the
/// caller judges them itself (`verify_on_read = false`). Nothing close enough abstains.
pub(super) fn semantic_label(scoped: &Scoped<'_>, v_hits: &[(MemRid, f64)], operator: &mut Operator) -> Decision {
    let eligible: HashSet<MemRid> = scoped.eligible.iter().map(|m| m.rid).collect();
    let mut near: Vec<(MemRid, f64)> = v_hits
        .iter()
        .copied()
        .filter(|(rid, cos)| eligible.contains(rid) && *cos >= SEMANTIC_LABEL_COSINE)
        .collect();
    near.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let Some(&(_, best)) = near.first() else {
        return Decision::Abstain(AbstainReason::LabelLexicalMiss);
    };
    *operator = Operator::Observation;
    let picked = near
        .into_iter()
        .filter(|(_, c)| *c >= best - 0.06)
        .take(3)
        .map(|(r, _)| r)
        .collect();
    Decision::selected(picked, vec![])
}

/// High-recall delivery when no neural verifier is configured (e.g., offline CLI or frontier LLM
/// consumer mode). Enforces all deterministic entity-scoping and privacy invariants without
/// brittle English syntax vetoes.
pub(super) fn offline_fallback(
    plan: Plan<'_>,
    scoped: &Scoped<'_>,
    snippets: &[Snippet],
    lex: &LexResult,
    operator: &mut Operator,
) -> Decision {
    if !plan.factual() {
        return Decision::Answerable;
    }
    *operator = Operator::Observation;
    if scoped.eligible.is_empty() && snippets.is_empty() {
        return Decision::Abstain(AbstainReason::EntityScopedEmpty);
    }
    // A conflict found earlier, in the background, is the answer only if the memory that fits the
    // question best is one of its sides. Otherwise it would hide that memory.
    if let Some(best) = scoped.eligible.first().filter(|_| !scoped.explicit_conflicts.is_empty()) {
        let top_ids: HashSet<MemRid> = scoped.eligible.iter().take(6).map(|m| m.rid).collect();
        let lex_ids: HashSet<MemRid> = lex.hits.iter().map(|(m, _)| m.rid).collect();
        if let Some(&(a, b)) = scoped
            .explicit_conflicts
            .iter()
            .filter(|&&(a, b)| a == best.rid || b == best.rid)
            .find(|&&(a, b)| top_ids.contains(&a) && top_ids.contains(&b) && (lex_ids.contains(&a) || lex_ids.contains(&b)))
        {
            *operator = Operator::Conflict;
            return Decision::Supported {
                memories: vec![a, b],
                snippets: vec![],
                conflict: true,
            };
        }
    }
    if !scoped.direct.is_empty() {
        let mut ids: Vec<MemRid> = scoped.eligible.iter().map(|m| m.rid).collect();
        ids.truncate(10);
        let snips: Vec<usize> = (0..snippets.len().min(4)).collect();
        return Decision::selected(ids, snips);
    }
    if lex.hits.is_empty() && scoped.eligible.is_empty() && snippets.is_empty() {
        return Decision::Abstain(AbstainReason::NoCandidates);
    }
    Decision::Answerable
}
