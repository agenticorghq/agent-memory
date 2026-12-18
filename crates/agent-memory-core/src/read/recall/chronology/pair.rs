//! Evidence assignment for explicit two-event comparisons.

use super::{
    calendar_word, date_windows, elapsed_days, event_term, fts,
    occurrence::DayProof,
    request,
    roles::{self, Argument},
    source::{self, source_clauses, Assertion, Clause},
    terms, BTreeSet, FtsToken, Memory, Selection,
};

pub(super) fn select<'a>(
    query: &str,
    tokens: &[FtsToken],
    words: &[&str],
    now: i64,
    events: impl Iterator<Item = &'a Memory>,
    aligner: &crate::read::recall::decision::semantic::SpanAligner<'_>,
) -> Option<Selection> {
    let result = request::parse(query, tokens, words)?;
    let Some(request::Pair {
        scope,
        actor,
        object,
        predicate,
        shared_topic,
        endpoints: (left, right),
    }) = result
    else {
        return Some(Selection::Unsupported);
    };
    if source::denied(left) || source::denied(right) {
        return Some(Selection::Unsupported);
    }
    let order = request::interval_order(words, (left, right));

    let windows = |part: &[&str]| {
        let first = part.first()?;
        let start = words.iter().position(|w| std::ptr::eq(w, first))?;
        date_windows(query, &tokens[start..start + part.len()], now)
    };
    let shared_windows = windows(scope);
    let mut shared = terms(
        scope
            .iter()
            .enumerate()
            .filter_map(|(i, &w)| (!(shared_windows.is_some() && calendar_word(scope, i))).then_some(w)),
    );
    // In a named project frame the trailing category may describe
    // the whole job rather than either of its individual steps.
    let frame = scope.last().filter(|w| {
        matches!(
            **w,
            "work" | "job" | "project" | "repair" | "trial" | "test" | "run" | "session" | "effort" | "process" | "challenge" | "log"
        )
    });
    let projected = shared.len() >= 4 && scope.contains(&"s") && frame.is_some_and(|w| shared.remove(&event_term(w)));
    let mut left = Endpoint::new(left, windows(left));
    let mut right = Endpoint::new(right, windows(right));
    let shared_actor = terms(actor.iter().copied());
    if object.is_empty() {
        left.coordinate_subject(&right);
        left.coordinate_modifiers(&mut right, predicate);
    }
    left.inherit_object(&right, object, scope);
    right.inherit_object(&left, object, scope);
    left.inherit_actor(&right, &shared_actor);
    right.inherit_actor(&left, &shared_actor);
    left.inherit_possessor(&right);
    right.inherit_possessor(&left);
    if left.terms.is_empty() || right.terms.is_empty() {
        return Some(Selection::Unsupported);
    }
    let left_norm = left.normalized();
    let right_norm = right.normalized();
    if (left_norm.is_subset(&right_norm) || right_norm.is_subset(&left_norm))
        && !left.reverses_roles(&right)
        && !disjoint(&left.windows, &right.windows)
    {
        return Some(Selection::Unsupported);
    }

    let mut left_matches = Matches::default();
    let mut right_matches = Matches::default();
    let owner = left
        .words
        .iter()
        .position(|w| *w == "s")
        .filter(|_| !right.words.contains(&"s"))
        .map(|i| terms(left.words[..i].iter().copied()))
        .unwrap_or_default();
    let bounded = shared_windows.is_some();
    // “In” can introduce a named job instead of a physical location.
    // Its owner and topic still have to appear in both observations.
    let location = (!bounded && !projected).then(|| roles::leading_location(scope)).flatten();
    let events_vec: Vec<&'a Memory> = events.collect();
    for &event in events_vec.iter().filter(|event| contains(&shared_windows, event.valid_from)) {
        for mut clause in source_clauses(event) {
            if !shared.is_subset(&clause.literal) {
                continue;
            }
            // A joint possessive on two named activities also scopes
            // the second completion. Do not mix sites or owners.
            if !clause.completed.is_empty() && !owner.is_subset(&clause.literal) {
                continue;
            }
            if let Some(requested) = &location {
                clause.actions.retain(|(action, _)| {
                    clause
                        .location
                        .iter()
                        .chain(&action.arguments)
                        .any(|found| requested.same_location(found))
                });
                if clause.actions.is_empty() {
                    continue;
                }
            }
            if shared_topic {
                let head = source::label_head(scope);
                clause.actions.retain(|(action, _)| {
                    (head == action.head && shared.is_subset(&action.object))
                        || action.arguments.iter().any(|arg| {
                            (arg.target() || arg.alternative_object(&action.predicate)) && arg.matches_head(head.as_deref(), &shared)
                        })
                });
                if clause.actions.is_empty() {
                    continue;
                }
            }
            left_matches.add(event, &left, &clause, &shared, bounded, shared_topic);
            right_matches.add(event, &right, &clause, &shared, bounded, shared_topic);
        }
    }
    let _ = aligner;
    let (Some((a, first)), Some((b, second))) = (left_matches.unique(), right_matches.unique()) else {
        return Some(Selection::Unsupported);
    };
    if a.rid == b.rid {
        return Some(Selection::Unsupported);
    }
    if order.is_some_and(|left_first| {
        if left_first {
            a.valid_from > b.valid_from
        } else {
            b.valid_from > a.valid_from
        }
    }) {
        return Some(Selection::Unsupported);
    }
    let mut pair = [a, b];
    pair.sort_unstable_by_key(|m| (m.valid_from, m.rid));
    let ids = pair.map(|m| m.rid);
    Some(if !projected && !shared_topic && first == Proof::Exact && second == Proof::Exact {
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
    actor: BTreeSet<String>,
    possessor: BTreeSet<String>,
    arguments: Vec<Argument>,
}

impl<'q> Endpoint<'q> {
    fn new(words: &[&'q str], windows: Windows) -> Self {
        let words = words.strip_prefix(&["the", "day"]).unwrap_or(words);
        let notes = words.windows(3).position(|w| matches!(w, ["in", "my" | "our" | "the", "notes"]));
        let words: Vec<_> = words
            .iter()
            .enumerate()
            .filter_map(|(i, &w)| {
                (!(windows.is_some() && calendar_word(words, i)) && !notes.is_some_and(|start| (start..start + 3).contains(&i)))
                    .then_some(w)
            })
            .collect();
        let action = source::requested_action(&words);
        let arguments = roles::obliques(&words);
        let terms = terms(words.iter().copied().enumerate().filter_map(|(i, w)| {
            let wrapper = w == "work" && i > 0 && words[i - 1] == "s" && words.get(i + 1).is_some_and(|w| w.ends_with("ing"));
            (!wrapper && !matches!(w, "only" | "his" | "hers")).then_some(w)
        }));
        Self {
            words,
            terms,
            windows,
            action,
            actor: BTreeSet::new(),
            possessor: BTreeSet::new(),
            arguments,
        }
    }

    // In "the club opening and closing the hall", "club" is the
    // subject of both verbs; in "did Nadia pin and stitch the hem",
    // "Nadia" is the subject of both bare infinitives.
    fn coordinate_subject(&mut self, next: &Self) {
        let Some(right) = &next.action else {
            return;
        };
        let (Some((&first, subject)), Some(&second)) = (self.words.split_last(), next.words.first()) else {
            return;
        };
        if subject.is_empty()
            || subject.contains(&"s")
            || right.noun_predicate
            || !right.actor.is_empty()
            || right.head.is_none()
            || right.elided_object
            || !right.wording.contains(&event_term(second))
        {
            return;
        }
        match &self.action {
            Some(left)
                if left.noun_predicate
                    && left.actor.is_empty()
                    && !left.object.is_empty()
                    && first.ends_with("ing")
                    && second.ends_with("ing") =>
            {
                let verb = source::direct_action(&self.words, subject.len());
                if verb.actor == left.object && verb.same_predicate(left) && verb.elided_object {
                    self.action = Some(verb);
                }
            }
            None if !first.ends_with("ing") && !second.ends_with("ing") && !super::STOP.contains(&first) => {
                let verb = source::direct_action(&self.words, subject.len());
                if !verb.actor.is_empty() && verb.elided_object {
                    self.action = Some(verb);
                }
            }
            _ => {}
        }
    }

    // Shared-head modifier coordination: "Alice's draft and final reports" or
    // "Alice publishing the draft and final reports" shares the head noun phrase
    // from `right` onto `left` and any predicate/actor from `left` (or header) onto `right`.
    fn coordinate_modifiers(&mut self, right: &mut Self, header_predicate: Option<&'q str>) {
        if (self.action.is_none() && header_predicate.is_none())
            || right.action.is_some()
            || right.words.len() < 2
            || right.words.contains(&"s")
        {
            return;
        }
        let det = |w: &str| matches!(w, "a" | "an" | "the" | "s" | "his" | "her" | "their" | "its");
        let prep = |w: &str| matches!(w, "of" | "for" | "on" | "in" | "at" | "to" | "from" | "with" | "by");
        if det(right.words[0]) || prep(right.words[0]) || prep(right.words[1]) {
            return;
        }
        let Some(pos) = self.words.iter().rposition(|w| det(w)) else {
            return;
        };
        if pos + 2 != self.words.len() {
            return;
        }
        let left_mod = self.words[pos + 1];
        if left_mod == right.words[0] || super::STOP.contains(&left_mod) || prep(left_mod) {
            return;
        }
        let shared_tail = &right.words[1..];
        let mut left_words = self.words.clone();
        left_words.extend_from_slice(shared_tail);
        self.terms.extend(terms(shared_tail.iter().copied()));
        if self.action.is_some() {
            let left_action = source::requested_action(&left_words);
            if let Some(la) = left_action {
                let (obj, head) = source::shared_object(&right.words);
                let mut ra = source::Action {
                    predicate: la.predicate.clone(),
                    raw_predicate: la.raw_predicate.clone(),
                    wording: la.wording.clone(),
                    actor: la.actor.clone(),
                    object: obj,
                    head,
                    elided_object: false,
                    date: DayProof::Stored,
                    arguments: roles::obliques(&right.words),
                    noun_predicate: false,
                    ordinal: roles::ordinal(&right.words),
                };
                ra.wording.extend(la.wording.iter().cloned());
                right.terms.extend(la.actor.iter().cloned());
                self.words = left_words;
                self.action = Some(la);
                right.action = Some(ra);
            }
            return;
        }
        let Some(pred_word) = header_predicate else {
            return;
        };
        let pred_stem = event_term(pred_word);
        let pred = source::action(&pred_stem).to_owned();
        let owner = self
            .words
            .iter()
            .position(|w| *w == "s")
            .map(|i| terms(self.words[..i].iter().copied()))
            .unwrap_or_default();
        let (l_obj, l_head) = source::shared_object(&left_words[pos + 1..]);
        let (r_obj, r_head) = source::shared_object(&right.words);
        let mut wording = BTreeSet::new();
        wording.insert(pred_stem);
        wording.insert(pred.clone());
        self.words = left_words;
        self.action = Some(source::Action {
            predicate: pred.clone(),
            raw_predicate: pred_word.to_owned(),
            wording: wording.clone(),
            actor: owner.clone(),
            object: l_obj,
            head: l_head,
            elided_object: false,
            date: DayProof::Stored,
            arguments: roles::obliques(&self.words),
            noun_predicate: false,
            ordinal: roles::ordinal(&self.words),
        });
        right.terms.extend(owner.iter().cloned());
        right.action = Some(source::Action {
            predicate: pred,
            raw_predicate: pred_word.to_owned(),
            wording,
            actor: owner,
            object: r_obj,
            head: r_head,
            elided_object: false,
            date: DayProof::Stored,
            arguments: roles::obliques(&right.words),
            noun_predicate: false,
            ordinal: roles::ordinal(&right.words),
        });
    }

    fn inherit_object(&mut self, other: &Self, shared_object: &[&str], scope: &[&str]) {
        let Some(action) = &mut self.action else {
            return;
        };
        let other_action = other.action.as_ref().filter(|a| a.head.is_some());
        let replaces =
            action.head.as_deref() == Some("replac") && self.words.windows(2).any(|p| matches!(p, ["its" | "the", "replacement"]));
        let elided = action.object.is_empty() && action.elided_object;
        if self.words.contains(&"ones") {
            if let Some(head) = other_action.and_then(|a| a.head.as_ref()) {
                action.object.insert(head.clone());
                action.head = Some(head.clone());
                self.terms.insert(head.clone());
            }
        } else if replaces {
            if let Some(head) = other_action.and_then(|a| a.head.as_ref()) {
                action.object.insert(head.clone());
                action.head = Some(head.clone());
                self.terms.insert(head.clone());
                if let Some(i) = other.words.iter().position(|w| matches!(*w, "off" | "from" | "on" | "in")) {
                    self.terms.extend(terms(other.words[i + 1..].iter().copied()));
                }
            }
        } else if elided {
            let (object, head) = if shared_object.is_empty() {
                if other.possessive_activity() && self.words.len() == 1 {
                    return;
                }
                if let Some(other_act) = other_action {
                    (other_act.object.clone(), other_act.head.clone())
                } else if !scope.is_empty() && self.words.iter().any(|w| matches!(*w, "it" | "them")) {
                    source::shared_object(scope)
                } else {
                    return;
                }
            } else {
                source::shared_object(shared_object)
            };
            self.terms.extend(object.iter().cloned());
            action.object = object;
            action.head = head;
        }
    }

    fn inherit_actor(&mut self, other: &Self, shared: &BTreeSet<String>) {
        let subject = self.words.strip_prefix(&["did"]).unwrap_or(&self.words);
        self.actor.extend(shared.iter().cloned());
        if subject
            .first()
            .is_some_and(|w| matches!(*w, "he" | "she" | "they" | "his" | "her" | "their"))
        {
            if let Some(other) = other.action.as_ref().filter(|action| !action.actor.is_empty()) {
                self.actor.extend(other.actor.iter().cloned());
            } else if let Some(i) = other.words.iter().position(|w| *w == "s") {
                self.actor.extend(terms(other.words[..i].iter().copied()));
            }
        }
        let Some(action) = &mut self.action else {
            return;
        };
        if action.actor.is_empty()
            && (subject
                .first()
                .is_some_and(|w| matches!(*w, "he" | "she" | "they" | "it") || action.wording.contains(&event_term(w)))
                || action.noun_predicate && !self.words.contains(&"s") && !self.words.contains(&"its") && other.words.contains(&"s"))
        {
            if let Some(other) = &other.action {
                action.actor.extend(other.actor.iter().cloned());
            }
        }
        action.actor.extend(self.actor.iter().cloned());
        self.actor.clone_from(&action.actor);
    }

    fn inherit_possessor(&mut self, other: &Self) {
        if !self.words.contains(&"its")
            || self.words.windows(2).any(|p| p == ["its", "replacement"])
            || !self
                .action
                .as_ref()
                .is_some_and(|action| !action.elided_object && action.head.is_some())
        {
            return;
        }
        let mut contexts = other.arguments.iter().filter(|arg| arg.context());
        if let Some(argument) = contexts.next().filter(|_| contexts.next().is_none()) {
            self.possessor.clone_from(&argument.terms);
        } else if let Some(other_action) = other
            .action
            .as_ref()
            .filter(|a| !a.object.is_empty() && a.head != self.action.as_ref().and_then(|s| s.head.clone()))
        {
            self.possessor.clone_from(&other_action.object);
        }
    }

    fn binds(&self, observed: &source::Action) -> bool {
        (self.actor.is_empty() || self.actor == observed.actor)
            && self.possessor.is_subset(&observed.object)
            && roles::ordinal(&self.words).is_none_or(|ordinal| observed.ordinal == Some(ordinal))
    }

    fn nominal_context(&self, action: &source::Action, observed: &source::Action) -> bool {
        !action.noun_predicate
            || self.arguments.iter().filter(|arg| arg.context()).all(|requested| {
                requested.names_object(observed.head.as_deref(), &observed.object)
                    || observed.arguments.iter().any(|found| requested.same_context(found))
            })
    }

    fn normalized(&self) -> BTreeSet<&str> {
        let mut terms: BTreeSet<_> = self.terms.iter().map(String::as_str).collect();
        if let Some(action) = &self.action {
            terms.retain(|term| !action.wording.contains(*term));
            terms.insert(&action.predicate);
        }
        terms
    }

    fn reverses_roles(&self, other: &Self) -> bool {
        matches!((&self.action, &other.action), (Some(a), Some(b))
            if !a.actor.is_empty()
                && !b.actor.is_empty()
                && a.actor != b.actor
                && a.head.is_some()
                && b.head.is_some()
                && a.actor == b.object
                && b.actor == a.object)
    }

    fn possessive_activity(&self) -> bool {
        self.words.contains(&"s") && self.words.last().is_some_and(|w| w.ends_with("ing"))
    }
}

fn contains(windows: &Windows, time: i64) -> bool {
    windows
        .as_ref()
        .is_none_or(|windows| windows.iter().any(|&(start, end)| start <= time && time < end))
}

fn disjoint(left: &Windows, right: &Windows) -> bool {
    matches!((left, right), (Some(left), Some(right)) if
        left.iter().all(|&(a, b)| right.iter().all(|&(c, d)| b <= c || d <= a)))
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Proof {
    Reference,
    Related,
    Exact,
    Ambiguous,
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
        clause: &Clause,
        scope: &BTreeSet<String>,
        bounded: bool,
        shared_topic: bool,
    ) {
        if !contains(&endpoint.windows, event.valid_from)
            || clause.assertion == Assertion::Reference && (bounded || endpoint.windows.is_some())
        {
            return;
        }
        let proof = endpoint.proof(clause, scope, bounded || endpoint.windows.is_some()).or_else(|| {
            endpoint
                .related(clause, scope, bounded || endpoint.windows.is_some(), shared_topic)
                .then_some(Proof::Related)
        });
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
            *current = if endpoint.action.is_some() && *current != Proof::Reference && proof != Proof::Reference {
                Proof::Ambiguous
            } else {
                (*current).max(proof)
            };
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
        (proof != Proof::Ambiguous
            && witnesses.next().is_none()
            && !self
                .denials
                .iter()
                .any(|&time| proof == Proof::Reference || elapsed_days(time, row.valid_from) == 0))
        .then_some((row, proof))
    }
}

impl Endpoint<'_> {
    /// Local predicate and argument agreement can support a pair of
    /// observations even when an object modifier moves across a preposition
    /// or an event is named with a deverbal noun. Never use this for dates.
    fn related(&self, clause: &Clause, scope: &BTreeSet<String>, bounded: bool, shared_topic: bool) -> bool {
        clause.actions.iter().any(|(observed, local)| {
            if !scope.is_subset(local) || bounded && observed.date == DayProof::Unverified && clause.assertion != Assertion::Denial {
                return false;
            }
            // A transfer can be reported by the recipient. The origin of
            // "got it back from ..." is the actor of the return. Require
            // the affected object and every qualifier in this clause. This
            // is corroboration only, never an independently certified date.
            if !self.binds(observed) {
                return self.action.as_ref().is_some_and(|action| {
                    action.predicate == "return"
                        && matches!(observed.predicate.as_str(), "get" | "got" | "receiv")
                        && observed.object.contains("back")
                        && !action.object.is_empty()
                        && action.object.is_subset(&observed.object)
                        && self.terms.is_subset(local)
                        && self.possessor.is_subset(&observed.object)
                        && roles::ordinal(&self.words).is_none_or(|ordinal| observed.ordinal == Some(ordinal))
                        && observed.arguments.iter().any(|arg| arg.origin_is(&self.actor))
                });
            }
            let Some(action) = &self.action else {
                // A nominal endpoint still needs a matching main verb
                // and an independent anchor, or a scoped occurrence.
                let named = self.terms.contains(&observed.predicate)
                    || (!observed.raw_predicate.is_empty()
                        && self.words.iter().any(|w| {
                            !super::STOP.contains(w)
                                && crate::read::recall::decision::lexicon::semantic::related(w, &observed.raw_predicate)
                        }))
                    || observed.predicate == "approv"
                        && observed.wording.contains("sign")
                        && self.words.windows(2).any(|p| p == ["sign", "off"]);
                let completed = observed.predicate == "finish" && observed.head.as_ref().is_some_and(|w| self.terms.contains(w));
                let state_change = matches!(observed.predicate.as_str(), "go" | "becom" | "turn")
                    && observed.head.as_ref().is_some_and(|w| self.terms.contains(w));
                let observed_record = matches!(observed.predicate.as_str(), "log" | "record" | "document")
                    && observed.head.as_ref().is_some_and(|w| self.terms.contains(w));
                let approved = observed.wording.contains("sign") && local.contains("off") && self.words.iter().any(|w| w.ends_with("ing"));
                let applied_object = observed.predicate == "appli"
                    && source::label_head(&self.words) == observed.head
                    && (shared_topic
                        || self
                            .arguments
                            .iter()
                            .filter(|arg| arg.target())
                            .any(|requested| observed.arguments.iter().any(|found| requested.same_context(found))));
                return (named || completed || state_change || observed_record || approved || applied_object)
                    && self.terms.is_subset(local)
                    && (self.terms.len() >= 2 || named && !observed.object.is_empty());
            };
            if action.same_predicate(observed) && !action.directions_match(observed) {
                return false;
            }
            // A possessive activity ("Lee’s pottery firing") puts the
            // object before the gerund. Do not treat it as part of the name.
            if self.words.last().is_some_and(|w| w.ends_with("ing")) && action.predicate == observed.predicate {
                if let Some(i) = self.words.iter().position(|w| *w == "s") {
                    let owner = terms(self.words[..i].iter().copied());
                    let object = terms(self.words[i + 1..self.words.len() - 1].iter().copied());
                    if !owner.is_empty() && owner == observed.actor && !object.is_empty() && object.is_subset(&observed.object) {
                        return true;
                    }
                }
            }
            // A transfer can be described from either end. Require the
            // source to name the releasing party and the object locally.
            if observed.predicate == "got" && local.contains("return") && self.terms.contains("return") {
                return self.terms.len() >= 3
                    && self.terms.is_subset(local)
                    && (action.actor.is_subset(&observed.actor) || action.object.is_subset(&observed.object));
            }
            if !action.actor.is_empty() && action.actor != observed.actor {
                return false;
            }
            if !action.actor.is_empty()
                && action.object.is_empty()
                && self.words.len() == 1
                && action.predicate == observed.predicate
                && !observed.object.is_empty()
            {
                return true;
            }
            let complementary = action.predicate == "instal"
                && matches!(
                    observed.predicate.as_str(),
                    "attach" | "bolt" | "screw" | "affix" | "fasten" | "secur"
                );
            let same_object = action.head.is_some() && action.head == observed.head;
            let agrees = self.terms.iter().all(|w| local.contains(w) || action.wording.contains(w));
            if same_object
                && action.elided_object
                && self.words.iter().any(|w| matches!(*w, "it" | "them"))
                && action.predicate == observed.predicate
                && observed.object.is_subset(&action.object)
                && self.terms.iter().all(|w| local.contains(w) || action.object.contains(w))
            {
                return true;
            }
            if same_object && agrees && (complementary || action.same_predicate(observed)) && self.nominal_context(action, observed) {
                return true;
            }
            if action.same_predicate(observed)
                && agrees
                && observed
                    .arguments
                    .iter()
                    .any(|arg| arg.alternative_object(&observed.predicate) && arg.matches_head(action.head.as_deref(), &action.object))
            {
                return true;
            }
            // An action may be attested by a signed approval or an
            // activity log. Its performance date remains unverified.
            if observed.wording.contains("sign") && local.contains("off") && self.terms.is_subset(local) {
                return self.terms.len() >= 2 && action.head.is_some();
            }
            if matches!(observed.predicate.as_str(), "log" | "record" | "document" | "report")
                && matches!(action.predicate.as_str(), "appli" | "finish" | "perform" | "conduct")
            {
                return action.object.len() >= 2 && action.object.is_subset(&observed.object) && agrees;
            }
            false
        })
    }

    fn proof(&self, clause: &Clause, scope: &BTreeSet<String>, bounded: bool) -> Option<Proof> {
        let certify = |date, literal| match date {
            DayProof::Explicit => Some(Proof::Exact),
            DayProof::Stored if literal => Some(Proof::Exact),
            DayProof::Stored => Some(Proof::Related),
            DayProof::Unverified if bounded && clause.assertion != Assertion::Denial => None,
            DayProof::Unverified => Some(Proof::Related),
        };
        if clause.completed.len() >= 2
            && (self.actor.is_empty() || self.completed_at_owner(clause))
            && self
                .words
                .windows(clause.completed.len())
                .any(|p| p.iter().map(|w| event_term(w)).eq(clause.completed.iter().cloned()))
            && terms(self.words.iter().copied()).is_subset(&clause.literal)
        {
            return certify(clause.date, true);
        }
        if let Some(action) = &self.action {
            let possessive_activity = self.possessive_activity();
            if self.words.last().is_some_and(|w| w.ends_with("ing"))
                && self.words.iter().position(|w| *w == "s").is_some_and(|i| self.words.len() >= i + 3)
                && action.object.is_empty()
            {
                return None;
            }
            if action.elided_object && action.object.is_empty() && self.words.iter().any(|w| matches!(*w, "it" | "its" | "them")) {
                return None;
            }
            return clause
                .actions
                .iter()
                .filter_map(|(observed, local)| {
                    if !scope.is_subset(local) || !self.binds(observed) {
                        return None;
                    }
                    // A completed activity can be named by a compound
                    // noun. Only the explicit completion of that activity
                    // on its own date warrants certifying the endpoint.
                    if action.predicate == "finish"
                        && local.contains("finish")
                        && action
                            .head
                            .as_ref()
                            .and_then(|w| w.strip_suffix("work"))
                            .is_some_and(|base| !base.is_empty() && fts::stem(base) == observed.predicate)
                        && self.terms.iter().all(|w| Some(w) == action.head.as_ref() || local.contains(w))
                    {
                        return certify(observed.date, false).map(|proof| {
                            if observed.wording.contains("finish") {
                                proof
                            } else {
                                Proof::Related
                            }
                        });
                    }
                    if !action.matches(observed) || !self.nominal_context(action, observed) {
                        return None;
                    }
                    self.terms
                        .iter()
                        .all(|term| local.contains(term) || action.wording.contains(term))
                        .then(|| certify(observed.date, !possessive_activity && self.terms.is_subset(local)))
                        .flatten()
                })
                .reduce(|_, _| Proof::Ambiguous);
        }
        let head = source::label_head(&self.words)?;
        clause
            .actions
            .iter()
            .filter(|(action, local)| {
                action.asserts_label(&head) && self.binds(action) && scope.is_subset(local) && self.terms.is_subset(local)
            })
            .filter_map(|(action, _)| certify(action.date, true))
            .max()
    }

    fn completed_at_owner(&self, clause: &Clause) -> bool {
        let bound = match self.words.iter().position(|w| *w == "s") {
            Some(i) => terms(self.words[..i].iter().copied()) == self.actor,
            // A coordinated activity may inherit its actor. Permit this
            // only when the entire phrase names the reported completion.
            None => self.words.iter().map(|w| event_term(w)).eq(clause.completed.iter().cloned()),
        };
        bound
            && !self.actor.is_empty()
            && clause
                .actions
                .iter()
                .any(|(a, _)| a.arguments.iter().any(|arg| arg.context() && arg.terms == self.actor))
    }
}
