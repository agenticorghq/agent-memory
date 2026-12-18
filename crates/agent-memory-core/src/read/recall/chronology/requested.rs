//! Query-endpoint action parsing, nominalization, and pair coordination helpers.

use super::{
    event_term,
    occurrence::{past_form, DayProof},
    pair::Endpoint,
    roles::{self, Action},
    source::{action, action_terms, actor_prefix, boundary, direct_action, head, phrase, shared_object},
    terms, BTreeSet,
};

fn nominal(w: &str, has_occurrence_syntax: bool) -> Option<String> {
    let stem = event_term(w);
    let predicate = match w {
        "delivery" => "deliv",
        "assembly" => "assembl",
        "removal" => "remov",
        "installation" => "instal",
        "submission" => "submit",
        "inspection" => "inspect",
        "measurement" => "measur",
        "approval" => "approv",
        "acceptance" => "accept",
        "publication" => "publish",
        "digitization" => "digit",
        "distribution" => "distribut",
        "confirmation" => "confirm",
        "completion" => "finish",
        "release" => "return",
        "signature" if has_occurrence_syntax => "sign",
        "transfer" => "transfer",
        "calibration" => "calibr",
        "repair" | "dispatch" | "purchase" | "launch" => action(&stem),
        w if w.len() > 4 && w.ends_with("ing") && !roles::non_gerund_ing(w) => action(&stem),
        w if has_occurrence_syntax => return roles::deverbal_base(w),
        _ => return None,
    };
    Some(predicate.into())
}

pub(super) fn nominal_action(words: &[&str], i: usize, completion: Option<usize>) -> Option<Action> {
    let predicate = nominal(words[i], completion.is_some() || matches!(words.get(i + 1), Some(&("of" | "on"))))?;
    let prefix = &words[completion.map_or(0, |i| i + 1)..i];
    let possessive = prefix.iter().rposition(|w| *w == "s");
    // A bare "<Person> <verb>-ing for <object>" is a participial clause, not a noun predicate.
    if completion.is_none()
        && words[i].ends_with("ing")
        && words.get(i + 1).is_some()
        && possessive.is_none()
        && !matches!(prefix.first(), Some(&("a" | "an" | "the")))
        && words.get(i + 1) != Some(&"of")
    {
        return None;
    }
    let inanimate_poss = possessive.is_some_and(|j| matches!(prefix.first(), Some(&("the" | "a" | "an"))) && j >= 2);
    let object_slice: Vec<&str> = match &words[i + 1..] {
        ["of", rest @ ..] => phrase(rest).to_vec(),
        ["on", rest @ ..] if words[i] == "signature" => phrase(rest).to_vec(),
        [] => {
            if inanimate_poss {
                let j = possessive.unwrap();
                prefix[..j].iter().chain(&prefix[j + 1..]).copied().collect()
            } else {
                prefix[possessive.map_or(0, |j| j + 1)..].to_vec()
            }
        }
        [next, ..] if boundary(next) || matches!(*next, "was" | "were") => {
            if inanimate_poss {
                let j = possessive.unwrap();
                prefix[..j].iter().chain(&prefix[j + 1..]).copied().collect()
            } else {
                prefix[possessive.map_or(0, |j| j + 1)..].to_vec()
            }
        }
        _ => return None,
    };
    let object = object_slice.as_slice();
    let by = words[i + 1..].iter().position(|w| *w == "by").map_or(words.len(), |j| i + 2 + j);
    let actor = if let Some(j) = completion {
        actor_prefix(&words[..j])
    } else if let Some(j) = possessive.filter(|_| !inanimate_poss) {
        actor_prefix(&prefix[..j])
    } else {
        action_terms(phrase(&words[by..]))
    };
    let obj_head = if inanimate_poss {
        possessive.and_then(|j| head(&prefix[..j])).or_else(|| head(object))
    } else {
        head(object)
    };
    Some(Action {
        predicate,
        raw_predicate: words[i].to_owned(),
        wording: terms(std::iter::once(words[i])),
        actor,
        object: action_terms(object),
        head: obj_head,
        elided_object: words.contains(&"its"),
        date: DayProof::Stored,
        arguments: roles::obliques(&words[i + 1..]),
        noun_predicate: true,
        ordinal: roles::ordinal(object),
    })
}

pub(super) fn completion(w: &str) -> bool {
    matches!(
        w,
        "finish" | "finished" | "complete" | "completed" | "completing" | "perform" | "performed" | "conduct" | "conducted"
    )
}

pub(super) fn known_verb(stem: &str) -> bool {
    action(stem) != stem || roles::known_verb_stem(stem)
}

pub(super) fn nominal_subject(words: &[&str]) -> Option<Action> {
    words
        .iter()
        .take_while(|w| !boundary(w))
        .enumerate()
        .find_map(|(i, _)| nominal_action(words, i, None))
        .filter(|action| action.head.is_some())
}

pub(super) fn requested_action(words: &[&str]) -> Option<Action> {
    let auxiliary = words.first() == Some(&"did");
    let full = words.strip_prefix(&["did"]).unwrap_or(words);
    // Coordinated VP sharing an object ("did X rewire and clear the fan", "spinning and bottling the harvest").
    if let Some(and_pos) = full.iter().position(|w| *w == "and").filter(|&p| p >= 1 && p + 2 < full.len()) {
        let v1 = full[and_pos - 1];
        let v2 = full[and_pos + 1];
        let v2_next = full[and_pos + 2];
        let both_ing = v1.len() > 4 && v1.ends_with("ing") && v2.len() > 4 && v2.ends_with("ing");
        let both_bare = auxiliary
            && !super::STOP.contains(&v1)
            && !super::STOP.contains(&v2)
            && matches!(v2_next, "the" | "a" | "an" | "his" | "her" | "its" | "their");
        if both_ing || both_bare {
            let mut action = direct_action(full, and_pos + 1);
            action.actor = actor_prefix(&full[..and_pos - 1]);
            action.wording.insert(event_term(v1));
            return Some(action);
        }
    }
    let end = full
        .iter()
        .position(|w| matches!(*w, "and" | "or" | "but" | "while"))
        .unwrap_or(full.len());
    let words = &full[..end];
    // A possessive followed by a gerund can name an activity, not an
    // actor with an unusually long name. Resolve the object separately.
    if let Some(i) = words.iter().position(|w| *w == "s") {
        if words.len() >= i + 3
            && words.last().is_some_and(|w| w.ends_with("ing") && !roles::non_gerund_ing(w))
            && !words[i + 1..words.len() - 1].iter().any(boundary)
        {
            let mut action = direct_action(words, words.len() - 1);
            action.actor = actor_prefix(&words[..i]);
            let (object, head) = shared_object(&words[i + 1..words.len() - 1]);
            action.object = object;
            action.head = head;
            action.elided_object = false;
            return Some(action);
        }
    }
    for (i, &word) in words.iter().enumerate() {
        if matches!(&words[i..], ["opening" | "closing", "ceremony", ..]) {
            return None;
        }
        if let Some(action) = nominal_action(words, i, None).filter(|action| !action.object.is_empty() || words.contains(&"its")) {
            return Some(action);
        }
        let determiner = |w| matches!(w, "a" | "an" | "the" | "its" | "s");
        let next_is_verb = words.get(i + 1).is_some_and(|w| {
            (w.len() > 4 && w.ends_with("ing") && !roles::non_gerund_ing(w)) || past_form(w) || known_verb(&event_term(w))
        });
        let gerund =
            word.ends_with("ing") && word.len() > 4 && !roles::non_gerund_ing(word) && words.get(i + 1) != Some(&"s") && !next_is_verb;
        let activity = gerund && (words.get(i + 1) == Some(&"of") || i + 1 == words.len());
        let attributive = i > 0 && determiner(words[i - 1]) && !activity;
        let bare_after_actor = auxiliary
            && i >= 1
            && !super::STOP.contains(&word)
            && !matches!(word, "happen" | "occur")
            && !words[..i].iter().any(|w| boundary(w) || *w == "do" || determiner(w));
        let verbal = gerund
            || completion(word) && words.get(i + 1).is_some_and(|w| w.ends_with("ing"))
            || past_form(word)
            || (known_verb(&event_term(word)) || (auxiliary || i == 0) && !super::STOP.contains(&word))
                && words.get(i + 1).is_some_and(|w| {
                    determiner(w)
                        || matches!(*w, "it" | "them")
                        || (bare_after_actor || auxiliary && known_verb(&event_term(word))) && boundary(w)
                })
            || bare_after_actor && i + 1 == words.len();
        if !attributive && verbal {
            if completion(word) || matches!(word, "finishing") {
                if let Some(next) = words.get(i + 1).filter(|w| w.ends_with("ing")) {
                    if next.len() > 4 {
                        let mut action = direct_action(words, i + 1);
                        action.actor = actor_prefix(&words[..i]);
                        action.wording.insert(event_term(word));
                        return Some(action);
                    }
                }
                if let Some(mut action) = words
                    .iter()
                    .enumerate()
                    .skip(i + 1)
                    .take_while(|(_, w)| !boundary(w))
                    .find_map(|(j, _)| nominal_action(words, j, Some(i)))
                {
                    action.wording.insert(event_term(word));
                    return Some(action);
                }
            }
            return Some(direct_action(words, i));
        }
    }
    None
}

impl<'q> Endpoint<'q> {
    // In "the club opening and closing the hall", "club" is the
    // subject of both verbs; in "did Nadia pin and stitch the hem",
    // "Nadia" is the subject of both bare infinitives.
    pub(super) fn coordinate_subject(&mut self, next: &Self) {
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
                let verb = direct_action(&self.words, subject.len());
                if verb.actor == left.object && verb.same_predicate(left) && verb.elided_object {
                    self.action = Some(verb);
                }
            }
            None if !first.ends_with("ing") && !second.ends_with("ing") && !super::STOP.contains(&first) => {
                let verb = direct_action(&self.words, subject.len());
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
    pub(super) fn coordinate_modifiers(&mut self, right: &mut Self, header_predicate: Option<&'q str>) {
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
            let left_action = requested_action(&left_words);
            if let Some(la) = left_action {
                let (obj, head) = shared_object(&right.words);
                let mut ra = Action {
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
        let pred = action(&pred_stem).to_owned();
        let owner = self
            .words
            .iter()
            .position(|w| *w == "s")
            .map(|i| terms(self.words[..i].iter().copied()))
            .unwrap_or_default();
        let (l_obj, l_head) = shared_object(&left_words[pos + 1..]);
        let (r_obj, r_head) = shared_object(&right.words);
        let mut wording = BTreeSet::new();
        wording.insert(pred_stem);
        wording.insert(pred.clone());
        self.words = left_words;
        self.action = Some(Action {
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
        right.action = Some(Action {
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

    pub(super) fn inherit_object(&mut self, other: &Self, shared_object_words: &[&str], scope: &[&str], prefer_scope: bool) {
        let Some(action) = &mut self.action else {
            return;
        };
        let scope_obj = || -> (BTreeSet<String>, Option<String>) {
            let mut s = scope;
            if let Some(p) = s.windows(3).position(|w| matches!(w, ["s", "work", "on" | "for" | "in"])) {
                s = &s[p + 3..];
            } else if matches!(s.first(), Some(&("for" | "on" | "in" | "at" | "during"))) {
                s = &s[1..];
            }
            shared_object(s)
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
            let has_pronoun = self.words.iter().any(|w| matches!(*w, "it" | "them"));
            let (object, head) = if shared_object_words.is_empty() {
                if other.possessive_activity() && self.words.len() == 1 {
                    return;
                }
                let from_scope = (!scope.is_empty() && has_pronoun).then(scope_obj).filter(|(_, h)| h.is_some());
                let from_possessor_obj = (has_pronoun && !self.arguments.is_empty())
                    .then(|| {
                        let s_pos = other.words.iter().rposition(|w| *w == "s")?;
                        let det_pos = other.words[..s_pos].iter().rposition(|w| matches!(*w, "the" | "a" | "an"))?;
                        (s_pos > det_pos + 1).then(|| shared_object(&other.words[det_pos..s_pos]))
                    })
                    .flatten()
                    .filter(|(_, h)| h.is_some());
                if prefer_scope {
                    if let Some(found) = from_scope {
                        found
                    } else if let Some(other_act) = other_action {
                        (other_act.object.clone(), other_act.head.clone())
                    } else {
                        return;
                    }
                } else if let Some(found) = from_possessor_obj {
                    found
                } else if let Some(other_act) = other_action {
                    (other_act.object.clone(), other_act.head.clone())
                } else if let Some(arg) = has_pronoun
                    .then(|| {
                        other
                            .arguments
                            .iter()
                            .find(|a| matches!(a.relation.as_str(), "for" | "of" | "on" | "in") && a.head.is_some())
                    })
                    .flatten()
                {
                    (arg.terms.clone(), arg.head.clone())
                } else if let Some(found) = from_scope {
                    found
                } else {
                    return;
                }
            } else {
                shared_object(shared_object_words)
            };
            self.terms.extend(object.iter().cloned());
            action.object = object;
            action.head = head;
        }
    }
}
