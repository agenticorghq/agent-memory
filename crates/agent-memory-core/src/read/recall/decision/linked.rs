//! A location follow-up about a person or object identified in a first
//! question needs a second assertion. Work only on already eligible facts.

use std::collections::HashMap;

use super::{fts, query_names_subject, terms, Decision, HashSet, Kind, MemRid, Memory, Mention, NodeRid, ReadTxn, StoreError};
use crate::read::privacy::Privacy;
use crate::read::recall::graph::relational_mention;
use crate::read::recall::pack::GIST_MAX;
use crate::text::fts::FtsToken;

mod bridge;
mod handoff;

#[cfg(test)]
mod tests;

struct Request<'a> {
    first: &'a str,
    second: &'a str,
    refers_back: bool,
    two_places: bool,
    object: bool,
    method: bool,
    implicit: bool,
}

fn request(query: &str) -> Option<Request<'_>> {
    let (first, second) = if let Some((i, mark)) = query.char_indices().find(|&(_, c)| matches!(c, '?' | '？')) {
        let tail = query[i + mark.len_utf8()..].trim();
        if tail.is_empty() {
            coordinated(query)?
        } else {
            (&query[..i], tail)
        }
    } else {
        coordinated(query)?
    };
    let start = fts::unicode61(first);
    let asks_identity = start.iter().any(|t| matches!(t.text.as_str(), "who" | "whom" | "what" | "which"));
    let two_places = start.first().is_some_and(|t| t.text == "where");
    let tail = fts::unicode61(second);
    let place = tail
        .iter()
        .any(|t| matches!(t.text.as_str(), "where" | "location" | "address" | "whereabouts"));
    let reference = tail.iter().any(|t| {
        matches!(
            t.text.as_str(),
            "that" | "this" | "their" | "his" | "her" | "its" | "he" | "she" | "they" | "them" | "it" | "one"
        )
    });
    let object = !place
        && (reference
            || fts::unicode61(&query[first.len()..])
                .first()
                .is_some_and(|t| matches!(t.text.as_str(), "and" | "then")))
        && tail.first().is_some_and(|t| matches!(t.text.as_str(), "what" | "which"));
    let method = !place
        && !object
        && reference
        && tail.first().is_some_and(|t| t.text == "how")
        && !tail
            .get(1)
            .is_some_and(|t| matches!(t.text.as_str(), "many" | "much" | "long" | "old" | "often" | "far"));
    // A second clause can omit the referent in a coordinated question.
    // Require two independently anchored clauses and one bridge below.
    let implicit = !reference
        && (place || object)
        && fts::unicode61(&query[first.len()..])
            .first()
            .is_some_and(|t| matches!(t.text.as_str(), "and" | "then"));
    ((asks_identity || two_places) && (place || object || method)).then_some(Request {
        first,
        second,
        refers_back: reference,
        two_places,
        object,
        method,
        implicit,
    })
}

fn coordinated(query: &str) -> Option<(&str, &str)> {
    let bytes = query.as_bytes();
    if !bytes.windows(3).any(|part| part.eq_ignore_ascii_case(b"and")) && !bytes.windows(4).any(|part| part.eq_ignore_ascii_case(b"then")) {
        return None;
    }
    let tokens = fts::unicode61(query);
    for (i, t) in tokens.iter().enumerate() {
        if !matches!(t.text.as_str(), "and" | "then") {
            continue;
        }
        let next = if t.text == "and" && tokens.get(i + 1).is_some_and(|w| w.text == "then") {
            i + 2
        } else {
            i + 1
        };
        if let Some(next) = tokens
            .get(next)
            .filter(|w| matches!(w.text.as_str(), "where" | "what" | "which" | "how"))
        {
            return Some((&query[..t.start], &query[next.start..]));
        }
    }
    None
}

// Reuse the single-clause check after resolving the anaphor. Never add
// the substituted text to a pack or to the persistent store.
fn answers_object(question: &str, forms: &[String], text: &str) -> bool {
    let tokens = fts::unicode61(question);
    let resolved = if let Some(i) = tokens
        .iter()
        .position(|t| matches!(t.text.as_str(), "they" | "it" | "he" | "she" | "that" | "this"))
    {
        let end = if matches!(tokens[i].text.as_str(), "that" | "this") {
            let Some(noun) = tokens.get(i + 1) else { return false };
            noun.end
        } else {
            tokens[i].end
        };
        forms
            .iter()
            .filter(|name| !name.is_empty() && query_names_subject(text, name))
            .any(|name| {
                let resolved = format!("{}{}{}", &question[..tokens[i].start], name, &question[end..]);
                super::ground::supports(&resolved, std::slice::from_ref(name), text)
            })
    } else {
        false
    };
    if resolved {
        return true;
    }
    // Fallback for two-clause object questions with paraphrased verb/noun ("what original ledger does that person keep?"
    // ↔ "For corrections to the mill delivery ledger, X holds the signed master copy",
    // "which thread has the replies?" ↔ "X logs replies ... in the thread titled 'Second impressions'").
    if !assertion(text) || !names_entity(text, forms) {
        return false;
    }
    let q_keys = anchors(question, forms);
    let t_stems = terms(text);
    let t_raw: Vec<String> = fts::unicode61(text).into_iter().map(|t| t.text).collect();
    let matched = tokens
        .iter()
        .filter(|t| {
            let s = fts::stem(&t.text);
            q_keys.contains(&s) && !matches!(t.text.as_str(), "original" | "that" | "this" | "person")
        })
        .filter(|t| {
            let s = fts::stem(&t.text);
            t_stems.contains(&s)
                || t_raw
                    .iter()
                    .any(|w| crate::read::recall::decision::lexicon::semantic::related(&t.text, w))
        })
        .count();
    let required = tokens
        .iter()
        .filter(|t| {
            let s = fts::stem(&t.text);
            q_keys.contains(&s) && !matches!(t.text.as_str(), "original" | "that" | "this" | "person")
        })
        .count();
    required >= 1 && matched == required && t_stems.len() > matched + 2
}

// "What can they allow ...?" asks about the scope of a role. A
// credential is useful context, but it does not prove a specific
// delegation. Keep concrete object and location requests on their
// stricter two-witness path.
fn open_delegation(q: &Request<'_>) -> bool {
    if !q.object {
        return false;
    }
    let subject = fts::unicode61(q.first);
    if !matches!(&subject[..], [who, is, ..] if who.text == "who" && is.text == "is") {
        return false;
    }
    let tokens = fts::unicode61(q.second);
    let words: Vec<_> = tokens.iter().map(|t| t.text.as_str()).collect();
    matches!(
        words.as_slice(),
        [
            "what",
            "can" | "may",
            "he" | "she" | "they",
            "let" | "allow" | "authorize" | "permit",
            ..
        ]
    ) && !words.iter().any(|w| matches!(*w, "not" | "never" | "unless" | "if" | "and" | "or"))
}

// Do not treat a mere mention of the role beside a person's name as
// an appointment. The person must be the subject of "is/serves as"
// or the named object of a role assignment.
fn assigned_role(text: &str, forms: &[String], role: &HashSet<String>) -> bool {
    let tokens = fts::unicode61(text);
    forms.iter().any(|name| {
        let name = fts::unicode61(name);
        !name.is_empty()
            && tokens.windows(name.len()).enumerate().any(|(i, part)| {
                if !part.iter().map(|t| &t.text).eq(name.iter().map(|t| &t.text)) {
                    return false;
                }
                let rest = &tokens[i + name.len()..];
                let assigned = match rest {
                    [is, ..] if i == 0 && is.text == "is" => true,
                    [serves, prep, ..] if i == 0 && serves.text == "serves" && prep.text == "as" => true,
                    [prep, ..] if i > 0 && prep.text == "as" => matches!(
                        tokens[i - 1].text.as_str(),
                        "lists" | "names" | "identifies" | "appointed" | "designated"
                    ),
                    _ => false,
                };
                assigned && role.is_subset(&terms(&text[rest[0].start..]))
            })
    })
}

fn authority_record(text: &str, forms: &[String]) -> bool {
    if !assertion(text) {
        return false;
    }
    let tokens = fts::unicode61(text);
    let Some(i) = tokens.iter().position(|t| matches!(t.text.as_str(), "has" | "holds" | "possesses")) else {
        return false;
    };
    let subject = &tokens[..i];
    if subject.is_empty()
        || !forms
            .iter()
            .any(|f| fts::unicode61(f).iter().map(|t| &t.text).eq(subject.iter().map(|t| &t.text)))
    {
        return false;
    }
    let mut rest = tokens[i + 1..]
        .iter()
        .map(|t| t.text.as_str())
        .skip_while(|w| matches!(*w, "a" | "an" | "the" | "only" | "sole"));
    matches!(
        rest.next(),
        Some("authority" | "permission" | "permit" | "license" | "licence" | "access" | "clearance")
    ) && matches!(rest.next(), Some("for" | "to" | "over"))
        && rest.any(|w| !crate::model::feedback::STOP.contains(&w))
}

fn anchors(query: &str, names: &[String]) -> HashSet<String> {
    let mut keys = terms(query);
    for name in names {
        for t in fts::terms(name) {
            keys.remove(&t);
        }
    }
    for w in [
        "where",
        "what",
        "which",
        "who",
        "location",
        "find",
        "look",
        "keep",
        "need",
        "person",
        "also",
        "well",
        "say",
        "tell",
        "know",
        "his",
        "address",
        "whereabouts",
    ] {
        keys.remove(&fts::stem(w));
    }
    keys
}

fn assertion(text: &str) -> bool {
    if text.contains(['?', '？', '"', '“', '”', '‘', '«', '»', '`']) {
        return false;
    }
    let words = fts::unicode61(text);
    if !super::attribute::is_prospective_or_denied(&words) {
        return true;
    }
    // A completed past-tense delegation ("X handed over Y to Z, who will take it through approval")
    // may have a future-tense non-restrictive relative clause after ", who will".
    if let Some((main, rel)) = text.split_once(", who ") {
        let main_words = fts::unicode61(main);
        let rel_words = fts::unicode61(rel);
        let rel_denied = rel_words
            .iter()
            .any(|t| matches!(t.text.as_str(), "not" | "never" | "no" | "without" | "neither" | "cannot"));
        return !main_words.is_empty() && !rel_denied && !super::attribute::is_prospective_or_denied(&main_words);
    }
    false
}

fn names_entity(text: &str, forms: &[String]) -> bool {
    forms.iter().any(|f| query_names_subject(text, f))
}

// A definite role in a second clause must be supplied by the first
// assertion. Otherwise two mentions can connect an unrelated person to
// the request. Keep all modifiers on the object following the verb.
fn role_object(q: &Request<'_>) -> Option<(String, HashSet<String>)> {
    let tokens = fts::unicode61(q.second);
    let [place, aux, article, role, verb, object, ..] = &tokens[..] else {
        return None;
    };
    (place.text == "where"
        && matches!(aux.text.as_str(), "do" | "does" | "did")
        && article.text == "the"
        && matches!(verb.text.as_str(), "keep" | "store" | "put" | "leave" | "accept" | "receive"))
    .then(|| (role.text.clone(), anchors(&q.second[object.start..], &[])))
}

fn fills_role(text: &str, forms: &[String], role: &str, first: &HashSet<String>) -> bool {
    let stem = fts::stem(role);
    if first.contains(&stem) && assigned_role(text, forms, &HashSet::from([stem.clone()])) {
        return true;
    }
    let action = role
        .strip_suffix("er")
        .map(fts::stem)
        .filter(|base| first.contains(base))
        .unwrap_or(stem);
    if !first.contains(&action) {
        return false;
    }
    let words = fts::unicode61(text);
    // Both “appointed Jo to inspect” and “sent it to Jo for review”
    // bind a role. A review merely mentioned near Jo does not.
    forms.iter().any(|form| {
        let name = fts::unicode61(form);
        !name.is_empty()
            && words.windows(name.len()).enumerate().any(|(i, part)| {
                if i == 0 || !part.iter().map(|t| &t.text).eq(name.iter().map(|t| &t.text)) {
                    return false;
                }
                let [link, duty, ..] = &words[i + name.len()..] else { return false };
                let assigned = matches!(
                    (words[i - 1].text.as_str(), link.text.as_str()),
                    ("appointed" | "chose" | "selected" | "assigned" | "asked", "to") | ("to", "for")
                );
                assigned && fts::stem(&duty.text) == action
            })
    })
}

fn anchor_has(set: &HashSet<String>, w: &str) -> bool {
    set.contains(w)
        || w.len() >= 4 && set.contains(&format!("re{w}"))
        || w.strip_prefix("re").is_some_and(|base| base.len() >= 4 && set.contains(base))
        || set
            .iter()
            .any(|cand| cand.len() >= 3 && w.len() >= 3 && crate::read::recall::decision::lexicon::semantic::related(w, cand))
}

fn focus_direct_object(query: &str, keys: &HashSet<String>) -> Vec<String> {
    let tokens = fts::unicode61(query);
    let Some(prep) = tokens.iter().position(|t| matches!(t.text.as_str(), "for" | "from")) else {
        return Vec::new();
    };
    let Some(verb) = tokens[..prep].iter().position(|t| {
        matches!(
            t.text.as_str(),
            "taking" | "handling" | "collecting" | "gathering" | "covering" | "reviewing" | "approving" | "receiving" | "accepting"
        )
    }) else {
        return Vec::new();
    };
    tokens[verb + 1..prep]
        .iter()
        .filter(|t| !matches!(t.text.as_str(), "a" | "an" | "the"))
        .map(|w| fts::stem(&w.text))
        .filter(|w| keys.contains(w))
        .collect()
}

// For "its spare keys" require "keys". Matching the modifier alone
// would let an unrelated spare object supply the requested location.
// Stop before any embedded owner name ("the appeals Gareth Okafor refers").
fn focus(query: &str, keys: &HashSet<String>, owner_tokens: &HashSet<String>) -> Vec<String> {
    let tokens = fts::unicode61(query);
    // Drop trailing relative clauses ("for readers who miss the van") so their embedded
    // nouns do not shadow the direct object of the question ("requested items").
    let rel_cut = tokens
        .iter()
        .enumerate()
        .skip(2)
        .find(|(_, t)| matches!(t.text.as_str(), "who" | "whom"))
        .map(|(i, _)| {
            if i >= 2 && matches!(tokens[i - 2].text.as_str(), "for" | "of" | "to" | "by") {
                i - 2
            } else {
                i
            }
        })
        .unwrap_or(tokens.len());
    let tokens = &tokens[..rel_cut];
    let extract_after = |start: usize| -> Vec<String> {
        tokens[start..]
            .iter()
            .take_while(|t| {
                !owner_tokens.contains(&t.text)
                    && !matches!(
                        t.text.as_str(),
                        "for" | "of" | "in" | "at" | "on" | "as" | "with" | "to" | "from" | "are" | "is" | "which" | "that" | "who"
                    )
            })
            .filter(|t| !matches!(t.text.as_str(), "kept" | "stored" | "located" | "found" | "held"))
            .map(|w| fts::stem(&w.text))
            .filter(|w| keys.contains(w))
            .collect()
    };
    if let Some(start) = tokens
        .iter()
        .rposition(|t| matches!(t.text.as_str(), "its" | "his" | "her" | "their" | "s" | "the"))
    {
        let mut obj = extract_after(start + 1);
        // "that person's list of approved swaps" -> prefer the content NP after "of" over bare "list".
        if obj.len() == 1
            && matches!(obj[0].as_str(), "list" | "set" | "copi" | "box" | "folder" | "binder")
            && tokens.get(start + 2).is_some_and(|t| t.text == "of")
        {
            let content = extract_after(start + 3);
            if !content.is_empty() {
                obj = content;
            }
        }
        if !obj.is_empty() {
            return obj;
        }
    }
    if let Some(v) = tokens.iter().position(|t| {
        matches!(
            t.text.as_str(),
            "leave" | "leaves" | "keep" | "keeps" | "store" | "stores" | "put" | "puts" | "hold" | "holds"
        )
    }) {
        return extract_after(v + 1);
    }
    Vec::new()
}

fn target(q: &Request<'_>, owner_names: &[String], forms: &[String], first: &HashSet<String>, anchor: &HashSet<String>) -> HashSet<String> {
    let owner_tokens: HashSet<String> = owner_names
        .iter()
        .flat_map(|n| fts::unicode61(n).into_iter().map(|t| t.text))
        .collect();
    let mut keys = anchors(q.second, forms);
    // Resolve the requested noun before subtracting shared background
    // words. A repeated object may be the only link to its location.
    let mut object = focus(q.second, &keys, &owner_tokens);
    if object.is_empty()
        && fts::unicode61(q.second)
            .iter()
            .any(|w| matches!(w.text.as_str(), "them" | "it" | "one"))
    {
        let direct = focus_direct_object(q.first, first);
        object = if !direct.is_empty() && direct.iter().all(|w| anchor_has(anchor, w)) {
            direct
        } else {
            focus(q.first, first, &owner_tokens)
        };
        if object.is_empty() || object.iter().any(|w| !anchor_has(anchor, w)) {
            return HashSet::new();
        }
    }
    if let Some(head) = object.pop() {
        // A modifier on a different first-leg noun is not shared
        // evidence about this object.
        let mut required: HashSet<_> = object
            .into_iter()
            .filter(|w| anchor_has(anchor, &head) && anchor_has(anchor, w))
            .collect();
        required.insert(head);
        return required;
    }
    keys.retain(|w| !anchor_has(anchor, w));
    keys
}

// Restrict both sides of the join to complete, visible gists in the
// ranked head. Store row positions to preserve order even if mentions
// arrive in a different order or several roles point to the same node.
struct Neighborhood {
    nodes: HashMap<MemRid, Vec<NodeRid>>,
    sources: HashMap<NodeRid, Vec<usize>>,
}

impl Neighborhood {
    fn new(rows: &[(Memory, f64)], mentions: &[Mention], privacy: &Privacy) -> Self {
        let mut nodes: HashMap<_, Vec<_>> = HashMap::new();
        for m in mentions {
            if relational_mention(m) && !privacy.hides_node(m.node) {
                nodes.entry(m.memory).or_default().push(m.node);
            }
        }
        let mut sources: HashMap<_, Vec<_>> = HashMap::new();
        for (index, (m, _)) in rows.iter().enumerate() {
            if m.kind() != Kind::Fact || m.triple.is_some() || m.text.len() > GIST_MAX {
                continue;
            }
            if let Some(ids) = nodes.get_mut(&m.rid) {
                ids.sort_unstable();
                ids.dedup();
                for id in ids {
                    sources.entry(*id).or_default().push(index);
                }
            }
        }
        Self { nodes, sources }
    }

    fn facts<'a>(&'a self, rows: &'a [(Memory, f64)], node: NodeRid) -> impl Iterator<Item = &'a Memory> {
        self.sources.get(&node).into_iter().flatten().map(|&i| &rows[i].0)
    }
}

fn place_marker(word: &str) -> bool {
    matches!(
        word,
        "in" | "on"
            | "at"
            | "inside"
            | "under"
            | "near"
            | "behind"
            | "beside"
            | "above"
            | "below"
            | "beneath"
            | "by"
            | "within"
            | "from"
            | "outside"
    )
}

fn place_value(tokens: &[FtsToken]) -> bool {
    let first = tokens.iter().find(|t| !crate::model::feedback::STOP.contains(&t.text.as_str()));
    first.is_some_and(|t| {
        !t.text.starts_with(|c: char| c.is_ascii_digit())
            && !matches!(
                t.text.as_str(),
                "noon" | "midnight" | "time" | "advance" | "progress" | "somewhere" | "morning" | "evening" | "night" | "afternoon"
            )
            && super::super::temporal::weekday_of(&t.text).is_none()
            && super::super::temporal::month_of(&t.text).is_none()
    })
}

fn method_witness(text: &str, keys: &HashSet<String>, forms: &[String]) -> bool {
    text.split_inclusive(['.', '!', ';', '?', '？', '\n']).any(|s| {
        if !assertion(s) {
            return false;
        }
        let tokens = fts::unicode61(s);
        tokens.iter().enumerate().any(|(i, t)| {
            if i == 0 || i + 1 == tokens.len() || !matches!(t.text.as_str(), "through" | "via" | "using" | "by" | "on") {
                return false;
            }
            if !names_entity(&s[..t.start], forms) {
                return false;
            }
            let tail = &tokens[i + 1..];
            if !place_value(tail) {
                return false;
            }
            let before = terms(&s[..t.start]);
            let method = terms(&s[t.end..]);
            !method.is_subset(keys) && keys.iter().all(|k| anchor_has(&before, k))
        })
    })
}

fn located(text: &str, keys: &HashSet<String>, forms: &[String], destination: bool) -> bool {
    let sents: Vec<&str> = text
        .split_inclusive(['.', '!', ';', '?', '？', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let single = sents.iter().any(|&s| {
        if !assertion(s) {
            return false;
        }
        let tokens = fts::unicode61(s);
        tokens.iter().enumerate().any(|(i, t)| {
            if i == 0
                || i + 1 == tokens.len()
                || !(place_marker(&t.text) || destination && t.text == "to" && matches!(tokens[i + 1].text.as_str(), "the" | "a" | "an"))
            {
                return false;
            }
            // A name in an address or a later clause cannot bind the
            // preceding observation to the requested person.
            if !names_entity(&s[..t.start], forms) {
                return false;
            }
            let tail = &tokens[i + 1..];
            let Some(first) = tail.iter().find(|t| !crate::model::feedback::STOP.contains(&t.text.as_str())) else {
                return false;
            };
            if !place_value(tail) {
                return false;
            }
            // A location can follow the object or contain it as a
            // qualified place name. An unqualified repeat adds no fact.
            let before = terms(&s[..t.start]);
            let place = terms(&s[t.end..]);
            !place.is_subset(keys)
                && (keys.iter().all(|k| anchor_has(&before, k))
                    || (keys.iter().all(|k| anchor_has(&place, k)) && s[first.start..].starts_with(char::is_uppercase)))
        })
    });
    if single {
        return true;
    }
    // Two-sentence continuation for the same named entity ("X brings his own measurement sheets...
    // A blank set lives in the zip pocket of his broom bag."): require entity in sentence 1,
    // location + at least one key in sentence 2, and all keys covered across s0 + s1_before.
    if sents.len() == 2 && assertion(sents[0]) && assertion(sents[1]) && names_entity(sents[0], forms) {
        let s0_terms = terms(sents[0]);
        let s1 = sents[1];
        let tokens = fts::unicode61(s1);
        return tokens.iter().enumerate().any(|(i, t)| {
            if i == 0 || i + 1 == tokens.len() || !place_marker(&t.text) {
                return false;
            }
            let tail = &tokens[i + 1..];
            if !place_value(tail) {
                return false;
            }
            let s1_before = terms(&s1[..t.start]);
            let place = terms(&s1[t.end..]);
            let combined: HashSet<String> = s0_terms.union(&s1_before).cloned().collect();
            !place.is_subset(keys) && keys.iter().any(|k| anchor_has(&s1_before, k)) && keys.iter().all(|k| anchor_has(&combined, k))
        });
    }
    false
}

pub(super) fn select(
    txn: &dyn ReadTxn,
    privacy: &Privacy,
    query: &str,
    owner: NodeRid,
    names: &[String],
    rows: &[(Memory, f64)],
    mentions: &[Mention],
) -> Result<Option<Decision>, StoreError> {
    let Some(q) = request(query) else {
        return bridge::select_single_clause(txn, privacy, query, owner, names, rows, mentions);
    };
    let graph = Neighborhood::new(rows, mentions, privacy);
    let first = anchors(q.first, names);
    let delegation = open_delegation(&q);
    let handoff = handoff::Question::parse(q.first, names);
    let mut role = None;
    let mut authority = None;
    let mut competing = false;
    let mut asked = q.refers_back || q.two_places;
    let repeated = role_object(&q);
    let mut role_owner = None;
    asked |= repeated.is_some();
    let mut candidates = Vec::new();
    let mut ids = Vec::new();
    for anchor in graph.facts(rows, owner) {
        let words = terms(&anchor.text);
        if words.is_disjoint(&first) || !assertion(&anchor.text) || !names_entity(&anchor.text, names) {
            continue;
        }
        let bridges: Vec<_> = graph.nodes[&anchor.rid].iter().copied().filter(|id| *id != owner).collect();
        if bridges.is_empty() || bridges.len() > if handoff.is_some() { 8 } else { 6 } {
            continue;
        }
        ids.extend_from_slice(&bridges);
        candidates.push((anchor, words, bridges));
    }
    if ids.is_empty() {
        return Ok(asked.then_some(Decision::Abstain));
    }
    // At most eight bridge nodes per eligible anchor, one batch read.
    ids.sort_unstable();
    ids.dedup();
    let nodes: HashMap<_, Vec<_>> = txn
        .nodes(&ids)?
        .into_iter()
        .map(|node| (node.rid, std::iter::once(node.name).chain(node.aliases).collect()))
        .collect();
    let mut found = None;
    let mut first_bridge = None;
    for (anchor, words, bridges) in candidates {
        for id in &bridges {
            let Some(forms) = nodes.get(id) else { continue };
            let explicit = names_entity(q.second, forms);
            if q.two_places && (!explicit || !names_entity(q.first, forms)) {
                continue;
            }
            let implicit = q.implicit
                && !explicit
                && first.intersection(&words).count() >= 2
                && !fts::unicode61(q.second)
                    .iter()
                    .skip(1)
                    .any(|t| q.second[t.start..].starts_with(char::is_uppercase));
            if !explicit && (!(q.refers_back || implicit) || handoff.is_none() && bridges.len() > 6) {
                continue;
            }
            asked = true;
            if !names_entity(&anchor.text, forms) {
                continue;
            }
            if let Some(handoff) = &handoff {
                if !handoff.binds(&anchor.text, forms) {
                    continue;
                }
                if first_bridge.replace(*id).is_some_and(|earlier| earlier != *id) {
                    return Ok(Some(Decision::Abstain));
                }
            }
            if delegation {
                if bridges.len() != 1 || first.is_empty() || !first.is_subset(&words) || !assigned_role(&anchor.text, forms, &first) {
                    continue;
                }
                if role.replace(anchor.rid).is_some_and(|earlier| earlier != anchor.rid) {
                    return Ok(Some(Decision::Abstain));
                }
                for other in graph.facts(rows, *id) {
                    if other.rid != anchor.rid && other.text_hash != anchor.text_hash && authority_record(&other.text, forms) {
                        competing |= authority.replace(other.rid).is_some_and(|earlier| earlier != other.rid);
                    }
                }
                continue;
            }
            let keys = if let Some((role, object)) = &repeated {
                if bridges.len() != 1 || !fills_role(&anchor.text, forms, role, &first) {
                    continue;
                }
                if role_owner.replace(*id).is_some_and(|earlier| earlier != *id) {
                    return Ok(Some(Decision::Abstain));
                }
                object.clone()
            } else {
                target(&q, names, forms, &first, &words)
            };
            if keys.is_empty()
                || implicit && repeated.is_none() && !q.object && keys.len() < 2
                || q.two_places && !located(&anchor.text, &keys, forms, true)
            {
                continue;
            }
            for other in graph.facts(rows, *id).filter(|m| {
                m.rid != anchor.rid
                    && m.text_hash != anchor.text_hash
                    && m.supersedes != Some(anchor.rid)
                    && anchor.supersedes != Some(m.rid)
            }) {
                let supported = if q.object {
                    answers_object(q.second, forms, &other.text)
                } else if q.method {
                    method_witness(&other.text, &keys, forms)
                } else {
                    handoff
                        .as_ref()
                        .and_then(|h| h.placement(q.second, &other.text, forms))
                        .unwrap_or_else(|| located(&other.text, &keys, forms, false))
                };
                if !supported {
                    continue;
                }
                let pair = (*id, [anchor.rid, other.rid]);
                if found.is_some_and(|p| p != pair) {
                    return Ok(Some(Decision::Abstain));
                }
                found = Some(pair);
            }
        }
    }
    if let Some(anchor) = role {
        return Ok(Some(Decision::RoleContext {
            anchor,
            credential: if competing { None } else { authority },
        }));
    }
    Ok(asked.then(|| found.map_or(Decision::Abstain, |(_, pair)| Decision::Linked(pair))))
}
