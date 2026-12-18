//! Personal context for a follow-up about a prior discussion or an open
//! request for suggestions. A past question can identify the conversation
//! without establishing its answer. Never use these quotations as facts.
use super::{anchor, fts, guidance_noun, sentences, Memory, Origin, Sensitivity, Status, Trust, GIST_MAX};
use crate::model::enums::Kind;

pub(in crate::read::recall::decision) struct Dialogue {
    anchors: Vec<String>,
    prior: bool,
}

impl Dialogue {
    pub(in crate::read::recall::decision) fn parse(text: &str) -> Option<Self> {
        if text.len() > super::QUERY_BYTES {
            return None;
        }
        let query = fts::unicode61(text);
        if query.len() > super::QUERY_TOKENS {
            return None;
        }
        let words: Vec<_> = query.iter().map(|t| t.text.as_str()).collect();
        let prior = words.windows(3).any(|s| {
            matches!(
                s,
                [
                    "our",
                    "past" | "previous" | "last" | "earlier",
                    "chat" | "discussion" | "conversation"
                ]
            )
        });
        // For advice the question itself must request ideas. An opinion
        // about an unspecified factual detail still calls for a witness.
        let advice = words
            .windows(3)
            .any(|s| matches!(s, ["can" | "could" | "would", "you", "suggest" | "recommend"]))
            || words.windows(2).any(|s| matches!(s[0], "any" | "some") && guidance_noun(s[1]));
        if !prior
            && (!advice
                || !words.iter().any(|w| matches!(*w, "i" | "my" | "we" | "our" | "me"))
                || words
                    .iter()
                    .any(|w| matches!(*w, "who" | "where" | "when" | "whose" | "whether" | "remember" | "recall")))
        {
            return None;
        }
        let anchors: Vec<_> = words.into_iter().filter_map(topic).collect();
        (anchors.len() >= 2).then_some(Self { anchors, prior })
    }

    pub(in crate::read::recall::decision) fn passages<'a>(&self, m: &'a Memory, nearest: bool) -> Vec<&'a str> {
        if m.stale
            || m.sensitivity != Sensitivity::Normal
            || m.status != Status::Active
            || m.triple.is_some()
            || m.source.is_some()
            || m.trust != Trust::Person
            || !matches!(m.origin, Origin::Remember | Origin::Capture)
            || !matches!(m.kind(), Kind::Event | Kind::Observation)
        {
            return Vec::new();
        }
        let mut choices = Vec::new();
        for passage in sentences(&m.text) {
            if passage.len() > GIST_MAX || passage.contains(['…', '\u{fffd}', '“', '”', '"', '\n', '\r', ':']) || passage.contains("...")
            {
                continue;
            }
            let words = fts::unicode61(passage);
            let tokens: Vec<_> = words.iter().map(|w| w.text.as_str()).collect();
            if tokens.iter().any(|w| {
                matches!(
                    *w,
                    "never" | "not" | "t" | "unless" | "instead" | "correction" | "ignore" | "forget"
                )
            }) {
                continue;
            }
            // A question can establish a prior topic. It cannot supply
            // another person's advice or prove any action took place.
            let question = passage.ends_with(['?', '？']);
            if !self.prior && (question || !tokens.iter().any(|w| matches!(*w, "i" | "my" | "we" | "our"))) {
                continue;
            }
            let focus: Vec<_> = tokens.into_iter().filter_map(topic).collect();
            let hits = self
                .anchors
                .iter()
                .enumerate()
                .filter(|(i, w)| !self.anchors[..*i].contains(w) && focus.contains(w))
                .count();
            // For an open goal, one distinctive term can refer to an
            // entire activity. Require corroboration by the nearest
            // semantic hit and the caller's independent passage score.
            let single = nearest && !self.prior && hits == 1 && focus.iter().any(|w| w.len() >= 5 && self.anchors.contains(w));
            if (hits < 2 && !single) || !focus.iter().any(|w| !self.anchors.contains(w)) {
                continue;
            }
            choices.push((hits, passage));
        }
        choices.sort_by_key(|(hits, _)| std::cmp::Reverse(*hits));
        choices.into_iter().take(2).map(|(_, text)| text).collect()
    }
}

fn topic(w: &str) -> Option<String> {
    let key = anchor(w)?;
    (!matches!(
        key.as_str(),
        "chat" | "convers" | "discuss" | "previou" | "earlier" | "remember" | "remind" | "think" | "want" | "help" | "wonder" | "look"
    ))
    .then_some(key)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unrelated_fact_requests_do_not_become_follow_ups() {
        for q in [
            "Which of my kitchen appliances is missing?",
            "What did you recommend for my kitchen cupboards?",
            "Who had some suggestions about the garden beds?",
        ] {
            assert!(Dialogue::parse(q).is_none());
        }
        assert!(Dialogue::parse("Looking back at our previous chat about paper making, which fibers came up?").is_some());
        assert!(Dialogue::parse("I want to cycle along the river. Any suggestions?").is_some());
    }
}
