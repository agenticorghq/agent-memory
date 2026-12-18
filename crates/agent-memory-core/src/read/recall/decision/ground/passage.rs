//! Retry single-source proof on complete sentences that did not fit in
//! the default gist. Never reinterpret the clipped end as a full value.

use super::{learned, spans, Memory, Proof, Question, GIST_MAX};
use crate::read::recall::decision::{passage_window, MemRid};

pub(in crate::read::recall::decision) fn beyond_prefix(query: &str, names: &[String], rows: &[&Memory]) -> Vec<(MemRid, String)> {
    let long = rows.iter().filter(|m| m.text.len() > GIST_MAX);
    if long.clone().next().is_none() {
        return Vec::new();
    }
    let Some(proof) = Proof::parse(query, names) else {
        return Vec::new();
    };
    if matches!(proof.question, Question::Label) {
        return Vec::new();
    }
    long.filter_map(|m| passage(&proof, &m.text).map(|s| (m.rid, s.to_owned())))
        .take(3)
        .collect()
}

fn passage<'a>(proof: &Proof<'_>, text: &'a str) -> Option<&'a str> {
    let window = passage_window(text);
    spans(window).find_map(|(offset, stop, end)| {
        if matches!(end, Some('?' | '？')) || (end.is_none() && text.len() != window.len()) {
            return None;
        }
        let finish = stop + end.map_or(0, char::len_utf8);
        if finish <= GIST_MAX {
            return None;
        }
        let span = window[offset..finish].trim();
        (span.len() <= GIST_MAX && proof.supports(span, None, Some(learned::symbolic))).then_some(span)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_complete_answer_in_the_window_can_be_quoted() {
        let q = Proof::parse("Where did Ana put the blue bowl?", &["Ana".to_string()]).unwrap();
        let prefix = "A quiet day. ".repeat(35);
        let answer = "Ana put the blue bowl on the oak shelf.";
        assert_eq!(passage(&q, &format!("{prefix}{answer}")), Some(answer));
        for other in [
            "Ana put the red bowl on the oak shelf.",
            "Ana put the blue bowl on the shelf?",
            "Pia put the blue bowl on the shelf.",
        ] {
            assert_eq!(passage(&q, &format!("{prefix}{other}")), None);
        }
        let cutoff = format!("{}.{answer}🕊", "a".repeat(4095 - answer.len()));
        assert_eq!(passage(&q, &cutoff), Some(answer));
        assert_eq!(passage(&q, &format!("more {cutoff}")), None);
    }
}
