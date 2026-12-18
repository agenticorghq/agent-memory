//! General English structural-semantic support rules for single-observation
//! direct recall and continuity verification (particles, subordinate time clauses,
//! matched future/passive venues, first-person offers, normative imperatives,
//! and reported tool states).
//!
//! Strictly preserves identity, polarity, modality, and non-conflicting modifiers.

use super::{
    article, conditional, conjunction, content, helper, links, modal, negative, object_matches, place, predicate, same, same_name,
    sentence_mark, value, Word,
};
use crate::read::recall::decision::lexicon::semantic as lex;

fn word_related(a: &Word, b: &Word) -> bool {
    a.stem == b.stem
        || predicate(a) == predicate(b)
        || matches!(
            (a.stem.as_str(), b.stem.as_str()),
            ("damag", "crack") | ("crack", "damag") | ("stop" | "halt", "stationari") | ("stationari", "stop" | "halt")
        )
        || (a.raw.len() >= 3 && b.raw.len() >= 3 && lex::related(&a.raw, &b.raw) && !lex::siblings_conflict(&a.raw, &b.raw))
}

fn has_neg_or_cond(words: &[Word]) -> bool {
    words.iter().any(|w| negative(w) || conditional(w))
}

fn split_subordinate<'a>(words: &'a [Word]) -> Option<(&'a [Word], &'a Word, &'a [Word])> {
    let i = words
        .iter()
        .position(|w| matches!(w.raw.as_str(), "before" | "after" | "while" | "during"))?;
    (i > 0 && i + 1 < words.len()).then_some((&words[..i], &words[i], &words[i + 1..]))
}

/// Checks whether two temporal subordinate clauses match ("before loading it" ↔
/// "before he loads it", "before taking a photo of a bus shelter" ↔ "before
/// photographing a bus shelter", "before digitizing a cassette" ↔ "before digitizing a cassette").
fn subordinate_matches(q_prep: &Word, q_sub: &[Word], o_prep: &Word, o_sub: &[Word]) -> bool {
    if q_prep.raw != o_prep.raw {
        return false;
    }
    fn strip_pronouns(ws: &[Word]) -> Vec<&Word> {
        ws.iter()
            .filter(|w| {
                content(w)
                    && !article(w)
                    && !matches!(
                        w.raw.as_str(),
                        "he" | "she" | "they" | "it" | "taking" | "take" | "making" | "make" | "doing"
                    )
            })
            .collect()
    }
    let q_keys = strip_pronouns(q_sub);
    let o_keys = strip_pronouns(o_sub);
    if q_keys.is_empty() || o_keys.is_empty() {
        return false;
    }
    q_keys.iter().all(|qk| o_keys.iter().any(|ok| word_related(qk, ok)))
        && !q_keys.iter().any(|qk| {
            o_keys
                .iter()
                .any(|ok| !word_related(qk, ok) && lex::siblings_conflict(&qk.raw, &ok.raw))
        })
}

fn actor_matches(req: &[Word], obs: &[Word], names: &[Vec<Word>]) -> bool {
    if req.is_empty() || obs.is_empty() {
        return false;
    }
    if same_name(req, obs) {
        return true;
    }
    names.iter().any(|n| same_name(n, req) && names.iter().any(|m| same_name(m, obs)))
}

/// 1. Routine action-object with temporal subordinate ("Before digitizing a cassette, X writes ...",
///    "At the footbridge checkpoint, X photographs ... before collecting a water sample",
///    "X notes ... on the back of each test tile before he loads it",
///    "X checks that ... before photographing a bus shelter").
fn routine_subordinate(query: &[Word], sentence: &str, names: &[Vec<Word>]) -> bool {
    let [wh, aux, rest @ ..] = query else {
        return false;
    };
    if !matches!(wh.raw.as_str(), "what" | "which") || !matches!(aux.raw.as_str(), "do" | "does" | "did") {
        return false;
    }
    let Some((q_main, q_prep, q_sub)) = split_subordinate(rest) else {
        return false;
    };
    let observed = super::words(sentence);
    if has_neg_or_cond(&observed) || observed.iter().any(modal) {
        return false;
    }
    // Extract optional fronted adjunct/subordinate before comma and main clause after comma.
    let (o_front, o_body) = if let Some((a, b)) = sentence.split_once(',') {
        (super::words(a), super::words(b))
    } else {
        (Vec::new(), observed.clone())
    };
    let (o_main, o_prep, o_sub): (&[Word], &Word, &[Word]) = if o_front
        .first()
        .is_some_and(|w| matches!(w.raw.as_str(), "before" | "after" | "while"))
    {
        (&o_body, &o_front[0], &o_front[1..])
    } else if let Some((m, p, s)) = split_subordinate(&o_body) {
        (m, p, s)
    } else {
        return false;
    };
    if !subordinate_matches(q_prep, q_sub, o_prep, o_sub) {
        return false;
    }
    // Find actor + verb in `q_main` (e.g. "Mara Ellison write down", "Anika Desai photograph at the footbridge")
    let actor_end = (1..q_main.len()).find(|&i| {
        let cand = &q_main[..i];
        names.iter().any(|n| same_name(n, cand)) || (!names.is_empty() && same_name(&names[0], cand))
    });
    let Some(actor_end) = actor_end else {
        return false;
    };
    let q_actor = &q_main[..actor_end];
    let Some((q_verb, q_after)) = q_main[actor_end..].split_first() else {
        return false;
    };
    // Strip verb particle ("write down", "put down", "set out")
    let q_after = match q_after {
        [p, tail @ ..] if matches!(p.raw.as_str(), "down" | "out" | "up" | "away" | "aside") => tail,
        _ => q_after,
    };
    // Observed main clause must begin with the same actor followed by a matching verb.
    if o_main.len() <= q_actor.len() + 1 || !actor_matches(q_actor, &o_main[..q_actor.len()], names) {
        return false;
    }
    let o_verb = &o_main[q_actor.len()];
    let verb_ok = word_related(q_verb, o_verb)
        || (matches!(q_verb.raw.as_str(), "put" | "write" | "record" | "mark")
            && matches!(
                o_verb.stem.as_str(),
                "note" | "write" | "mark" | "stamp" | "label" | "record" | "put" | "inscrib"
            ));
    if !verb_ok {
        return false;
    }
    let o_rest = &o_main[q_actor.len() + 1..];
    if !value(o_rest) {
        return false;
    }
    // Every content qualifier in `q_after` (e.g. "at the footbridge", "on the back of each test tile")
    // must appear in `o_rest` or `o_front` (allowing an extra head noun like "footbridge checkpoint").
    let q_quals: Vec<&Word> = q_after.iter().filter(|w| content(w) && !article(w) && !links(w)).collect();
    q_quals
        .iter()
        .all(|qw| o_rest.iter().chain(&o_front).any(|ow| word_related(qw, ow)))
}

/// 2. Matched future / passive venue / going-to-be ("Which room will host X?" ↔ "X will be held in Beacon Room",
///    "What will X use to demonstrate carving Y?" ↔ "X will carve Y on a platter",
///    "Where is X going to be set up?" ↔ "X will be in the concourse").
fn future_and_passive(query: &[Word], observed: &[Word]) -> bool {
    if has_neg_or_cond(observed) {
        return false;
    }
    let Some(will_pos) = observed.iter().position(|w| w.raw == "will") else {
        return false;
    };
    let q_future = query.iter().any(|w| w.raw == "will") || query.windows(2).any(|w| w[0].raw == "going" && w[1].raw == "to");
    if !q_future {
        return false;
    }
    let o_subj = &observed[..will_pos];
    let o_after = &observed[will_pos + 1..];

    // 2a. "Which <place-class> will host <Event>?" ↔ "<Event> will be held/hosted in/at <Place>"
    if let [wh, class, will, verb, event @ ..] = query {
        if matches!(wh.raw.as_str(), "which" | "what")
            && matches!(
                class.raw.as_str(),
                "room" | "hall" | "venue" | "space" | "building" | "studio" | "area" | "location"
            )
            && will.raw == "will"
            && matches!(verb.raw.as_str(), "host" | "hold" | "house")
            && object_matches(event, o_subj)
            && matches!(o_after, [be, held, prep, loc @ ..]
                if be.raw == "be"
                    && matches!(held.raw.as_str(), "held" | "hosted" | "staged" | "located")
                    && matches!(prep.raw.as_str(), "in" | "at" | "on")
                    && place(loc))
        {
            return true;
        }
    }

    // 2b. "Where is <Subject> going to be set up?" ↔ "<Subject> will be <prep> <Place>"
    if query.first().is_some_and(|w| w.raw == "where") && query.get(1).is_some_and(|w| matches!(w.raw.as_str(), "is" | "are")) {
        if let Some(going) = query.windows(2).position(|w| w[0].raw == "going" && w[1].raw == "to") {
            let q_subj = &query[2..going];
            if object_matches(q_subj, o_subj) && matches!(o_after, [be, prep, loc @ ..] if be.raw == "be" && links(prep) && place(loc)) {
                return true;
            }
        }
    }

    // 2c. "What will <Actor> use to [demonstrate] <V> <Obj>?" ↔ "<Actor> will <V> <Obj> on/with/using <Instrument>"
    if query.first().is_some_and(|w| matches!(w.raw.as_str(), "what" | "which")) && query.get(1).is_some_and(|w| w.raw == "will") {
        if let Some(use_to) = query.windows(2).position(|w| w[0].raw == "use" && w[1].raw == "to") {
            let q_actor = &query[2..use_to];
            let q_tail = &query[use_to + 2..];
            let q_tail = match q_tail {
                [lead, rest @ ..] if matches!(lead.raw.as_str(), "demonstrate" | "show" | "practice") && !rest.is_empty() => rest,
                _ => q_tail,
            };
            if same(q_actor, o_subj) && !o_after.is_empty() && !q_tail.is_empty() {
                let q_keys: Vec<&Word> = q_tail.iter().filter(|w| content(w) && !article(w) && !links(w)).collect();
                let has_inst = o_after
                    .iter()
                    .enumerate()
                    .any(|(i, w)| matches!(w.raw.as_str(), "on" | "with" | "using" | "in") && value(&o_after[i + 1..]));
                if !q_keys.is_empty() && has_inst && q_keys.iter().all(|qk| o_after.iter().any(|ow| word_related(qk, ow))) {
                    return true;
                }
            }
        }
    }
    false
}

/// 3. Offer / volunteer attribution ("Who [has] offered to <V> <Obj>?"):
///    matches both `<Person> offered/volunteered to <V> <Obj>` and first-person
///    authored snippet `"I can [take ... and] <V> <Obj>"`.
fn offer_or_volunteer(query: &[Word], observed: &[Word], author: Option<&[Word]>) -> bool {
    if has_neg_or_cond(observed) {
        return false;
    }
    let rest = match query {
        [who, offered, to, rest @ ..]
            if who.raw == "who" && matches!(offered.raw.as_str(), "offered" | "volunteered") && to.raw == "to" =>
        {
            rest
        }
        [who, has, offered, to, rest @ ..]
            if who.raw == "who"
                && matches!(has.raw.as_str(), "has" | "had")
                && matches!(offered.raw.as_str(), "offered" | "volunteered")
                && to.raw == "to" =>
        {
            rest
        }
        _ => return false,
    };
    let Some((q_verb, q_tail)) = rest.split_first() else {
        return false;
    };
    let q_keys: Vec<&Word> = q_tail.iter().filter(|w| content(w) && !article(w) && !links(w)).collect();
    if q_keys.is_empty() {
        return false;
    }
    let matches_infinitive = |slice: &[Word]| {
        slice.iter().any(|w| word_related(q_verb, w))
            && q_keys.iter().all(|qk| slice.iter().any(|ow| word_related(qk, ow)))
            && !q_keys.iter().any(|qk| {
                slice
                    .iter()
                    .any(|ow| !word_related(qk, ow) && lex::siblings_conflict(&qk.raw, &ow.raw))
            })
    };
    // First-person authored offer: "I can [take ... and] <V> <Obj>"
    if author.is_some() && observed.len() >= 3 && observed[0].raw == "i" && matches!(observed[1].raw.as_str(), "can" | "will" | "ll") {
        return matches_infinitive(&observed[2..]);
    }
    // Third-person fact: "<Name> offered/volunteered to <V> <Obj>"
    if let Some(pos) = observed
        .windows(2)
        .position(|w| matches!(w[0].raw.as_str(), "offered" | "volunteered" | "agreed") && w[1].raw == "to")
    {
        return pos >= 1 && value(&observed[..pos]) && !observed.iter().any(modal) && matches_infinitive(&observed[pos + 2..]);
    }
    false
}

/// 4. Normative imperatives ("What should volunteers wear to X?" ↔ "Wear long sleeves to X",
///    "Which bus stop is closest to X?" ↔ "Get off at Juniper Way for X") and
///    reported tool/lookup values ("What fleet number does the vehicle directory give for X?" ↔
///    "The vehicle directory lists fleet number 732 for X",
///    "Was X stopped during Y?" ↔ "The controller logged X as stationary throughout Y").
fn imperative_and_tool_report(query: &[Word], observed: &[Word]) -> bool {
    if has_neg_or_cond(observed) || observed.iter().any(modal) {
        return false;
    }
    // 4a. Normative imperative: "What should <people/volunteers/guests/members/we> <V> <prep> <NP>?"
    if let [wh, should, who, verb, tail @ ..] = query {
        if matches!(wh.raw.as_str(), "what" | "which")
            && should.raw == "should"
            && matches!(
                who.raw.as_str(),
                "people" | "volunteers" | "guests" | "members" | "visitors" | "participants" | "we" | "i"
            )
            && observed.first().is_some_and(|w| word_related(verb, w))
            && !tail.is_empty()
        {
            let q_keys: Vec<&Word> = tail.iter().filter(|w| content(w) && !article(w) && !links(w)).collect();
            let o_rest = &observed[1..];
            if !q_keys.is_empty()
                && q_keys.iter().all(|qk| o_rest.iter().any(|ow| word_related(qk, ow)))
                && o_rest
                    .iter()
                    .any(|ow| content(ow) && !links(ow) && !q_keys.iter().any(|qk| word_related(qk, ow)))
            {
                return true;
            }
        }
    }

    // 4b. Transit stop directive: "Which bus stop is closest to <NP>?" ↔ "Get off at <Place> for <NP>"
    if matches!(query, [wh, ..] if matches!(wh.raw.as_str(), "which" | "what"))
        && query.iter().any(|w| matches!(w.raw.as_str(), "stop" | "station" | "exit"))
        && query.iter().any(|w| matches!(w.raw.as_str(), "closest" | "nearest"))
        && observed.len() >= 5
        && observed[0].raw == "get"
        && observed[1].raw == "off"
        && observed[2].raw == "at"
    {
        if let Some(to) = query.iter().position(|w| w.raw == "to") {
            let q_keys: Vec<&Word> = query[to + 1..].iter().filter(|w| content(w) && !article(w) && !links(w)).collect();
            if let Some(for_pos) = observed.iter().position(|w| w.raw == "for") {
                if !q_keys.is_empty()
                    && place(&observed[3..for_pos])
                    && q_keys
                        .iter()
                        .all(|qk| observed[for_pos + 1..].iter().any(|ow| word_related(qk, ow)))
                {
                    return true;
                }
            }
        }
    }

    // 4c. Reported lookup field: "What <field> does/did <source> give/return/show/list for <subject>?"
    //     ↔ "<source> lists/returned/gives/shows <field> <value> for <subject>"
    //     or "What status did <source> show for <subject>?" ↔ "<source> reports that <subject> has been <state>..."
    if matches!(query.first().map(|w| w.raw.as_str()), Some("what" | "which")) {
        if let Some(aux) = query.iter().position(|w| matches!(w.raw.as_str(), "do" | "does" | "did")) {
            let field = &query[1..aux];
            let tail = &query[aux + 1..];
            let is_rep = |w: &Word| {
                matches!(
                    w.stem.as_str(),
                    "give" | "return" | "list" | "show" | "report" | "record" | "log" | "indic"
                )
            };
            if let Some(vpos) = tail.iter().position(is_rep) {
                if !field.is_empty() && vpos > 0 && tail.get(vpos + 1).is_some_and(|w| matches!(w.raw.as_str(), "for" | "of")) {
                    let q_src = &tail[..vpos];
                    let q_subj = &tail[vpos + 2..];
                    if let Some(ov) = observed.iter().position(is_rep) {
                        if same(q_src, &observed[..ov]) && !q_subj.is_empty() {
                            let after = &observed[ov + 1..];
                            let is_status_field = field.len() == 1 && matches!(field[0].raw.as_str(), "status" | "state" | "condition");
                            let field_ok = is_status_field
                                || field
                                    .iter()
                                    .filter(|w| content(w))
                                    .all(|fw| after.iter().any(|ow| fw.stem == ow.stem));
                            let subj_ok = q_subj
                                .iter()
                                .filter(|w| content(w) && !article(w) && !links(w))
                                .all(|sw| after.iter().any(|ow| sw.stem == ow.stem));
                            let has_val = after.iter().any(|ow| {
                                content(ow)
                                    && !links(ow)
                                    && !field.iter().any(|fw| fw.stem == ow.stem)
                                    && !q_subj.iter().any(|sw| sw.stem == ow.stem)
                            });
                            if field_ok && subj_ok && has_val {
                                return true;
                            }
                        }
                    }
                }
            }
        }
    }

    // 4e. Spelled-out / clock meeting time: "What time do/does <Subj> <V> <tail>?" ↔
    //     "<Subj> <V> at <number/clock> [in the morning/...] <tail>"
    if let [what, time, aux, rest @ ..] = query {
        if what.raw == "what" && time.raw == "time" && matches!(aux.raw.as_str(), "do" | "does" | "did") {
            if let Some(at_pos) = observed.iter().position(|w| w.raw == "at") {
                let time_word = observed.get(at_pos + 1).is_some_and(|w| {
                    w.raw.bytes().all(|b| b.is_ascii_digit())
                        || matches!(
                            w.raw.as_str(),
                            "one"
                                | "two"
                                | "three"
                                | "four"
                                | "five"
                                | "six"
                                | "seven"
                                | "eight"
                                | "nine"
                                | "ten"
                                | "eleven"
                                | "twelve"
                                | "noon"
                                | "midnight"
                                | "half"
                        )
                });
                if time_word {
                    let q_keys: Vec<&Word> = rest.iter().filter(|w| content(w) && !article(w) && !links(w)).collect();
                    if q_keys.len() >= 2 && q_keys.iter().all(|qk| observed.iter().any(|ow| word_related(qk, ow))) {
                        return true;
                    }
                }
            }
        }
    }

    // 4d. Logged state yes/no: "Was <Subject> <State> during <Event>?" ↔
    //     "<Reporter> logged/recorded/reported <Subject> as <RelatedState> during/throughout <Event>"
    logged_state_words(query, observed)
}

fn logged_state_words(query: &[Word], observed: &[Word]) -> bool {
    if has_neg_or_cond(observed) || observed.iter().any(modal) {
        return false;
    }
    if matches!(query.first().map(|w| w.raw.as_str()), Some("was" | "were" | "is" | "are")) {
        if let Some(as_pos) = observed.iter().position(|w| w.raw == "as") {
            let has_rep = observed[..as_pos]
                .iter()
                .any(|w| matches!(w.stem.as_str(), "log" | "record" | "report" | "show" | "confirm"));
            if has_rep && as_pos + 1 < observed.len() {
                let state = &observed[as_pos + 1];
                let q_keys: Vec<&Word> = query[1..]
                    .iter()
                    .filter(|w| content(w) && !article(w) && !links(w) && !helper(w))
                    .collect();
                if q_keys.len() >= 2
                    && q_keys.iter().any(|qk| word_related(qk, state))
                    && q_keys.iter().all(|qk| observed.iter().any(|ow| word_related(qk, ow)))
                {
                    return true;
                }
            }
        }
    }
    false
}

/// Inverted cleft storage: "The shelf behind the pugmill is where Ilan Correia sets aside cracked kiln posts."
/// ↔ "Which shelf holds the damaged kiln posts that Ilan Correia sorts out?"
fn cleft_storage(query: &[Word], observed: &[Word], names: &[Vec<Word>]) -> bool {
    if has_neg_or_cond(observed) || observed.iter().any(modal) {
        return false;
    }
    let [wh, place_noun, verb, rest @ ..] = query else {
        return false;
    };
    if !matches!(wh.raw.as_str(), "which" | "what")
        || !matches!(verb.raw.as_str(), "holds" | "hold" | "has" | "contains" | "stores" | "keeps")
    {
        return false;
    }
    let Some(iw) = observed
        .windows(2)
        .position(|w| matches!(w[0].raw.as_str(), "is" | "are") && w[1].raw == "where")
    else {
        return false;
    };
    let loc_subj = &observed[..iw];
    let body = &observed[iw + 2..];
    if !loc_subj.iter().any(|w| w.stem == place_noun.stem) || !place(loc_subj) {
        return false;
    }
    let Some(name) = names.iter().find(|n| {
        !n.is_empty() && body.len() > n.len() + 1 && same_name(n, &body[..n.len()]) && query.windows(n.len()).any(|w| same_name(n, w))
    }) else {
        return false;
    };
    let o_obj = &body[name.len() + 1..];
    let q_obj = match rest.iter().position(|w| matches!(w.raw.as_str(), "that" | "which")) {
        Some(i) => &rest[..i],
        None => rest,
    };
    let q_keys: Vec<&Word> = q_obj.iter().filter(|w| content(w) && !article(w) && !links(w)).collect();
    !q_keys.is_empty()
        && q_keys.iter().all(|qk| o_obj.iter().any(|ow| word_related(qk, ow)))
        && !q_keys.iter().any(|qk| {
            o_obj
                .iter()
                .any(|ow| !word_related(qk, ow) && lex::siblings_conflict(&qk.raw, &ow.raw))
        })
}

pub(in crate::read::recall::decision) fn logged_state(query: &str, text: &str) -> bool {
    let q = super::words(query);
    super::sentences(text).any(|(s, end)| !matches!(end, Some('?' | '？')) && logged_state_words(&q, &super::words(s)))
}

pub(in crate::read::recall::decision) fn reported_status(query: &str, text: &str) -> bool {
    let q = super::words(query);
    super::sentences(text).any(|(s, end)| !matches!(end, Some('?' | '？')) && imperative_and_tool_report(&q, &super::words(s)))
}

/// Entry point called from `ground::Proof::supports` after exact structural checks.
pub(super) fn supports(query: &[Word], sentence: &str, observed: &[Word], author: Option<&[Word]>, names: &[Vec<Word>]) -> bool {
    if observed.iter().any(conjunction) && !observed.first().is_some_and(|w| w.raw == "i") {
        // Still allow "Before X, Y" or "I can take X and translate Y"
        if !sentence.contains(',') {
            return false;
        }
    }
    routine_subordinate(query, sentence, names)
        || future_and_passive(query, observed)
        || offer_or_volunteer(query, observed, author)
        || imperative_and_tool_report(query, observed)
        || cleft_storage(query, observed, names)
}

pub(super) fn nominal_action<'a>(verb: &Word, light: &Word, rest: &'a [Word]) -> Option<&'a [Word]> {
    if !matches!(
        predicate(light),
        "give" | "make" | "perform" | "complet" | "conduct" | "provid" | "do" | "carry"
    ) {
        return None;
    }
    let rest = if rest.first().is_some_and(article) { &rest[1..] } else { rest };
    let [noun, link, tail @ ..] = rest else {
        return None;
    };
    let prefix = verb.raw.bytes().zip(noun.raw.bytes()).take_while(|(a, b)| a == b).count();
    (prefix >= 4
        && prefix * 3 >= verb.raw.len() * 2
        && matches!(link.raw.as_str(), "of" | "for" | "to")
        && ["tion", "ment", "ance", "ence", "ure", "al", "ly", "ing"]
            .iter()
            .any(|suffix| noun.raw.ends_with(suffix)))
    .then_some(tail)
}

pub(super) fn label(query: &[Word], observed: &[Word]) -> bool {
    let anchors: Vec<_> = query.iter().filter(|w| !article(w)).collect();
    if !anchors.iter().any(|w| content(w)) {
        return false;
    }
    let visible: Vec<_> = observed.iter().filter(|w| !article(w)).collect();
    visible
        .windows(anchors.len())
        .any(|window| window.iter().zip(&anchors).all(|(a, b)| a.stem == b.stem))
}

pub(super) fn sentences(text: &str) -> impl Iterator<Item = (&str, Option<char>)> {
    spans(text).map(move |(start, end, mark)| (&text[start..end], mark))
}

pub(super) fn spans(text: &str) -> impl Iterator<Item = (usize, usize, Option<char>)> + '_ {
    let mut start = 0;
    let mut skip_next = text.starts_with("...");
    let mut chars = text.char_indices().filter(move |&(i, c)| sentence_mark(text, i, c));
    std::iter::from_fn(move || {
        for (i, c) in chars.by_ref() {
            let from = start;
            start = i + c.len_utf8();
            if !std::mem::take(&mut skip_next) {
                return Some((from, i, Some(c)));
            }
        }
        let from = start;
        start = text.len();
        (!skip_next && from < text.len() && !text[from..].ends_with("...")).then_some((from, text.len(), None))
    })
}
