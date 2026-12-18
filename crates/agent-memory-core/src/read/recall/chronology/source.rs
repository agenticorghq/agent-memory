//! Local occurrence assertions within one authorized event observation.

use super::{
    calendar_word, event_term, fts, is_calendar_start,
    occurrence::{self, affirmed_reference, assertion, past_form, past_occurrence, DayProof},
    roles::{self, Argument},
    temporal, terms, BTreeSet, Memory,
};

pub(super) use roles::Action;

pub(super) fn source_clauses(event: &Memory) -> Vec<Clause> {
    let mut clauses = Vec::new();
    let sentences: Vec<_> = event
        .text
        .match_indices(['.', ';', '!', '?'])
        .filter(|(i, punctuation)| *punctuation != "." || event.text[i + 1..].starts_with(char::is_whitespace) || i + 1 == event.text.len())
        .map(|(i, _)| i + 1)
        .chain(std::iter::once(event.text.len()))
        .scan(0, |start, end| {
            let sentence = event.text[*start..end].trim();
            *start = end;
            Some(sentence)
        })
        .filter(|sentence| !sentence.is_empty())
        .collect();
    for text in &sentences {
        if text.ends_with('?') {
            continue;
        }
        let tokens = fts::unicode61(text);
        let words: Vec<_> = tokens.iter().map(|t| t.text.as_str()).collect();
        let comma = tokens.windows(2).position(|w| {
            let gap = &text[w[0].end..w[1].start];
            (gap.contains(',') || gap.ends_with(char::is_whitespace) && gap.contains(':')) && temporal::year_number(&w[1].text).is_none()
        });
        let (main, prior, when_dated) = if matches!(
            words.first(),
            Some(&("after" | "before" | "when" | "once" | "because" | "although"))
        ) {
            let Some(i) = comma else {
                continue;
            };
            (&words[i + 1..], (words[0] == "after").then_some(&words[1..i + 1]), None)
        } else {
            let boundary = words.windows(2).enumerate().skip(2).find(|(_, pair)| {
                matches!(pair[0], "after" | "before" | "when" | "once" | "because" | "although") && !is_calendar_start(pair[1])
            });
            match boundary {
                Some((i, ["after", _])) => (&words[..i], Some(&words[i + 1..]), None),
                Some((i, ["when", _])) => (&words[..i], None, Some(&words[i + 1..])),
                Some((i, _)) => (&words[..i], None, None),
                None => (&words[..], None, None),
            }
        };
        let Some(main_assertion) = assertion(main) else {
            continue;
        };
        let proof = |local: &[&str]| {
            let Some(first) = local.first() else {
                return DayProof::Unverified;
            };
            let Some(start) = words.iter().position(|w| std::ptr::eq(w, first)) else {
                return DayProof::Unverified;
            };
            let local = &tokens[start..start + local.len()];
            occurrence::day_proof(event, text, local)
        };
        let frame = comma
            .filter(|i| {
                *i + 1 < main.len()
                    && (matches!(
                        main.first(),
                        Some(&("on" | "at" | "in" | "for" | "during" | "according" | "as" | "yesterday" | "today" | "last" | "this"))
                    ) || occurrence::date_frame(&main[..=*i]) && proof(&main[..=*i]) != DayProof::Stored)
            })
            .filter(|_| main.as_ptr() == words.as_ptr());
        let heading = (main.len() == words.len())
            .then(|| occurrence::heading(text, &tokens, &words))
            .flatten()
            .map(|(start, end, body)| (proof(&words[start..end]), start, body))
            .filter(|(date, _, _)| *date != DayProof::Stored);
        let body = heading.map_or_else(|| frame.map_or(main, |i| &main[i + 1..]), |(_, _, i)| &main[i..]);
        let body = occurrence::main_assertion(text, &tokens, &words, body);
        let alternative_dates = if let Some(i) = body.iter().position(|w| *w == "or") {
            if !body[i + 1..].first().is_some_and(|w| is_calendar_start(w)) {
                continue;
            }
            true
        } else {
            false
        };
        let as_of_frame = frame.is_some_and(|i| main.starts_with(&["as", "of"]) && occurrence::date_frame(&main[..=i]));
        let report_frame = frame.is_some_and(|_| !as_of_frame && matches!(main.first(), Some(&("according" | "as"))));
        let frame_date = heading.map(|(date, _, _)| date).unwrap_or_else(|| {
            frame.filter(|_| !report_frame).map_or(DayProof::Stored, |i| {
                let prefix = &main[..=i];
                match proof(prefix) {
                    DayProof::Explicit if !occurrence::date_frame(prefix) => DayProof::Unverified,
                    date => date,
                }
            })
        });
        let local_body_proof = proof(body);
        let detached_date = (body.len() != words.len() || occurrence::indirect(body)) && proof(&words) != DayProof::Stored
            || sentences.len() > 1 && local_body_proof == DayProof::Stored && frame_date == DayProof::Stored;
        // A shared-subject coordinated VP or gerund ("X rewired A and cleared B on {date}",
        // "X finished spinning and bottling A on {date}") shares its single explicit date when
        // there is no temporal/contrast shift and no new subject after "and".
        let shared_vp_coord = !body.iter().any(|w| matches!(*w, "but" | "while" | "then" | "later" | "subsequently" | "earlier"))
            && body.iter().enumerate().all(|(idx, &w)| {
                w != "and"
                    || body.get(idx + 1).is_some_and(|next| {
                        past_form(next) || next.ends_with("ing") || matches!(*next, "had" | "has" | "was" | "were" | "re")
                    })
            });
        let coordinated_date = body.iter().any(|w| matches!(*w, "and" | "but" | "while" | "then"))
            && local_body_proof != DayProof::Stored
            && !(local_body_proof == DayProof::Explicit && shared_vp_coord);
        // An exact date heading or explicit date frame ("On {date}, ..." / "As of {date}, ...")
        // scopes simple coordinated VPs when there is no local date shift or sequential contrast.
        let coordinated_frame = (heading.is_some() || frame_date == DayProof::Explicit)
            && local_body_proof == DayProof::Stored
            && !occurrence::indirect(body)
            && shared_vp_coord;
        let date = |local: &[&str]| {
            if alternative_dates {
                return DayProof::Unverified;
            }
            let local_date = proof(local);
            match (local_date, frame_date) {
                (DayProof::Stored, DayProof::Explicit) if local.as_ptr() == body.as_ptr() || coordinated_frame => DayProof::Explicit,
                (DayProof::Explicit, DayProof::Unverified) => DayProof::Unverified,
                (DayProof::Stored, DayProof::Stored) if local_body_proof == DayProof::Explicit && shared_vp_coord && !detached_date => {
                    DayProof::Explicit
                }
                (DayProof::Stored, _) if detached_date || coordinated_date || frame_date != DayProof::Stored => DayProof::Unverified,
                _ => local_date,
            }
        };
        let reported = body.windows(2).position(|w| {
            matches!(
                w,
                [
                    "said"
                        | "says"
                        | "recorded"
                        | "records"
                        | "reported"
                        | "reports"
                        | "noted"
                        | "notes"
                        | "documented"
                        | "logged"
                        | "wrote"
                        | "writes"
                        | "stated"
                        | "states"
                        | "mentioned"
                        | "mentions"
                        | "announced"
                        | "confirmed"
                        | "claimed"
                        | "read"
                        | "heard",
                    "that"
                ]
            )
        });
        let mut current = if let Some(i) = reported {
            if denied(&body[..i + 2]) {
                continue;
            }
            let reported = &body[i + 2..];
            let Some(assertion) = assertion(reported) else {
                continue;
            };
            source_clause(
                reported,
                if assertion == Assertion::Event && proof(reported) != DayProof::Explicit {
                    Assertion::Reference
                } else {
                    assertion
                },
                &|local| match proof(local) {
                    DayProof::Explicit => DayProof::Explicit,
                    _ => DayProof::Unverified,
                },
            )
        } else {
            source_clause(
                body,
                if report_frame && main_assertion == Assertion::Event && proof(body) != DayProof::Explicit {
                    Assertion::Reference
                } else {
                    main_assertion
                },
                &|local| {
                    if report_frame {
                        match proof(local) {
                            DayProof::Explicit => DayProof::Explicit,
                            _ => DayProof::Unverified,
                        }
                    } else {
                        date(local)
                    }
                },
            )
        };
        if let Some((_, scope_end, _)) = heading.filter(|(_, scope_end, _)| *scope_end > 0) {
            let scope = terms(words[..scope_end].iter().copied());
            current.literal.extend(scope.iter().cloned());
            for (_, local) in &mut current.actions {
                local.extend(scope.iter().cloned());
            }
        } else if let Some(i) = frame {
            let scope = terms(main[..=i].iter().copied());
            current.literal.extend(scope.iter().cloned());
            current.location = roles::leading_location(&main[..=i]);
            for (_, local) in &mut current.actions {
                local.extend(scope.iter().cloned());
            }
        }
        if let Some(prior) = prior.filter(|prior| main_assertion == Assertion::Event && past_occurrence(main) && affirmed_reference(prior))
        {
            // “After repairing the radio, ...” can attest to the repair,
            // but the later observation's date cannot anchor that repair.
            let mut reference = source_clause(prior, Assertion::Reference, &|_| DayProof::Unverified);
            if let [(main, _)] = current.actions.as_slice() {
                for (action, local) in &mut reference.actions {
                    if action.actor.is_empty() {
                        action.actor.clone_from(&main.actor);
                        local.extend(main.actor.iter().cloned());
                    }
                }
            }
            clauses.push(reference);
        }
        if let Some(when_part) = when_dated {
            if assertion(when_part) == Some(Assertion::Event) && proof(when_part) == DayProof::Explicit {
                let mut wc = source_clause(when_part, Assertion::Event, &|_| DayProof::Explicit);
                wc.literal.extend(terms(main.iter().copied()));
                for (_, local) in &mut wc.actions {
                    local.extend(terms(main.iter().copied()));
                }
                clauses.push(wc);
            }
        }
        clauses.push(current);
    }
    super::align::inherit_companion_date(event, &sentences, &mut clauses);
    clauses
}

pub(super) struct Clause {
    pub literal: BTreeSet<String>,
    pub actions: Vec<(Action, BTreeSet<String>)>,
    pub assertion: Assertion,
    pub date: DayProof,
    pub location: Option<Argument>,
    /// Ordered subject of an explicit passive completion. A gerund
    /// inside this phrase can name the activity, not another actor.
    pub completed: Vec<String>,
}

pub(super) use occurrence::{denied, Assertion};

/// Equivalent event predicates. The source date is checked separately.
pub(super) fn action(stem: &str) -> &str {
    match stem {
        "dispatch" | "send" => "send",
        "examin" | "inspect" => "inspect",
        "fix" | "mend" | "repair" => "repair",
        "submiss" | "submit" => "submit",
        "assembli" | "assembl" => "assembl",
        "attach" | "fasten" => "attach",
        "detach" | "remov" => "remov",
        "fit" | "instal" | "mount" | "hang" | "lai" => "instal",
        _ => stem,
    }
}

fn premise_form(words: &[&str], i: usize, assertion: Assertion) -> bool {
    let word = words[i];
    let preceding = &words[..i];
    let determiner = preceding.iter().rev().find(|w| !w.ends_with("ly"));
    !matches!(
        determiner,
        Some(&("a" | "an" | "the" | "this" | "that" | "their" | "his" | "her" | "my" | "our" | "your"))
    ) && (past_form(word)
        || assertion == Assertion::Denial && preceding.iter().any(|w| matches!(*w, "not" | "never" | "t"))
        || assertion == Assertion::Reference && word.ends_with("ing"))
}

fn boundary(w: &&str) -> bool {
    matches!(
        *w,
        "and"
            | "or"
            | "but"
            | "about"
            | "at"
            | "beside"
            | "behind"
            | "by"
            | "during"
            | "for"
            | "from"
            | "in"
            | "into"
            | "of"
            | "off"
            | "on"
            | "onto"
            | "per"
            | "to"
            | "with"
            | "using"
            | "over"
            | "under"
            | "near"
            | "inside"
            | "outside"
            | "yesterday"
            | "today"
            | "tomorrow"
            | "again"
    )
}

fn phrase<'a, 'q>(words: &'a [&'q str]) -> &'a [&'q str] {
    let relative = words.windows(3).position(|w| {
        (temporal::number(w[0]).is_some() || w[0] == "the")
            && temporal::unit_of(w[1]).is_some()
            && matches!(w[2], "ago" | "before" | "after")
    });
    let end = relative
        .into_iter()
        .chain(words.iter().position(boundary))
        .min()
        .unwrap_or(words.len());
    &words[..end]
}

fn action_terms(words: &[&str]) -> BTreeSet<String> {
    terms(words.iter().copied().filter(|w| !w.ends_with("ly") && !roles::possessive(w)))
}

fn head(words: &[&str]) -> Option<String> {
    words.iter().rev().find_map(|w| action_terms(&[*w]).into_iter().next())
}

pub(super) fn label_head(words: &[&str]) -> Option<String> {
    let words = words.strip_prefix(&["there", "was"]).unwrap_or(words);
    head(phrase(words))
}

pub(super) fn shared_object(words: &[&str]) -> (BTreeSet<String>, Option<String>) {
    let words = phrase(words);
    (action_terms(words), head(words))
}

fn particle(words: &[&str], i: usize, stem: &str) -> Option<usize> {
    let tail = &words[i + 1..];
    let first = tail.iter().position(|w| !matches!(*w, "it" | "them"))?;
    let position = |name| tail.iter().take_while(|w| !boundary(w) || **w == name).position(|w| *w == name);
    match stem {
        "take" => position("down").or_else(|| position("off")),
        "put" | "wrap" => (tail[first] == "up").then_some(first),
        "close" => (tail[first] == "out").then_some(first),
        _ => None,
    }
    .map(|offset| i + 1 + offset)
}

fn predicate(stem: &str, particle: Option<usize>) -> &str {
    match (stem, particle) {
        ("take", Some(_)) => "remov",
        ("wrap" | "close", Some(_)) => "finish",
        ("put", Some(_)) => "put_up",
        ("sign", Some(_)) => "approv",
        _ => action(stem),
    }
}

fn passive(words: &[&str], i: usize) -> Option<usize> {
    let before = words[..i].iter().rposition(|w| !w.ends_with("ly"))?;
    matches!(words[before], "was" | "were" | "been" | "be").then_some(before)
}

fn actor_prefix(words: &[&str]) -> BTreeSet<String> {
    let mut start = 0;
    if matches!(words, ["on" | "in" | "during", time, ..] if is_calendar_start(time)) {
        start = 1;
    }
    if start == 1 || matches!(words.first(), Some(&("today" | "yesterday" | "last" | "this"))) {
        while start < words.len() && (calendar_word(words, start) || matches!(words[start], "last" | "this" | "of")) {
            start += 1;
        }
    }
    let words = &words[start..];
    let end = words
        .windows(2)
        .position(|pair| {
            matches!(
                pair,
                ["had" | "has" | "did" | "was" | "were", _] | [_, "not" | "never"] | ["hadn" | "didn" | "hasn" | "haven", "t"]
            )
        })
        .unwrap_or(words.len());
    let subject = &words[..end];
    let subject = subject.strip_suffix(&["s", "work"]).unwrap_or(subject);
    action_terms(subject)
}

pub(super) fn direct_action(words: &[&str], i: usize) -> Action {
    let stem = event_term(words[i]);
    let approval = stem == "sign" && words[i + 1..].starts_with(&["off", "on"]);
    let particle = if approval { Some(i + 1) } else { particle(words, i, &stem) };
    let through = matches!(&words[i..], ["made" | "make", "it", "through", ..]);
    let object_start = i + 1 + usize::from(particle == Some(i + 1)) + 2 * usize::from(through);
    let object_end = particle.filter(|p| *p >= object_start).unwrap_or(words.len());
    let following = &words[object_start..object_end];
    let following = if approval {
        &following[1..]
    } else {
        following.strip_prefix(&["of"]).unwrap_or(following)
    };
    let (actor, object) = if let Some(auxiliary) = passive(words, i) {
        let by = words[i + 1..].iter().position(|w| *w == "by").map_or(words.len(), |p| i + 2 + p);
        (actor_prefix(phrase(&words[by..])), &words[..auxiliary])
    } else {
        let object = phrase(following);
        // A trailing emphatic pronoun refers to the actor. Preserve a
        // reflexive that is itself the object ("she prepared herself").
        let object = match object {
            [noun @ .., "herself" | "himself" | "itself" | "themselves" | "myself" | "ourselves" | "yourself" | "yourselves"]
                if head(noun).is_some() =>
            {
                noun
            }
            _ => object,
        };
        (actor_prefix(&words[..i]), object)
    };
    let pred = if through { "finish" } else { predicate(&stem, particle) };
    let raw_predicate = if through || particle.is_some() {
        String::new()
    } else {
        words[i].to_owned()
    };
    Action {
        predicate: pred.into(),
        raw_predicate,
        wording: terms(std::iter::once(words[i]).chain(particle.map(|p| words[p]))),
        actor,
        object: action_terms(object),
        head: head(object),
        elided_object: passive(words, i).is_none() && matches!(following, [] | ["it" | "them" | "ones", ..]),
        date: DayProof::Stored,
        arguments: roles::obliques(if approval { &words[i + 2..] } else { &words[object_start..] }),
        noun_predicate: false,
        ordinal: roles::ordinal(object),
    }
}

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
        "repair" | "dispatch" | "purchase" | "launch" => action(&stem),
        w if w.len() > 4 && w.ends_with("ing") && !roles::non_gerund_ing(w) => action(&stem),
        w if has_occurrence_syntax => return roles::deverbal_base(w),
        _ => return None,
    };
    Some(predicate.into())
}

fn nominal_action(words: &[&str], i: usize, completion: Option<usize>) -> Option<Action> {
    let predicate = nominal(words[i], completion.is_some() || words.get(i + 1) == Some(&"of"))?;
    let prefix = &words[completion.map_or(0, |i| i + 1)..i];
    let possessive = prefix.iter().rposition(|w| *w == "s");
    let object = match &words[i + 1..] {
        ["of", rest @ ..] => phrase(rest),
        [] => &prefix[possessive.map_or(0, |j| j + 1)..],
        [next, ..] if boundary(next) || matches!(*next, "was" | "were") => &prefix[possessive.map_or(0, |j| j + 1)..],
        _ => return None,
    };
    let by = words[i + 1..].iter().position(|w| *w == "by").map_or(words.len(), |j| i + 2 + j);
    let actor = if let Some(j) = completion {
        actor_prefix(&words[..j])
    } else if let Some(j) = possessive {
        actor_prefix(&prefix[..j])
    } else {
        action_terms(phrase(&words[by..]))
    };
    Some(Action {
        predicate,
        raw_predicate: words[i].to_owned(),
        wording: terms(std::iter::once(words[i])),
        actor,
        object: action_terms(object),
        head: head(object),
        elided_object: words.contains(&"its"),
        date: DayProof::Stored,
        arguments: roles::obliques(&words[i + 1..]),
        noun_predicate: true,
        ordinal: roles::ordinal(object),
    })
}

fn completion(w: &str) -> bool {
    matches!(
        w,
        "finish" | "finished" | "complete" | "completed" | "completing" | "perform" | "performed" | "conduct" | "conducted"
    )
}

pub(super) fn requested_action(words: &[&str]) -> Option<Action> {
    let end = words
        .iter()
        .position(|w| matches!(*w, "and" | "or" | "but" | "while"))
        .unwrap_or(words.len());
    let auxiliary = words.first() == Some(&"did");
    let words = words[..end].strip_prefix(&["did"]).unwrap_or(&words[..end]);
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

fn known_verb(stem: &str) -> bool {
    action(stem) != stem || roles::known_verb_stem(stem)
}

fn observed_actions(words: &[&str], assertion: Assertion, date: &impl Fn(&[&str]) -> DayProof) -> Vec<(Action, BTreeSet<String>)> {
    let mut actions = Vec::new();
    let mut actor = BTreeSet::new();
    let parts: Vec<&[&str]> = words.split(|w| matches!(*w, "and" | "or" | "but" | "while" | "then")).collect();
    for (p_idx, &local) in parts.iter().enumerate() {
        let main = local.iter().enumerate().find(|&(i, &w)| {
            !matches!(w, "did" | "had" | "been")
                && !(i == 0 && matches!(w, "cut" | "read" | "set" | "put"))
                && premise_form(local, i, assertion)
                && (assertion != Assertion::Denial || past_form(w) || known_verb(&event_term(w)))
        });
        let Some((i, &word)) = main else { continue };
        let mut action = direct_action(local, i);
        let mut extra_action: Option<(Action, BTreeSet<String>)> = None;
        if completion(word) {
            if local.get(i + 1).is_some_and(|w| w.len() > 4 && w.ends_with("ing")) {
                action = direct_action(local, i + 1);
                action.actor = actor_prefix(&local[..i]);
                action.wording.insert(event_term(word));
                // Coordinated gerund complement: "finished spinning and bottling the harvest on {date}"
                if let Some(next_part) = parts.get(p_idx + 1).filter(|p| p.first().is_some_and(|w| w.len() > 4 && w.ends_with("ing"))) {
                    let mut second = direct_action(next_part, 0);
                    second.actor = action.actor.clone();
                    second.wording.insert(event_term(word));
                    second.date = date(next_part);
                    if action.object.is_empty() && !second.object.is_empty() {
                        action.object = second.object.clone();
                        action.head = second.head.clone();
                        action.elided_object = false;
                    }
                    let mut second_lit = terms(next_part.iter().copied());
                    second_lit.extend(second.actor.iter().cloned());
                    second_lit.insert(event_term(word));
                    extra_action = Some((second, second_lit));
                }
            } else if let Some(inner) = local
                .iter()
                .enumerate()
                .skip(i + 1)
                // A venue or agent can itself sound like an activity.
                // Only search the direct object, as in requested_action.
                .take_while(|(_, w)| !boundary(w))
                .find_map(|(j, _)| nominal_action(local, j, Some(i)))
            {
                action = inner;
            } else if let Some(inner) = (0..i).find_map(|j| nominal_action(local, j, None)) {
                action = inner;
            }
        } else if matches!(word, "occurred" | "happened") || matches!(&local[i..], ["took", "place", ..]) {
            if let Some(inner) = nominal_subject(&local[..i]) {
                action = inner;
            }
        }
        if action.actor.is_empty() && local[..i].iter().all(|w| w.ends_with("ly") || matches!(*w, "did" | "had" | "been")) {
            action.actor.clone_from(&actor);
        } else {
            actor.clone_from(&action.actor);
        }
        action.date = date(local);
        if action.date == DayProof::Explicit
            && (i + 1..local.len()).any(|j| {
                past_form(local[j])
                    && premise_form(local, j, Assertion::Event)
                    && !(matches!(local[j], "set" | "cut" | "read" | "put")
                        && local[i + 1..j]
                            .iter()
                            .rev()
                            .take_while(|w| !boundary(w))
                            .any(|w| matches!(*w, "a" | "an" | "the" | "this" | "that" | "its" | "his" | "her" | "their")))
            })
        {
            // A reduced relative can carry its own date: “filed a form signed yesterday.”
            action.date = DayProof::Unverified;
        }
        let mut literal = terms(local.iter().copied());
        if let Some((_, ref extra_lit)) = extra_action {
            literal.extend(extra_lit.iter().cloned());
        }
        literal.extend(action.actor.iter().cloned());
        if action.predicate == "got" && literal.contains("back") {
            literal.insert("return".into());
        }
        // An opening ceremony can be named as the action that opened a
        // festival, or as the ceremony with which the festival opened.
        if let ("open", ["with", "a" | "an" | "the", "ceremony" | "speech" | "performance", ..]) =
            (action.predicate.as_str(), &local[i + 1..])
        {
            let opening = phrase(&local[i + 2..]);
            actions.push((
                Action {
                    predicate: action.predicate.clone(),
                    raw_predicate: action.raw_predicate.clone(),
                    wording: action.wording.clone(),
                    actor: action_terms(opening),
                    object: action.actor.clone(),
                    head: head(&local[..i]),
                    elided_object: false,
                    date: action.date,
                    arguments: Vec::new(),
                    noun_predicate: false,
                    ordinal: None,
                },
                literal.clone(),
            ));
        }
        actions.push((action, literal));
        if let Some(extra) = extra_action {
            actions.push(extra);
        }
    }
    // Shared-object propagation for coordinated VPs ("counted and scanned the collection ..."):
    for idx in 0..actions.len().saturating_sub(1) {
        if actions[idx].0.elided_object
            && actions[idx].0.object.is_empty()
            && !actions[idx + 1].0.object.is_empty()
            && actions[idx].0.actor == actions[idx + 1].0.actor
        {
            let obj = actions[idx + 1].0.object.clone();
            let hd = actions[idx + 1].0.head.clone();
            let args_terms = actions[idx + 1].1.clone();
            actions[idx].0.object = obj;
            actions[idx].0.head = hd;
            actions[idx].0.elided_object = false;
            actions[idx].1.extend(args_terms);
        }
    }
    actions
}

fn nominal_subject(words: &[&str]) -> Option<Action> {
    words
        .iter()
        .take_while(|w| !boundary(w))
        .enumerate()
        .find_map(|(i, _)| nominal_action(words, i, None))
        .filter(|action| action.head.is_some())
}

fn source_clause(words: &[&str], assertion: Assertion, date: &impl Fn(&[&str]) -> DayProof) -> Clause {
    let completed = words
        .windows(2)
        .position(|w| matches!(w, ["was" | "were", "completed" | "finished" | "held" | "performed" | "conducted"]))
        .filter(|&i| i > 0 && !words.iter().any(|w| matches!(*w, "and" | "or" | "while" | "but")))
        .map(|i| {
            words[..i]
                .iter()
                .filter(|w| !matches!(**w, "the" | "an" | "a"))
                .map(|w| event_term(w))
                .collect()
        })
        .unwrap_or_default();
    let mut out = terms(words.iter().copied());
    if words
        .iter()
        .position(|w| matches!(*w, "get" | "got"))
        .is_some_and(|i| words[i + 1..].contains(&"back"))
    {
        out.insert("return".into());
    }
    if words.windows(2).any(|w| {
        matches!(
            w,
            ["sign" | "signed", "off"] | ["wrap" | "wrapped", "up"] | ["close" | "closed", "out"]
        )
    }) {
        out.insert("finish".into());
    }
    let actions = observed_actions(words, assertion, date);
    let date = match actions.as_slice() {
        [(action, _)] => action.date,
        _ => DayProof::Unverified,
    };
    Clause {
        literal: out,
        actions,
        assertion,
        date,
        location: None,
        completed,
    }
}
