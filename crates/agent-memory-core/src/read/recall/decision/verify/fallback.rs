use super::*;

/// Matches a label by its words. `None`: a phrase of at least [`PHRASE_TERMS`] content terms shares
/// too few of them with any candidate, so its meaning has to be judged some other way.
pub(super) fn label_match(
    query: &str,
    scoped: &Scoped<'_>,
    snippets: &[Snippet],
    reads: &[Reads],
    operator: &mut Operator,
) -> Option<Choice> {
    let q_terms = content_terms(query);
    if q_terms.is_empty() {
        return Some(Choice::by_words(Decision::Answerable));
    }
    let needed = q_terms.len().min(2);
    let shared = |terms: HashSet<String>| Some(q_terms.iter().filter(|t| terms.contains(*t)).count()).filter(|n| *n >= needed);
    let mems: Vec<(MemRid, usize)> = scoped
        .eligible
        .iter()
        .filter_map(|m| {
            let mut terms = content_terms(&m.text);
            if !m.search_extra.is_empty() {
                terms.extend(content_terms(&m.search_extra));
            }
            Some((m.rid, shared(terms)?))
        })
        .collect();
    let snips: Vec<usize> = snippets
        .iter()
        .zip(reads)
        .enumerate()
        .filter(|(_, (s, reads))| **reads != Reads::NOTHING && shared(content_terms(&s.text)).is_some())
        .map(|(i, _)| i)
        .collect();
    if mems.is_empty() && snips.is_empty() {
        let miss = Decision::Abstain(AbstainReason::LabelLexicalMiss);
        return (q_terms.len() < PHRASE_TERMS).then(|| Choice::by_words(miss));
    }
    // A known conflict is what the keywords are about unless another memory has more of them. The
    // rank says little here: a memory can owe it to its tags.
    let most = mems.iter().map(|(_, n)| *n).max();
    let has = |rid: MemRid| mems.iter().find(|(r, _)| *r == rid).map(|(_, n)| *n);
    let about = |&&(a, b): &&(MemRid, MemRid)| has(a).is_some() && has(b).is_some() && has(a).max(has(b)) == most;
    if let Some(&(a, b)) = scoped.explicit_conflicts.iter().find(about) {
        *operator = Operator::Conflict;
        let related = mems.iter().map(|(r, _)| *r).filter(|r| *r != a && *r != b).collect();
        let conflict = Decision::Supported {
            memories: vec![a, b],
            snippets: vec![],
            conflict: true,
        };
        return Some(Choice {
            related,
            ..Choice::by_words(conflict)
        });
    }
    let mut mem_ids: Vec<MemRid> = mems.into_iter().map(|(r, _)| r).collect();
    let reordered = partial::order_rids(&mut mem_ids, &scoped.partial_updates);
    if q_terms.len() >= 2 && !reordered {
        return Some(Choice::by_words(Decision::Answerable));
    }
    Some(Choice::by_words(Decision::selected(mem_ids, snips)))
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
        partial::order_rids(&mut ids, &scoped.partial_updates);
        ids.truncate(10);
        let snips: Vec<usize> = (0..snippets.len().min(4)).collect();
        return Decision::selected(ids, snips);
    }
    if lex.hits.is_empty() && scoped.eligible.is_empty() && snippets.is_empty() {
        return Decision::Abstain(AbstainReason::NoCandidates);
    }
    if !scoped.partial_updates.is_empty() {
        let mut ids: Vec<MemRid> = scoped.eligible.iter().map(|m| m.rid).collect();
        if partial::order_rids(&mut ids, &scoped.partial_updates) {
            ids.truncate(10);
            let snips: Vec<usize> = (0..snippets.len().min(4)).collect();
            return Decision::selected(ids, snips);
        }
    }
    Decision::Answerable
}
