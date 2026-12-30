//! The sentences that the answer to a permanent delete quotes (`forget`, `forget_said`), found again in a stored message.

use std::ops::Range;

use crate::pipeline::listen::parts;
use crate::sanitize::FENCE_CLOSE;

/// How such an answer names background learning as a source, alone and next to a message.
pub(super) const LEARNED: &str = "a learned memory";
pub(super) const LEARNED_TOO: &str = ", and a learned memory";
/// Its warnings, and the one that any write can have after them.
pub(super) const REWORDED_DELETED: &str = "reworded_deleted";
pub(super) const REWORDED_UNCHECKED: &str = "reworded_unchecked";
pub(super) const SAID_ELSEWHERE: &str = "said_elsewhere";
const WARNINGS: [&str; 4] = [REWORDED_DELETED, REWORDED_UNCHECKED, SAID_ELSEWHERE, "pipeline_backlog"];

/// The sentences in a text that stand behind their source, as the answer to a permanent delete shows them: "user, 2026-03-01,
/// e-5b0c9d1e2f: She starts in May." Such an answer is captured with the conversation. Its line is no other place where
/// somebody said it. A harness may store it as JSON, with `\n` between the lines or each in a string of its own.
pub(super) fn quoted_in_answer(text: &str) -> Vec<Range<usize>> {
    // "e-5b0c9d1e2f" after a day, or "m-5b0c9d1e2f", and nothing that only ends like that ("item-1735600000").
    let is_source = |source: &str| {
        let Some((before, r#ref)) = source.len().checked_sub(12).and_then(|at| source.split_at_checked(at)) else {
            return false;
        };
        let of = |kind| r#ref.strip_prefix(kind).is_some_and(|id| id.bytes().all(|b| b.is_ascii_hexdigit()));
        let day = || {
            let day = before.strip_suffix(", ").and_then(|b| b.get(b.len().checked_sub(10)?..));
            day.is_some_and(|d| {
                d.bytes()
                    .enumerate()
                    .all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() })
            })
        };
        let alone = !before.ends_with(|c: char| c.is_alphanumeric() || c == '-' || c == '_');
        of("m-") && alone || of("e-") && day()
    };
    let mut out: Vec<Range<usize>> = vec![];
    for (at, colon) in text.match_indices(": ") {
        let (source, from) = (&text[..at], at + colon.len());
        let source = source.strip_suffix(LEARNED_TOO).unwrap_or(source);
        if out.last().is_some_and(|last| from < last.end) || !(source.ends_with(LEARNED) || is_source(source)) {
            continue;
        }
        let rest = &text[from..];
        let end = rest
            .match_indices(['\n', '\\', '"'])
            .map(|(at, _)| at)
            .find(|&at| ends_line(&rest[at..]));
        let mut line = rest[..end.unwrap_or(rest.len())].trim_end().trim_end_matches('\\');
        while let Some(shorter) = line.strip_suffix("\\r") {
            line = shorter.trim_end_matches('\\');
        }
        out.extend(parts(line).into_iter().map(|p| from + p.start..from + p.end));
    }
    out
}

/// Whether a line of an answer ends here: at a line break, at one written as `\n` with the next line of the answer after it,
/// or at the end of a string with the next warning or the end of the list after it. Not in `C:\new` or `"user_id", "name"`.
fn ends_line(rest: &str) -> bool {
    if let Some(next) = rest.strip_prefix("\\n") {
        // A stored message has the fence in pieces ("MEMORY>> >").
        return ["- ", "* ", FENCE_CLOSE.trim_end_matches('>')]
            .iter()
            .any(|line| next.starts_with(line));
    }
    let Some(next) = rest.strip_prefix('"').map(skip_space) else {
        return rest.starts_with('\n');
    };
    if let Some(next) = next.strip_prefix(',').map(skip_space).and_then(|n| n.strip_prefix('"')) {
        return WARNINGS.iter().any(|code| next.starts_with(code));
    }
    next.strip_prefix(']').map(skip_space).is_some_and(|next| {
        let field = next.strip_prefix(',').map(skip_space).is_some_and(|n| n.starts_with('"'));
        next.is_empty() || next.starts_with(['}', '"']) || field
    })
}

/// Without spaces, line breaks and the backslashes of a string in a string.
fn skip_space(mut text: &str) -> &str {
    loop {
        let next = text.trim_start();
        let next = ["\\n", "\\r", "\\"].iter().find_map(|s| next.strip_prefix(s)).unwrap_or(next);
        if next.len() == text.len() {
            return text;
        }
        text = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lines_of_an_answer_are_recognized() {
        let answer =
            "these went:\n- user, 2026-03-01, e-5b0c9d1e2f: Livia is a pupil. She likes it: a lot.\n- a learned memory: It is blue.\n\
                      * Dr. Falcão, 2026-03-01, e-5b0c9d1e2f, and a learned memory: Noted: ok.\n- m-5b0c9d1e2f: Buy milk.\nMEMORY>>>";
        let said = |text: &str| quoted_in_answer(text).into_iter().map(|p| text[p].to_string()).collect::<Vec<_>>();
        let expected = [
            "Livia is a pupil.",
            "She likes it: a lot.",
            "It is blue.",
            "Noted: ok.",
            "Buy milk.",
        ];
        assert_eq!(said(answer), expected);
        assert_eq!(said(&answer.replace('\n', "\\n")), expected, "as JSON");
        let list = r#"["said_elsewhere: user, 2026-03-01, e-5b0c9d1e2f: It is blue.","said_elsewhere: m-5b0c9d1e2f"]"#;
        assert_eq!(said(list), ["It is blue."], "warnings");
        assert_eq!(said(&list.replace("\",\"", "\", \"")), ["It is blue."]);
        assert_eq!(said(&list.replace('"', "\\\"")), ["It is blue."], "a list in a string");
        assert_eq!(
            said("e, 2026-03-01, e-5b0c9d1e2f: It is blue.\\r\\n- m-5b0c9d1e2f: Ok."),
            ["It is blue.", "Ok."]
        );
        let signs = "The signs say \"open\", \"closed\",\"late\" or \"no\".";
        let fields = r#"The fields are "user_id", "max_tokens" and ["dry_run"] in C:\new\nginx."#;
        for kept in [signs, fields] {
            let text = format!("- m-5b0c9d1e2f: {kept}\nMEMORY>>>");
            assert_eq!(said(&text), [kept]);
            let json = text.replace('\n', "\\n").replace(">>>", ">> >");
            assert_eq!(said(&json), [kept], "as JSON");
        }
        for end in [
            "\"],\"revision\":7}",
            "\" ] }",
            "\"]",
            "\",\n  \"reworded_unchecked\"]",
            "\\\",\\n  \\\"pipeline_backlog\\\"]",
        ] {
            let list = format!("[\"said_elsewhere: user, 2026-03-01, e-5b0c9d1e2f: It is blue.{end}");
            assert_eq!(said(&list), ["It is blue."], "{list}");
        }
        assert_eq!(
            said("- m-5b0c9d1e2f: She said \"no\", and left.\r\nOk."),
            ["She said \"no\", and left."]
        );
        for other in [
            "The code: €123456789: yes",
            "I said “hello you: x",
            "他说今天开会: 好",
            "🅱️🅱️🅱️: x",
            "Noted: Livia is a pupil.",
            "See e-5b0c9d1e: it is blue.",
            "é: 5b0c9d1e2f: no",
            ": ",
            "m-5b0c9d1e2f:",
        ] {
            assert!(said(other).is_empty(), "{other}");
        }
    }
}
