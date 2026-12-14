//! Evidence assignment for explicit two-event comparisons.

use super::{
    calendar_word, date_windows, elapsed_days, event_term, request,
    source::{self, source_clauses, Assertion, Clause},
    terms, BTreeSet, FtsToken, Memory, Selection,
};

pub(super) fn select<'a>(
    query: &str,
    tokens: &[FtsToken],
    words: &[&str],
    now: i64,
    events: impl Iterator<Item = &'a Memory>,
) -> Option<Selection> {
    let result = request::parse(query, tokens, words)?;
    let Some(request::Pair {
        scope,
        endpoints: (left, right),
    }) = result
    else {
        return Some(Selection::Unsupported);
    };
    if source::denied(left) || source::denied(right) {
        return Some(Selection::Unsupported);
    }

    let windows = |part: &[&str]| {
        let first = part.first()?;
        let start = words.iter().position(|w| std::ptr::eq(w, first))?;
        date_windows(query, &tokens[start..start + part.len()], now)
    };
    let shared_windows = windows(scope);
    let shared = terms(
        scope
            .iter()
            .enumerate()
            .filter_map(|(i, &w)| (!(shared_windows.is_some() && calendar_word(scope, i))).then_some(w)),
    );
    let mut left = Endpoint::new(left, windows(left));
    let mut right = Endpoint::new(right, windows(right));
    (left.terms, right.terms) = endpoint_terms(&left.words, &right.words);
    left.action = local_action(&left.words, &left.terms);
    right.action = local_action(&right.words, &right.terms);
    if left.terms.is_empty() || right.terms.is_empty() {
        return Some(Selection::Unsupported);
    }
    let left_norm = action_terms(&left.terms);
    let right_norm = action_terms(&right.terms);
    if left_norm.is_subset(&right_norm) || right_norm.is_subset(&left_norm) {
        return Some(Selection::Unsupported);
    }

    let mut left_matches = Matches::default();
    let mut right_matches = Matches::default();
    let bounded = shared_windows.is_some();
    for event in events.filter(|event| contains(&shared_windows, event.valid_from)) {
        for clause in source_clauses(event) {
            if !shared.is_subset(&clause.literal) {
                continue;
            }
            left_matches.add(event, &left, &right, &clause, &shared, bounded);
            right_matches.add(event, &right, &left, &clause, &shared, bounded);
        }
    }
    let (Some((a, first)), Some((b, second))) = (left_matches.unique(), right_matches.unique()) else {
        return Some(Selection::Unsupported);
    };
    if a.rid == b.rid {
        return Some(Selection::Unsupported);
    }
    let mut pair = [a, b];
    pair.sort_unstable_by_key(|m| (m.valid_from, m.rid));
    let ids = pair.map(|m| m.rid);
    Some(if first == Proof::Exact && second == Proof::Exact {
        Selection::Pair(ids)
    } else {
        Selection::Observations(ids)
    })
}

type Windows = Option<Vec<(i64, i64)>>;

struct Endpoint<'q> {
    words: Vec<&'q str>,
    terms: BTreeSet<String>,
    windows: Windows,
    action: Option<source::Action>,
}

impl<'q> Endpoint<'q> {
    fn new(words: &[&'q str], windows: Windows) -> Self {
        let words = words
            .iter()
            .enumerate()
            .filter_map(|(i, &w)| (!(windows.is_some() && calendar_word(words, i))).then_some(w))
            .collect();
        Self {
            words,
            terms: BTreeSet::new(),
            windows,
            action: None,
        }
    }
}

fn contains(windows: &Windows, time: i64) -> bool {
    windows
        .as_ref()
        .is_none_or(|windows| windows.iter().any(|&(start, end)| start <= time && time < end))
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Proof {
    Reference,
    Related,
    Exact,
}

#[derive(Default)]
struct Matches<'a> {
    witnesses: Vec<(&'a Memory, Proof)>,
    denials: Vec<i64>,
}

impl<'a> Matches<'a> {
    fn add(
        &mut self,
        event: &'a Memory,
        endpoint: &Endpoint<'_>,
        other: &Endpoint<'_>,
        clause: &Clause,
        scope: &BTreeSet<String>,
        bounded: bool,
    ) {
        if !contains(&endpoint.windows, event.valid_from)
            || clause.assertion == Assertion::Reference && (bounded || endpoint.windows.is_some())
        {
            return;
        }
        let proof = endpoint.proof(other, clause, scope);
        let Some(proof) = proof else { return };
        if clause.assertion == Assertion::Denial {
            self.denials.push(event.valid_from);
            return;
        }
        let proof = match clause.assertion {
            Assertion::Reference => Proof::Reference,
            _ => proof,
        };
        if let Some((_, current)) = self.witnesses.iter_mut().find(|(row, _)| row.rid == event.rid) {
            *current = (*current).max(proof);
        } else {
            self.witnesses.push((event, proof));
        }
    }

    fn unique(&self) -> Option<(&'a Memory, Proof)> {
        // Dependent references cannot take precedence over a direct witness
        // to an occurrence. Without one they still need a unique source.
        let has_direct = self.witnesses.iter().any(|(_, proof)| *proof != Proof::Reference);
        let mut witnesses = self
            .witnesses
            .iter()
            .copied()
            .filter(|(_, proof)| !has_direct || *proof != Proof::Reference);
        let (row, proof) = witnesses.next()?;
        (witnesses.next().is_none()
            && !self
                .denials
                .iter()
                .any(|&time| proof == Proof::Reference || elapsed_days(time, row.valid_from) == 0))
        .then_some((row, proof))
    }
}

fn action_terms(terms: &BTreeSet<String>) -> BTreeSet<&str> {
    terms
        .iter()
        .map(|term| source::action(term).map_or(term.as_str(), |action| action))
        .collect()
}

fn local_action(words: &[&str], expected: &BTreeSet<String>) -> Option<source::Action> {
    let mut actions = words.iter().enumerate().filter_map(|(i, w)| {
        Some(source::Action {
            predicate: source::action(&event_term(w))?,
            object: source::object(words, i),
        })
    });
    let mut action = actions.next()?;
    if action.object.is_empty() {
        let mut anchors = expected.iter().filter(|term| source::action(term) != Some(action.predicate));
        if let (Some(anchor), None) = (anchors.next(), anchors.next()) {
            action.object.insert(anchor.clone());
        }
    }
    (actions.next().is_none() && !action.object.is_empty()).then_some(action)
}

impl Endpoint<'_> {
    fn proof(&self, other: &Self, clause: &Clause, scope: &BTreeSet<String>) -> Option<Proof> {
        if let Some(action) = &self.action {
            return clause
                .actions
                .iter()
                .filter(|(observed, local)| {
                    observed.predicate == action.predicate && action.object.is_subset(&observed.object) && scope.is_subset(local)
                })
                .filter_map(|(_, local)| {
                    if self.terms.is_subset(local) {
                        Some(Proof::Exact)
                    } else if self
                        .terms
                        .iter()
                        .all(|term| local.contains(term) || source::action(term) == Some(action.predicate))
                    {
                        Some(Proof::Related)
                    } else {
                        None
                    }
                })
                .max();
        }
        if self.terms.is_subset(&clause.literal) {
            Some(Proof::Exact)
        } else {
            reports_occurrence(&self.terms, &other.terms, &clause.literal).then_some(Proof::Related)
        }
    }
}

fn endpoint_terms(left: &[&str], right: &[&str]) -> (BTreeSet<String>, BTreeSet<String>) {
    let left = left.strip_suffix(&["only"]).unwrap_or(left);
    let mut lhs = terms(left.iter().copied());
    let note = right.windows(3).position(|w| matches!(w, ["in", "my" | "our" | "the", "notes"]));
    let mut rhs = terms(
        right
            .iter()
            .enumerate()
            .filter_map(|(i, &w)| (Some(i) != note.map(|n| n + 2)).then_some(w)),
    );
    // Coordinated gerunds can share an object. A possessive pronoun can
    // carry an object into the other endpoint (“planting the hedge and its removal”).
    if let (Some(a), Some(b)) = (left.first(), right.first()) {
        if lhs.len() == 1 && a.ends_with("ing") && b.ends_with("ing") {
            let action = event_term(b);
            lhs.extend(rhs.iter().filter(|term| **term != action).cloned());
        }
        if a.ends_with("ing") && rhs.len() == 1 && right.contains(&"its") {
            let action = event_term(a);
            rhs.extend(lhs.iter().filter(|term| **term != action).cloned());
        }
    }
    if right
        .windows(3)
        .any(|w| matches!(w, ["take" | "taking" | "took", "it" | "them", "down"]))
    {
        rhs.remove("take");
        rhs.remove("down");
        rhs.insert("remov".into());
    }
    if rhs.len() == 1 && right.iter().any(|w| matches!(*w, "it" | "them")) {
        if let Some(head) = left.iter().rev().map(|w| event_term(w)).find(|w| lhs.contains(w)) {
            if lhs.len() > 1 {
                rhs.insert(head);
            }
        }
    }
    (lhs, rhs)
}

fn reports_occurrence(expected: &BTreeSet<String>, other: &BTreeSet<String>, source: &BTreeSet<String>) -> bool {
    // A report naming a concrete activity can establish the milestone even
    // if the record uses “logged” where the question uses a performance verb.
    // Shared project terms alone cannot distinguish the two endpoints.
    let mut missing = expected.difference(source);
    missing
        .next()
        .is_some_and(|w| matches!(w.as_str(), "appli" | "finish" | "complet" | "perform" | "conduct"))
        && missing.next().is_none()
        && source
            .iter()
            .any(|w| matches!(w.as_str(), "record" | "log" | "document" | "report"))
        && expected.difference(other).filter(|w| source.contains(*w)).take(2).count() == 2
}
