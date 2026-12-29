//! `memory_forget` for both MCP servers (stdio and HTTP): it retracts, or deletes for good in two calls.
//!
//! A permanent delete can't be undone, and it also takes sentences out of the stored conversations that say the same in
//! other words, which can be another fact by mistake. So a call with `purge` only shows what would go, with a code. The
//! call that brings the code back looks again, and deletes unless something would go now that was not shown. Nothing is kept
//! between the two calls: the code has a short mark of every sentence that was shown.
//!
//! The delete itself searches once more. It can find a sentence that a busy server had no time for before, or that was
//! captured just now. Then the answer quotes it and says that it was not shown.

use std::collections::BTreeSet;

use crate::json::{self, quote};
use crate::mcp::{field, parse_json_string, parse_object_raw};

pub const NAME: &str = "memory_forget";

pub const DESCRIPTION: &str = "Retract wrong or outdated memories (can be undone on the command line). With `purge: true`, only when somebody asks for that, delete for good, also from the stored conversations. The first such call only shows what would go, with a `confirm` code. Read it, then call again with that code.";

pub const SCHEMA: &str = r#"{"type":"object","required":["refs"],"properties":{"refs":{"type":"array","items":{"type":"string"},"description":"One or more m-... refs"},"reason":{"type":"string"},"purge":{"type":"boolean","description":"Delete for good instead of retracting. There is no way back"},"confirm":{"type":"string","description":"The code from the first call with purge, which showed what would go. Only with it anything is deleted"}}}"#;

/// How a line starts that shows a memory which would go.
const MEMORY: &str = "- m-";

/// What is written before a line that the code has no mark of.
const NEW: &str = "new";
const UNSEEN: &str = "not shown before";

/// Handles one call. `send` passes the input of `Forget` to the daemon, as a dry run or for real, and returns the answer's
/// text, never as JSON, and whether it is an error; so does this.
pub fn call(args: &str, mut send: impl FnMut(&str, bool) -> (String, bool)) -> (String, bool) {
    let args = match Args::parse(args) {
        Ok(args) => args,
        Err(why) => return (format!("nothing was changed: {why}"), true),
    };
    if !args.purge {
        return send(&args.input, false);
    }
    let (shown, refused) = send(&args.input, true);
    if refused {
        let gone = !args.confirm.is_empty() && shown.contains("no memory with this ref");
        let gone = if gone {
            "\nAn earlier call with this code may have deleted it already."
        } else {
            ""
        };
        return (format!("NOTHING WAS DELETED. {}{gone}", shown.trim_end()), true);
    }
    if !shown.lines().any(|l| l.starts_with(MEMORY)) {
        return (
            "NOTHING WAS DELETED. This server is too old to show what would go. Update it first.".into(),
            true,
        );
    }
    let told: BTreeSet<&str> = args.confirm.split('-').collect();
    let marks = |line: &str| marks(line, &args.named);
    let is_new = |line: &str| marks(line).iter().any(|mark| !told.contains(mark.as_str()));
    let news = !args.confirm.is_empty() && shown.lines().any(is_new);
    let mark_new = |text: &str, note: &str| -> String {
        let mark = |line: &str| match line.strip_prefix("- ").filter(|_| is_new(line)) {
            Some(rest) => format!("- ({note}) {rest}\n"),
            None => format!("{line}\n"),
        };
        text.lines().map(mark).collect()
    };
    if !args.confirm.is_empty() && !news {
        let (done, refused) = send(&args.input, false);
        return (mark_new(&done, UNSEEN), refused);
    }
    let code: BTreeSet<String> = shown.lines().flat_map(marks).collect();
    let code = code.into_iter().collect::<Vec<_>>().join("-");
    let mut text = String::from(match news {
        true => "NOTHING WAS DELETED: the lines with (new) were not shown for that code.\n",
        false => "NOTHING IS DELETED YET. This is what a permanent delete would do. There is no way back.\n",
    });
    text.push_str(&if news { mark_new(&shown, NEW) } else { shown });
    text.push_str("If a sentence is another fact that should stay, save it with memory_remember after the delete.\n");
    if news {
        text.push_str("New lines that only talk about this delete are no reason to ask again.\n");
    }
    text.push_str(&format!(
        "To delete all of this, call {NAME} again with the same refs, purge: true and confirm: {}\n",
        quote(&code)
    ));
    (text, news)
}

/// The marks of a line that shows something that would go: 16 bits of a hash of what it says. Who said it and where doesn't
/// count, and neither does the ref of a memory that background learning made: the same sentence is often said and learned
/// again while the delete is talked about. A memory that the caller named has a second mark, with its ref. So the code of
/// Marta's "I prefer tea" doesn't delete Henrik's.
fn marks(line: &str, named: &[String]) -> Vec<String> {
    let Some(shown) = line.strip_prefix("- ") else { return vec![] };
    // A full id ends in the digits of the short ref.
    let named = |r#ref: &str| line.starts_with(MEMORY) && named.iter().any(|n| n.ends_with(&r#ref[2..]));
    let own = shown.split_once(": ").filter(|(r#ref, _)| named(r#ref)).map(|_| shown);
    let mark = |says: &str| {
        let hash = ring::digest::digest(&ring::digest::SHA256, says.as_bytes());
        hash.as_ref()[..2].iter().map(|b| format!("{b:02x}")).collect()
    };
    [Some(said(shown)), own].into_iter().flatten().map(mark).collect()
}

/// The sentence behind "user, 2026-03-01, e-5b0c9d1e2f: ", "a learned memory: " or "m-5b0c9d1e2f: ". When an answer of
/// this tool was captured, that sentence is such a line itself.
fn said(shown: &str) -> &str {
    let is_ref = |word: &str| {
        let digits = word.strip_prefix("e-").or(word.strip_prefix("m-"));
        digits.is_some_and(|d| d.len() == 10 && d.bytes().all(|b| b.is_ascii_hexdigit()))
    };
    let is_source = |by: &str| by.ends_with("a learned memory") || by.rsplit(' ').next().is_some_and(is_ref);
    let source = shown
        .match_indices(": ")
        .map(|(at, _)| shown.split_at(at))
        .find(|(by, _)| is_source(by));
    let sentence = source.map_or(shown, |(_, rest)| &rest[2..]);
    match sentence.strip_prefix("- ").or(sentence.strip_prefix("* ")) {
        Some(line) => said(line),
        None => sentence,
    }
}

struct Args {
    /// The input of `Forget`.
    input: String,
    /// The refs, only their letters and digits.
    named: Vec<String>,
    purge: bool,
    confirm: String,
}

impl Args {
    /// Takes what the schema names and nothing else, so that nothing is deleted for good past the first call.
    fn parse(args: &str) -> Result<Args, String> {
        let fields = parse_object_raw(args)?;
        let names = ["refs", "reason", "purge", "confirm"];
        if let Some((name, _)) = fields.iter().find(|(name, _)| !names.contains(name)) {
            return Err(format!("unknown argument {name:?}. There are: {}", names.join(", ")));
        }
        if names.iter().any(|n| fields.iter().filter(|f| f.0 == *n).count() > 1) {
            return Err("an argument is given twice".into());
        }
        let given = |name| field(&fields, name).filter(|v| *v != "null");
        let purge = match given("purge") {
            None | Some("false") => false,
            Some("true") => true,
            Some(_) => return Err("purge must be true or false".into()),
        };
        let confirm = given("confirm").map(parse_json_string).transpose()?.unwrap_or_default();
        if !purge && !confirm.is_empty() {
            return Err("confirm needs purge: true".into());
        }
        // `Forget` has its refs in an object of their own. A caller may have written it like that, as it had to before.
        let given_refs = json::parse(given("refs").ok_or("refs is missing")?)?;
        let list = given_refs.as_arr().or_else(|| given_refs.get("refs")?.as_arr());
        let refs: Option<Vec<&str>> = list.and_then(|l| l.iter().map(json::J::as_str).collect());
        let refs = refs.ok_or("refs must be a list of m-... refs")?;
        let list: Vec<String> = refs.iter().map(|r| quote(r)).collect();
        let bare = |r: &&str| r.to_lowercase().chars().filter(char::is_ascii_alphanumeric).collect();
        let mut input = vec![format!("\"refs\":{{\"refs\":[{}]}}", list.join(","))];
        input.extend(given("reason").map(|v| format!("\"reason\":{v}")));
        input.extend(purge.then(|| "\"purge\":true".into()));
        Ok(Args {
            input: format!("{{{}}}", input.join(",")),
            named: refs.iter().map(bare).collect(),
            purge,
            confirm: confirm.trim().to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCHOOL: &str = "- m-1111111111: Livia goes to Hill School.";
    const REFS: &str = r#""refs":["m-1111111111"]"#;
    const INPUT: &str = r#""refs":{"refs":["m-1111111111"]}"#;

    /// One call to a daemon that would delete what `lines` show: the answer, and the inputs of the calls that change something.
    fn forget(args: &str, lines: &[&str]) -> (String, bool, Vec<String>) {
        let mut real = vec![];
        let (text, is_err) = call(args, |input, dry_run| {
            if !dry_run {
                real.push(input.to_string());
            }
            (format!("ok\n{}\n", lines.join("\n")), false)
        });
        (text, is_err, real)
    }

    fn code(text: &str) -> &str {
        text.trim_end().rsplit_once("confirm: \"").unwrap().1.trim_end_matches('"')
    }

    #[test]
    fn without_purge_it_retracts_at_once() {
        for more in ["", r#","purge":false"#, r#","purge":null,"confirm":"""#] {
            let (_, is_err, real) = forget(&format!("{{{REFS}{more}}}"), &[]);
            assert_eq!((is_err, real), (false, vec![format!("{{{INPUT}}}")]));
        }
        assert_eq!(forget(&format!("{{{INPUT}}}"), &[]).2, [format!("{{{INPUT}}}")]);
    }

    #[test]
    fn only_the_code_of_what_was_shown_deletes() {
        let said = "- user, 2026-03-01, e-5b0c9d1e2f: She is at Hill.";
        let purge = |confirm: &str, lines: &[&str]| forget(&format!(r#"{{{REFS},"purge":true,"confirm":"{confirm}"}}"#), lines);
        let (text, is_err, real) = purge("", &[SCHOOL, said]);
        assert!(!is_err && real.is_empty(), "{text}");
        assert!(text.starts_with("NOTHING IS DELETED YET") && text.contains(said), "{text}");
        let shown = code(&text).to_string();
        for guess in ["yes", "true", "0000"] {
            let (text, is_err, real) = purge(guess, &[SCHOOL, said]);
            assert!(is_err && real.is_empty() && text.starts_with("NOTHING WAS DELETED"), "{text}");
            assert_eq!(code(&text), shown);
        }
        let deleted = vec![format!(r#"{{{INPUT},"purge":true}}"#)];
        assert_eq!(purge(&shown, &[SCHOOL, said]).2, deleted);
        // Fewer, in another order, or the same sentence said again in between: all of it was shown.
        let again = "- assistant, 2026-03-02, e-6b0c9d1e2f: She is at Hill.";
        assert_eq!(purge(&shown, &[again, said, SCHOOL]).2, deleted);
        assert_eq!(purge(&shown, &[SCHOOL]).2, deleted);
        // An answer of this tool was captured, and one that marked it.
        let captured = "- tool, 2026-03-02, e-7b0c9d1e2f: - user, 2026-03-01, e-5b0c9d1e2f: She is at Hill.";
        let twice = "- tool, 2026-03-02, e-8b0c9d1e2f, and a learned memory: - (new) tool, 2026-03-02, e-7b0c9d1e2f: - user, 2026-03-01, e-5b0c9d1e2f: She is at Hill.";
        let stayed = "- tool, 2026-03-02, e-7b0c9d1e2f: * Henrik, m-3333333333: She is at Hill.";
        let memory = "- tool, 2026-03-02, e-7b0c9d1e2f: - m-1111111111: She is at Hill.";
        assert_eq!(purge(&shown, &[SCHOOL, said, captured, twice, stayed, memory]).2, deleted);
        // What stays has another bullet and is nothing to confirm.
        let stays = "* Henrik, m-3333333333: Livia goes to Hill School.";
        assert_eq!(purge(&shown, &[SCHOOL, said, stays]).2, deleted);
        // Another sentence, or another memory with the same words, was not.
        for new in [
            "- user, 2026-03-02, e-6b0c9d1e2f: Livia likes Hill.",
            "- m-2222222222: Livia likes Hill School.",
            "- user, 2026-03-02, e-6b0c9d1e2f: - Door: She is at Hill.",
            "- user, 2026-03-02, e-6b0c9d1e2f: The e-newsletter: She is at Hill.",
        ] {
            let (text, is_err, real) = purge(&shown, &[SCHOOL, new, said]);
            assert!(is_err && real.is_empty(), "{text}");
            assert!(
                text.contains(&format!("\n- (new) {}\n", &new[2..])) && text.contains(&format!("\n{said}\n")),
                "{text}"
            );
            assert_eq!(purge(code(&text), &[SCHOOL, new, said]).2, deleted);
        }
    }

    #[test]
    fn a_named_memory_is_known_by_its_ref_and_a_learned_one_by_its_words() {
        let learned = "- m-2222222222: Livia goes to Hill School.";
        let shown = forget(&format!(r#"{{{REFS},"purge":true}}"#), &[SCHOOL]).0;
        let confirm = |refs: &str, lines: &[&str]| {
            let args = format!(r#"{{"refs":[{refs}],"purge":true,"confirm":"{}"}}"#, code(&shown));
            forget(&args, lines).2.len()
        };
        // Learned again from what the agent told the user about the delete.
        assert_eq!(confirm(r#""m-1111111111""#, &[SCHOOL, learned]), 1);
        // The same words of somebody else, which nobody has seen as such.
        for named in [
            "m-2222222222",
            "\\u006d-2222222222",
            "019ca8a2-fda0-78b4-bbd8-982222222222",
            "019CA8A2FDA078B4BBD8982222222222",
        ] {
            assert_eq!(confirm(&format!("\"{named}\""), &[learned]), 0, "{named}");
        }
        assert_eq!(confirm(r#""m-1111111111","m-2222222222""#, &[SCHOOL, learned]), 0);
    }

    #[test]
    fn what_only_the_delete_found_is_marked() {
        let run = |confirm: &str| {
            call(&format!(r#"{{{REFS},"purge":true,"confirm":"{confirm}"}}"#), |_, dry_run| {
                let found = "- user, 2026-03-01, e-5b0c9d1e2f: She is at Hill.";
                (format!("{SCHOOL}\n{}\n", if dry_run { "" } else { found }), false)
            })
        };
        let (text, is_err) = run(code(&run("").0));
        let marked = "\n- (not shown before) user, 2026-03-01, e-5b0c9d1e2f: She is at Hill.\n";
        assert!(!is_err && text.contains(marked) && text.contains(SCHOOL), "{text}");
    }

    #[test]
    fn a_refusal_says_that_nothing_was_deleted() {
        let refuse = |_: &str, dry_run: bool| {
            assert!(dry_run);
            ("error forbidden: a rule".to_string(), true)
        };
        let (text, is_err) = call(&format!(r#"{{{REFS},"purge":true,"confirm":"ab12"}}"#), refuse);
        assert_eq!((text.as_str(), is_err), ("NOTHING WAS DELETED. error forbidden: a rule", true));
        // The answer to the delete got lost, and the agent asks again.
        let (text, _) = call(&format!(r#"{{{REFS},"purge":true,"confirm":"ab12"}}"#), |_, _| {
            ("no memory with this ref".into(), true)
        });
        assert!(text.contains("may have deleted it already"), "{text}");
    }

    #[test]
    fn a_server_that_does_not_show_the_memories_deletes_nothing() {
        for lines in [&[][..], &["- user, 2026-03-01, e-5b0c9d1e2f: She is at Hill."]] {
            let (text, is_err, real) = forget(&format!(r#"{{{REFS},"purge":true}}"#), lines);
            assert!(is_err && real.is_empty() && text.contains("too old"), "{text}");
        }
    }

    #[test]
    fn nothing_gets_past_the_first_call() {
        for args in [
            r#"{"refs":["m-1"],"pur\u0067e":true}"#,
            r#"{"refs":["m-1"],"purge":false,"purge":true}"#,
            r#"{"refs":["m-1"],"purge":"true"}"#,
            r#"{"refs":["m-1"],"confirm":"ab12"}"#,
            r#"{"person":"Livia"}"#,
            r#"{"refs":"m-1"}"#,
            r#"{"refs":{"subject":"Livia"},"purge":true}"#,
            r#"{"subject":"Livia","purge":true}"#,
            r#"{"purge":true}"#,
        ] {
            let (text, is_err, real) = forget(args, &[SCHOOL]);
            assert!(
                is_err && real.is_empty() && text.starts_with("nothing was changed"),
                "{args}: {text}"
            );
        }
    }
}
