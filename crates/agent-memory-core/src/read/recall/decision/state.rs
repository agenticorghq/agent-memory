//! Interpret a directed state assertion only within the caller's filtered
//! snapshot. Never use the current node projection as historical evidence.

use super::{fts, predicates, HashSet, MemRid, Memory, NodeRid};

fn relation(query: &str) -> Option<&'static str> {
    let tokens = fts::unicode61(query);
    let words: Vec<_> = tokens.iter().map(|t| t.text.as_str()).collect();
    let at = words
        .iter()
        .position(|w| matches!(*w, "where" | "what" | "which" | "who" | "identify" | "name" | "give"))?;
    let q = &words[at..];
    // A fronted field label can be the only indication of the requested
    // relation. Keep its qualifications as well as the field itself.
    let field = at > 0
        && matches!(words[0], "under" | "regarding" | "about" | "for" | "in" | "on")
        && query[..tokens[at].start].trim_end().ends_with([',', ':'])
        && matches!(q.first(), Some(&("what" | "which" | "where")));
    let scope = if field { &words[..] } else { q };
    let any = |terms: &[&str]| scope.iter().any(|w| terms.contains(w));
    // A qualified request for part of an address, an employment date, or
    // somebody else's state cannot be proved by the bare endpoint.
    if any(&[
        "why", "when", "before", "after", "since", "until", "previous", "former", "formerly", "street", "postal", "zip", "postcode",
        "code", "number", "how", "whose", "or", "and",
    ]) {
        return None;
    }
    let place = q[0] == "where"
        || q.get(1)
            .is_some_and(|w| matches!(*w, "town" | "city" | "village" | "municipality" | "place" | "location" | "locality"));
    let residential = any(&[
        "live",
        "lives",
        "living",
        "lived",
        "reside",
        "resides",
        "residing",
        "resident",
        "residential",
        "residence",
        "home",
    ]);
    let employment = any(&["employer", "employs", "work", "works", "worked", "working", "workplace", "employed"]);
    if residential && employment {
        return None;
    }
    if residential && (place || any(&["residence", "where"]) || q.windows(2).any(|p| p == ["home", "address"])) {
        return Some("LIVES_IN");
    }
    if !place
        && q[0] != "who"
        && (any(&["job", "occupation", "profession", "role"])
            || q.windows(2)
                .any(|p| p == ["work", "as"] || p == ["for", "work"] && q.contains(&"do")))
    {
        return Some("WORKS_AS");
    }
    if employment
        && (place || q[0] == "who" && any(&["for", "employer", "employs"]) || any(&["employer", "company", "organization", "workplace"]))
    {
        return Some("WORKS_AT");
    }
    if place && any(&["located", "situated", "location"]) {
        return Some("LOCATED_IN");
    }
    None
}

/// A short "who/what <relation> <object>" question requests incoming
/// edges. Match the complete predicate and object on a single assertion.
/// The gist can use a different inflection from the stored relation.
pub(super) fn incoming(query: &str, rows: &[(Memory, f64)], named: &[NodeRid], requested: &[String]) -> Option<Vec<MemRid>> {
    use crate::text::name_key;
    let (word, body) = query.trim().trim_end_matches(['?', '？', '.']).split_once(char::is_whitespace)?;
    if !word.eq_ignore_ascii_case("who") && !word.eq_ignore_ascii_case("what") {
        return None;
    }
    let body = name_key(body);
    let mut ids = Vec::new();
    for (m, _) in rows {
        let Some(t) = &m.triple else { continue };
        if !named.is_empty() && !m.object_rid.is_some_and(|id| named.contains(&id))
            || named.is_empty() && !requested.is_empty() && !requested.iter().any(|s| name_key(s) == name_key(&t.object))
        {
            continue;
        }
        let relation = name_key(predicates::canonical(&t.predicate));
        let Some(object) = body.strip_prefix(&relation).and_then(|s| s.strip_prefix('_')) else {
            continue;
        };
        if !object.is_empty() && object == name_key(&t.object) {
            ids.push(m.rid);
        }
    }
    (!ids.is_empty()).then_some(ids)
}

/// Return only assertions directed *from* this subject. A mention, a
/// graph neighbour or a similarly named object is not interchangeable.
pub(super) fn select(query: &str, rows: &[(Memory, f64)], named: &[NodeRid], pending: &HashSet<MemRid>) -> Option<Vec<MemRid>> {
    let predicate = relation(query)?;
    let mut ids = Vec::new();
    for (m, _) in rows {
        let Some(t) = &m.triple else { continue };
        if predicates::canonical(&t.predicate) != predicate {
            continue;
        }
        let subject = m.subject_rid.is_some_and(|s| named == [s]) || pending.contains(&m.rid);
        if subject {
            ids.push(m.rid);
        }
    }
    // If the only available evidence consists of directed claims,
    // a different relation or a reversed endpoint cannot answer this.
    (!ids.is_empty() || !rows.is_empty() && rows.iter().all(|(m, _)| m.triple.is_some())).then_some(ids)
}

#[cfg(test)]
mod tests {
    use super::relation;
    #[test]
    fn distinguishes_subject_roles_and_narrower_requested_properties() {
        assert_eq!(relation("Where does Neve live?"), Some("LIVES_IN"));
        assert_eq!(relation("What city is Neve resident in?"), Some("LIVES_IN"));
        assert_eq!(relation("Under residence on Neve's form, what should I write?"), Some("LIVES_IN"));
        assert_eq!(relation("Under previous residence, what should I enter?"), None);
        assert_eq!(relation("Under residence, what is the postal code?"), None);
        assert_eq!(relation("Where does Neve work?"), Some("WORKS_AT"));
        assert_eq!(relation("What is Neve's occupation?"), Some("WORKS_AS"));
        assert_eq!(relation("Where is the tower located?"), Some("LOCATED_IN"));
        for q in [
            "What is the street number of Neve's home?",
            "When did Neve move home?",
            "What does Neve's home cost?",
            "Where did Neve work before changing jobs?",
            "What was Neve's previous employer?",
            "Where is the key?",
        ] {
            assert_eq!(relation(q), None, "{q}");
        }
    }
}
