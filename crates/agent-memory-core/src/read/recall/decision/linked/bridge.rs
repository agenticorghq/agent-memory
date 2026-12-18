//! Single-clause embedded multi-hop bridge verification over already-eligible facts.
//!
//! Resolves queries where the bridge entity `B` is described indirectly via a
//! relative clause or role phrase bound to `owner` (e.g. "Where does the person
//! Ewan Calder put in charge of the stage snow store it?", "Where should Mara
//! Ellison pick up the cart set aside for her playback session?", "Where will
//! Benji Calder be mixing his next batch of slip?").
//!
//! Strictly requires:
//! - Both `M0` (owner -> bridge) and `M1` (bridge -> answer) are eligible `Kind::Fact` rows
//!   in the authorized retrieval shortlist connected via `mentions`.
//! - `B` is NOT already named in `query`, and `M0` shares `>= 2` non-owner content terms
//!   with `query` without sibling conflicts.
//! - `M1` names `B`, is affirmative, does not repeat `M0`, and fills the query's requested
//!   slot (`where`/`which <place|shop|entrance>`/`what <number|object>`).
//! - Unique `(B, M0, M1)` solution; any ambiguity returns `None`.

use std::collections::HashMap;

use super::{
    anchors, assertion, fts, names_entity, place_marker, place_value, terms, Decision, HashSet, Memory, Mention, Neighborhood, NodeRid,
    ReadTxn, StoreError,
};
use crate::read::privacy::Privacy;
use crate::read::recall::decision::lexicon::semantic as lex;

fn word_matches_set(raw: &str, stem: &str, text_raw: &[String], text_stems: &HashSet<String>) -> bool {
    text_stems.contains(stem)
        || (raw.len() >= 3
            && text_raw
                .iter()
                .any(|w| w.len() >= 3 && lex::related(raw, w) && !lex::siblings_conflict(raw, w)))
}

fn has_conflict(q_raw: &[String], text_raw: &[String]) -> bool {
    q_raw.iter().any(|q| {
        q.len() >= 3 && !text_raw.iter().any(|e| e == q || lex::related(q, e)) && text_raw.iter().any(|e| lex::siblings_conflict(q, e))
    })
}

/// Permissive assertion check for `M0` when the query itself asks a future `"will"` question
/// (e.g. `"Where will Benji Calder be mixing his next batch of slip?"` ↔ `"Benji Calder plans to mix..."`).
fn anchor_assertion(text: &str, future_query: bool) -> bool {
    if assertion(text) {
        return true;
    }
    if !future_query || text.contains(['?', '？', '"', '“', '”', '‘', '«', '»', '`']) {
        return false;
    }
    let words = fts::unicode61(text);
    !words.iter().any(|t| {
        matches!(
            t.text.as_str(),
            "not" | "never" | "no" | "cannot" | "without" | "neither" | "might" | "maybe" | "if" | "unless"
        )
    }) && words
        .iter()
        .any(|t| matches!(t.text.as_str(), "plans" | "plan" | "will" | "intends" | "scheduled"))
}

fn has_phone_or_code(text: &str) -> bool {
    text.as_bytes().iter().filter(|b| b.is_ascii_digit()).count() >= 4
}

fn answers_second_leg(
    query: &str,
    q_tokens: &[fts::FtsToken],
    m0_stems: &HashSet<String>,
    m1: &str,
    bridge_forms: &[String],
    owner_names: &[String],
) -> bool {
    if !assertion(m1) || !names_entity(m1, bridge_forms) {
        return false;
    }
    let first = q_tokens.first().map(|t| t.text.as_str()).unwrap_or("");
    let asks_place = first == "where"
        || (matches!(first, "which" | "what")
            && q_tokens.get(1).is_some_and(|t| {
                matches!(
                    t.text.as_str(),
                    "entrance"
                        | "shop"
                        | "store"
                        | "room"
                        | "hall"
                        | "place"
                        | "building"
                        | "shelf"
                        | "drawer"
                        | "cabinet"
                        | "location"
                        | "site"
                        | "table"
                )
            }));
    let asks_number = q_tokens
        .iter()
        .any(|t| matches!(t.text.as_str(), "number" | "phone" | "mobile" | "contact" | "code"));

    let m1_tokens = fts::unicode61(m1);
    let m1_raw: Vec<String> = m1_tokens.iter().map(|t| t.text.clone()).collect();
    let m1_stems = terms(m1);

    let q_keys = anchors(query, owner_names);
    let bridge_stems: HashSet<String> = bridge_forms.iter().flat_map(|f| fts::terms(f)).collect();

    // Non-M0 query terms (words in the outer question slot not already absorbed by M0,
    // excluding generic bridge/role nouns and queried place-class heads like "shop"/"entrance").
    let place_head = (asks_place && matches!(first, "which" | "what"))
        .then(|| q_tokens.get(1).map(|t| t.text.as_str()))
        .flatten();
    let outer_raw: Vec<String> = q_tokens
        .iter()
        .filter(|t| {
            let s = fts::stem(&t.text);
            q_keys.contains(&s)
                && !m0_stems.contains(&s)
                && place_head != Some(t.text.as_str())
                && !matches!(
                    t.text.as_str(),
                    "person"
                        | "charge"
                        | "assigned"
                        | "nominated"
                        | "put"
                        | "set"
                        | "aside"
                        | "booked"
                        | "reserved"
                        | "pick"
                        | "up"
                        | "temporary"
                        | "will"
                        | "should"
                        | "can"
                        | "use"
                        | "drop"
                        | "off"
                        | "meals"
                        | "order"
                        | "store"
                )
        })
        .map(|t| t.text.clone())
        .collect();

    if asks_number {
        return has_phone_or_code(m1)
            && m1_tokens
                .iter()
                .any(|t| matches!(t.text.as_str(), "phone" | "mobile" | "number" | "reached" | "call" | "extension"));
    }

    if asks_place {
        let has_loc = m1.split_inclusive(['.', '!', ';', '\n']).any(|s| {
            let ts = fts::unicode61(s);
            ts.iter()
                .enumerate()
                .any(|(i, t)| i > 0 && i + 1 < ts.len() && (place_marker(&t.text) || t.text == "from") && place_value(&ts[i + 1..]))
        });
        if !has_loc {
            return false;
        }
        // Require either a bridge-anchored location statement (where bridge is subject/object of M1
        // and M1 introduces a concrete location not already in M0) plus either:
        // - M1 matches every remaining outer content word (like "key" or "entrance" or "drivetrain"), OR
        // - M1 directly gives the location of the bridge object itself (cart/table/trailer) or storage verb!
        let outer_matched = outer_raw
            .iter()
            .filter(|w| word_matches_set(w, &fts::stem(w), &m1_raw, &m1_stems))
            .count();
        let bridge_is_located_object = bridge_stems.iter().any(|bs| q_keys.contains(bs) || m0_stems.contains(bs))
            && m1_tokens.iter().any(|t| {
                matches!(
                    t.text.as_str(),
                    "is" | "are" | "kept" | "stored" | "located" | "sits" | "stands" | "stores" | "keeps" | "orders" | "use" | "told"
                )
            });
        return (!outer_raw.is_empty() && outer_matched * 2 >= outer_raw.len()) || (outer_raw.is_empty() && bridge_is_located_object);
    }

    // "What does the kit Anika Desai reserved for the floodplain visit use to keep sample bottles in place?"
    if matches!(first, "what" | "which") && !outer_raw.is_empty() {
        let outer_hits = outer_raw
            .iter()
            .filter(|w| word_matches_set(w, &fts::stem(w), &m1_raw, &m1_stems))
            .count();
        let new_content = m1_stems
            .iter()
            .filter(|w| !q_keys.contains(*w) && !bridge_stems.contains(*w) && !m0_stems.contains(*w))
            .count();
        return outer_hits >= 2 && outer_hits * 2 >= outer_raw.len() && new_content >= 2;
    }

    false
}

/// Checks whether a single-clause query describes an indirect bridge hop (embedded relative
/// clause, delegated person/role, or named equipment/venue resolved via a second fact).
fn has_bridge_cue(query: &str, tokens: &[fts::FtsToken], owner_names: &[String]) -> bool {
    let first = tokens.first().map(|t| t.text.as_str()).unwrap_or("");
    if !matches!(first, "where" | "which" | "what") {
        return false;
    }
    if tokens
        .iter()
        .any(|t| matches!(t.text.as_str(), "not" | "never" | "without" | "neither" | "if" | "unless"))
    {
        return false;
    }
    // Cue 1: explicit delegated-person / relative-role construction
    if tokens.windows(2).any(|w| {
        matches!(
            (w[0].text.as_str(), w[1].text.as_str()),
            (
                "the",
                "person" | "captain" | "lead" | "coordinator" | "analyst" | "volunteer" | "crew"
            ) | ("put", "in")
                | ("in", "charge")
                | ("set", "aside")
        )
    }) || tokens.iter().any(|t| {
        matches!(
            t.text.as_str(),
            "assigned" | "nominated" | "reserved" | "booked" | "delegated" | "picked"
        )
    }) {
        return true;
    }
    // Cue 2: future-tense "Where will <owner> <V> <Obj>?" (where M0 names the planned table/station/venue)
    if first == "where" && tokens.get(1).is_some_and(|t| t.text == "will") {
        return owner_names.iter().any(|n| names_entity(query, std::slice::from_ref(n)));
    }
    false
}

pub(super) fn select_single_clause(
    txn: &dyn ReadTxn,
    privacy: &Privacy,
    query: &str,
    owner: NodeRid,
    names: &[String],
    rows: &[(Memory, f64)],
    mentions: &[Mention],
) -> Result<Option<Decision>, StoreError> {
    let q_tokens = fts::unicode61(query);
    if q_tokens.len() > 40 || !has_bridge_cue(query, &q_tokens, names) {
        return Ok(None);
    }
    let future_query = q_tokens.iter().any(|t| t.text == "will");
    let graph = Neighborhood::new(rows, mentions, privacy);
    let q_keys = anchors(query, names);
    if q_keys.len() < 2 {
        return Ok(None);
    }
    let q_raw: Vec<String> = q_tokens
        .iter()
        .filter(|t| q_keys.contains(&fts::stem(&t.text)))
        .map(|t| t.text.clone())
        .collect();

    let mut candidates = Vec::new();
    let mut ids = Vec::new();
    for anchor in graph.facts(rows, owner) {
        if !anchor_assertion(&anchor.text, future_query) || !names_entity(&anchor.text, names) {
            continue;
        }
        let a_tokens = fts::unicode61(&anchor.text);
        let a_raw: Vec<String> = a_tokens.iter().map(|t| t.text.clone()).collect();
        let a_stems = terms(&anchor.text);
        if has_conflict(&q_raw, &a_raw) {
            continue;
        }
        let overlap = q_raw
            .iter()
            .filter(|w| word_matches_set(w, &fts::stem(w), &a_raw, &a_stems))
            .count();
        if overlap < 2 {
            continue;
        }
        let bridges: Vec<_> = graph.nodes[&anchor.rid].iter().copied().filter(|id| *id != owner).collect();
        if bridges.is_empty() || bridges.len() > 6 {
            continue;
        }
        ids.extend_from_slice(&bridges);
        candidates.push((anchor, a_stems, bridges));
    }
    if ids.is_empty() {
        return Ok(None);
    }
    ids.sort_unstable();
    ids.dedup();
    let nodes: HashMap<_, Vec<_>> = txn
        .nodes(&ids)?
        .into_iter()
        .map(|node| (node.rid, std::iter::once(node.name).chain(node.aliases).collect()))
        .collect();

    let mut found: Option<(NodeRid, [crate::model::memory::MemRid; 2])> = None;
    for (anchor, a_stems, bridges) in candidates {
        for id in bridges {
            let Some(forms) = nodes.get(&id) else { continue };
            // The bridge must be named in M0 and NOT already explicitly named in the query.
            if !names_entity(&anchor.text, forms) || names_entity(query, forms) {
                continue;
            }
            for other in graph.facts(rows, id).filter(|m| {
                m.rid != anchor.rid
                    && m.text_hash != anchor.text_hash
                    && m.supersedes != Some(anchor.rid)
                    && anchor.supersedes != Some(m.rid)
            }) {
                if !answers_second_leg(query, &q_tokens, &a_stems, &other.text, forms, names) {
                    continue;
                }
                let pair = (id, [anchor.rid, other.rid]);
                if found.is_some_and(|p| p != pair) {
                    return Ok(None);
                }
                found = Some(pair);
            }
        }
    }
    Ok(found.map(|(_, pair)| Decision::Linked(pair)))
}
