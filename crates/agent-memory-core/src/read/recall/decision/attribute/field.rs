//! A record may be requested by field label, with its owner supplied in
//! a topic phrase or a relative clause. Preserve the full field name.
use super::{
    auxiliary, content, finish, fts, modifier, observation, preposition, query_terms, reporting, FtsToken, HashSet, Question, Value,
};

fn field(owner: &[FtsToken], label: &[FtsToken], topic: &HashSet<String>) -> Option<Question> {
    if owner.is_empty()
        || label.is_empty()
        || owner.len() > 10
        || label.len() > 8
        || owner.iter().chain(label).any(|w| {
            preposition(&w.text)
                || auxiliary(&w.text)
                || reporting(&w.text)
                || matches!(
                    w.text.as_str(),
                    "and" | "or" | "that" | "which" | "who" | "whose" | "where" | "why" | "when" | "how"
                )
        })
        || !owner.iter().any(|w| content(&w.text))
    {
        return None;
    }
    let exact = label.iter().any(|w| matches!(w.text.as_str(), "exact" | "exactly"));
    finish(query_terms(label, topic), query_terms(owner, topic), Value::Open, exact)
}

pub(super) fn parse(query: &str, topic: &HashSet<String>) -> Option<Question> {
    let t = fts::unicode61(query);
    if t.len() > 36
        || t.iter()
            .any(|w| observation::denied(&w.text) || matches!(w.text.as_str(), "if" | "unless" | "might" | "should" | "would"))
    {
        return None;
    }
    let first = &t.first()?.text;
    let verb = t.iter().position(|w| reporting(&w.text))?;
    let prep = &t.get(verb + 1)?.text;
    let rest = &t[verb + 2..];
    if matches!(first.as_str(), "on" | "for" | "about" | "regarding" | "in") {
        let ask = t[..verb].iter().position(|t| matches!(t.text.as_str(), "what" | "which"))?;
        if ask <= 1
            || !matches!(prep.as_str(), "under" | "as" | "for" | "in" | "by")
            || !t[ask + 1..verb]
                .iter()
                .all(|w| super::copula(&w.text) || modifier(&w.text) || matches!(w.text.as_str(), "s" | "value" | "information"))
        {
            return None;
        }
        return field(&t[1..ask], rest, topic);
    }
    // A reduced relative clause has a generic reporter. A named
    // reporter would introduce an additional, unresolved role.
    if !matches!(first.as_str(), "what" | "which" | "can" | "could" | "please")
        || !matches!(prep.as_str(), "for" | "on" | "about" | "of")
        || verb < 3
        || !matches!(t[verb - 1].text.as_str(), "they" | "we" | "you")
    {
        return None;
    }
    let start = t[..verb - 1].iter().rposition(|w| w.text == "the")? + 1;
    let mut end = verb - 1;
    if t[end - 1].text == "that" {
        end -= 1;
    }
    field(rest, t.get(start..end)?, topic)
}
