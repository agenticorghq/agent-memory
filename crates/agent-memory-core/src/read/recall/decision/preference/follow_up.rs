//! A short follow-up may refer to a single explicit addressee from
//! the setup. Keep the requested activity when resolving the pronoun.

use super::{anchors, fts, inverted, Decision, HashSet, Kind, Memory, GIST_MAX};

pub(in crate::read::recall::decision) fn select(query: &str, owner: &str, rows: &[&Memory]) -> Option<Decision> {
    if query.len() > 384 {
        return None;
    }
    let (setup, ask) = query.split_once('.')?;
    let tokens = fts::unicode61(ask);
    let words: Vec<_> = tokens.iter().map(|t| t.text.as_str()).collect();
    let ["which" | "what", "channel" | "medium" | "method", "does" | "do", "he" | "she" | "they", "prefer", rest @ ..] = words.as_slice()
    else {
        return None;
    };
    if !matches!(rest, [] | ["we" | "i" | "you" | "to", "use"] | ["us" | "me", "to", "use"]) {
        return Some(Decision::Abstain);
    }
    let name: Vec<_> = fts::unicode61(owner).into_iter().map(|t| t.text).collect();
    let Some(topic) = topic(setup, &name) else {
        return Some(Decision::Abstain);
    };
    let ids: Vec<_> = rows
        .iter()
        .filter(|m| m.kind() == Kind::Preference && m.triple.is_none() && supports(&m.text, &name, &topic))
        .map(|m| m.rid)
        .collect();
    Some(if ids.len() == 1 {
        Decision::selected(ids, vec![])
    } else {
        Decision::Abstain
    })
}

fn topic(setup: &str, name: &[String]) -> Option<HashSet<String>> {
    let words = fts::unicode61(setup);
    if name.is_empty() || words.len() > 36 || setup.contains(['?', '!', ';', ':', ',']) {
        return None;
    }
    let (body, person) = words.split_at(words.len().checked_sub(name.len())?);
    let (prep, activity) = body.split_last()?;
    if !matches!(prep.text.as_str(), "with" | "for" | "to")
        || !person.iter().map(|w| &w.text).eq(name)
        || activity.iter().enumerate().any(|(i, w)| {
            inverted(&w.text)
                || matches!(w.text.as_str(), "if" | "and" | "or" | "but" | "unless" | "he" | "she" | "they")
                || setup[w.start..].starts_with(char::is_uppercase)
                    && (i > 0 || !matches!(w.text.as_str(), "a" | "an" | "the" | "we" | "i" | "our" | "my"))
        })
    {
        return None;
    }
    let mut keys = anchors(&setup[..prep.start], &[]);
    keys.remove(&fts::stem("need"));
    (keys.len() >= 2).then_some(keys)
}

fn supports(text: &str, name: &[String], topic: &HashSet<String>) -> bool {
    if text.len() > GIST_MAX || text.trim_end_matches(['.', '!']).contains(['?', '.', ';', '!', '？']) {
        return false;
    }
    // A fronted explanation can precede the request. Bind the actual
    // experiencer immediately before the predicate in the last clause.
    let clause = text.rsplit(',').next().unwrap_or_default();
    let tokens = fts::unicode61(clause);
    let mut slice: Vec<&str> = tokens.iter().map(|t| t.text.as_str()).collect();
    if slice.first().is_some_and(|w| matches!(*w, "so" | "and" | "but")) {
        slice.remove(0);
    }
    if slice.len() < name.len() || !slice[..name.len()].iter().copied().eq(name.iter().map(String::as_str)) {
        return false;
    }
    let words = &slice[name.len()..];
    let words = words.strip_prefix(&["now"]).unwrap_or(words);
    let rest = match words {
        ["prefer" | "prefers" | "requests" | "wants", rest @ ..] | ["asks", "for", rest @ ..] => rest,
        _ => return false,
    };
    rest.iter().any(|w| {
        matches!(
            *w,
            "email" | "phone" | "telephone" | "call" | "text" | "message" | "sms" | "mail" | "chat" | "video"
        )
    }) && !rest
        .iter()
        .any(|w| inverted(w) || matches!(*w, "except" | "only" | "if" | "might" | "may" | "or" | "instead" | "but"))
        && topic.is_subset(&anchors(clause, &[]))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_addressee_and_a_method_for_the_same_activity() {
        let name = ["lee".to_string(), "yu".to_string()];
        let keys = topic("A visit needs arranging with Lee Yu", &name).unwrap();
        assert!(supports("Lee Yu prefers a phone call when arranging a visit.", &name, &keys));
        assert!(supports(
            "Plans changed, Lee Yu now asks for visits to be arranged by email.",
            &name,
            &keys
        ));
        assert!(supports(
            "Calls interrupted the clinic's drop-in hours, so Lee Yu now asks for visits to be arranged by text message.",
            &name,
            &keys
        ));
        for other in [
            "Sol prefers email when arranging a visit with Lee Yu.",
            "Lee Yu prefers a call when arranging a pickup.",
            "Lee Yu prefers to arrange a visit on Monday.",
            "Lee Yu prefers not to arrange visits by phone.",
        ] {
            assert!(!supports(other, &name, &keys), "{other}");
        }
        assert!(topic("A visit needs arranging with Jo and Lee Yu", &name).is_none());
        assert!(topic("Jo will arrange a visit for Lee Yu", &name).is_none());
    }
}
