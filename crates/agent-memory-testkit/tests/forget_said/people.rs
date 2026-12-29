//! What another person says is a fact of its own, also in the same words.

use super::*;

const DESK: &str = "I sit next to the door.";
const ECHO: &str = "Noted, I sit next to the door.";
const NO_ECHO: &str = "Noted, […].";

fn person(name: &str) -> Author {
    Author {
        name: name.into(),
        kind: "person".into(),
        ..Default::default()
    }
}

impl Bank {
    /// What somebody said, and the assistant after them.
    fn told_by(&self, author: Author, said: &str, answer: &str) {
        self.talk(author, said, None, answer);
    }

    fn talk(&self, author: Author, said: &str, assistant: Option<Author>, answer: &str) {
        let one = |role: &str, text: &str, author| CapturedMessage {
            role: role.into(),
            text: text.into(),
            author,
            ..Default::default()
        };
        self.capture_all(None, vec![one("user", said, Some(author)), one("assistant", answer, assistant)]);
    }

    fn admin<I: Message>(&self, method: &str, input: I) {
        let r = self.call(&Caller::admin("adm"), method, RequestMeta::default(), input);
        assert!(r.ok(), "{method} failed: {:?}", r.raw().error);
    }

    fn link(&self, name: &str, identity: &str, aliases: &[&str]) {
        let input = EntityLinkInput {
            name: Some(name.into()),
            kind: Some("person".into()),
            identity: Some(identity.into()),
            aliases: aliases.iter().map(|a| a.to_string()).collect(),
            ..Default::default()
        };
        self.admin("EntityLink", input);
    }

    /// The names of who said the memories.
    fn authors(&self) -> Vec<String> {
        let store = self.store();
        let txn = store.read().unwrap();
        let rids: Vec<MemRid> = self.rows().iter().map(|m| m.rid).collect();
        let nodes: Vec<_> = txn.mentions_in(&rids).unwrap().iter().map(|m| m.node).collect();
        txn.nodes(&nodes).unwrap().into_iter().map(|n| n.name).collect()
    }

    fn purge_one(&self, r#ref: &str, dry_run: bool) -> (Vec<String>, String) {
        let refs = vec![r#ref.to_string()];
        let (_, warnings, text) = self.purge_of(forget_input::Target::Refs(RefList { refs }), dry_run, "");
        (warnings, text)
    }
}

#[test]
fn what_another_person_says_about_themselves_stays() {
    for kind in KINDS {
        let b = Bank::open(kind, false);
        b.told_by(person("Marta"), DESK, ECHO);
        b.told_by(person("Henrik"), DESK, ECHO);
        let desks = b.refs_of(DESK);
        assert_eq!(desks.len(), 2, "{:?}", b.memories());
        for dry_run in [true, false] {
            let (warnings, text) = b.purge_one(&desks[0], dry_run);
            assert_eq!(warnings, ["said_elsewhere"], "{text}");
            assert!(!text.contains("these memories stay"), "{text}");
            assert!(text.contains(&format!("\n* Henrik, {}: {DESK}\n", desks[1])), "{text}");
            let from = |who: &str, said: &str| {
                text.lines()
                    .any(|l| l.starts_with(&format!("* {who}, 2026-03-01, e-")) && l.ends_with(said))
            };
            assert!(from("Henrik", DESK) && from("assistant", ECHO), "{text}");
        }
        assert_eq!(b.messages(), [GONE, NO_ECHO, DESK, ECHO]);
        assert_eq!(b.refs_of(DESK), desks[1..]);
        b.read_again();
        let authors = b.authors();
        assert!(
            authors.iter().all(|n| n == "Henrik"),
            "nothing is learned from Marta's again: {authors:?}"
        );
        // Whoever said it says it again, and so does the other.
        b.told_by(person("Marta"), DESK, ECHO);
        b.told_by(person("Henrik"), DESK, ECHO);
        assert_eq!(b.messages()[4..], [GONE, NO_ECHO, DESK, ECHO]);
        // A memory without a speaker is about everybody.
        let saved = b.remember(DESK);
        b.purge_one(&saved, false);
        assert!(b.messages().iter().all(|m| !m.contains("door")), "{:?}", b.messages());
        assert!(b.refs_of(DESK).is_empty() && b.refs_of(ECHO).is_empty());
    }
}

#[test]
fn what_the_assistant_repeats_belongs_to_whom_it_answers() {
    let agent = Author {
        name: "Bot".into(),
        kind: "agent".into(),
        identity: Some("slack:B1".into()),
    };
    for (kind, assistant) in KINDS.into_iter().flat_map(|k| [(k, None), (k, Some(agent.clone()))]) {
        let b = Bank::open(kind, false);
        let bot = EntityLinkInput {
            name: Some("Bot".into()),
            kind: Some("agent".into()),
            identity: agent.identity.clone(),
            ..Default::default()
        };
        b.admin("EntityLink", bot);
        b.talk(person("Marta"), "Hi.", assistant.clone(), ECHO);
        b.talk(person("Henrik"), DESK, assistant.clone(), ECHO);
        let (_, text) = b.purge_one(&b.refs_of(ECHO)[0], false);
        assert_eq!(b.messages(), ["Hi.", GONE, DESK, ECHO], "{text}");
        assert!(text.contains(&format!(": {ECHO}\n")), "{text}");
        assert_eq!(b.refs_of(DESK).len(), 1);
    }
}

#[test]
fn a_person_is_known_by_every_name() {
    let known = |name: &str| Author {
        identity: Some("slack:U1".into()),
        ..person(name)
    };
    for kind in KINDS {
        // The host calls her by her identity, by another name or by nothing else.
        let b = Bank::open(kind, false);
        b.link("Marta Silva", "slack:U1", &[]);
        for name in ["Marta Silva", "marta.s", ""] {
            b.told_by(known(name), DESK, "Ok.");
        }
        b.purge_one(&b.refs_of(DESK)[0], false);
        for name in ["Marta Silva", "marta.s", ""] {
            b.told_by(known(name), DESK, "Ok.");
        }
        assert!(b.messages().iter().all(|m| m == GONE || m == "Ok."), "{:?}", b.messages());

        // The memory got to know her by a longer name since.
        let b = Bank::open(kind, false);
        b.told_by(person("Marta"), DESK, "Ok.");
        b.link("Marta Silva", "slack:U1", &["Marta S."]);
        b.told_by(person("Marta Silva"), DESK, "Ok.");
        let merge = EntityMergeInput {
            from: "Marta".into(),
            into: "Marta Silva".into(),
            reason: "one person".into(),
        };
        b.admin("EntityMerge", merge);
        let (_, text) = b.purge_one(&b.refs_of(DESK)[0], false);
        assert_eq!(b.messages(), [GONE, "Ok.", GONE, "Ok."], "{text}");
        assert!(!text.contains("another person"), "{text}");
        for name in ["Marta", "Marta S.", "Marta Silva"] {
            b.told_by(person(name), DESK, "Ok.");
        }
        b.read_again();
        assert!(
            b.memories().is_empty() && !b.messages().contains(&DESK.to_string()),
            "{:?}",
            b.messages()
        );
    }
}

#[test]
fn in_other_words_it_depends_on_whom_it_is_about() {
    const HILL: &str = "Livia and I are at Hill.";
    for kind in KINDS {
        let b = Bank::open(kind, true);
        b.told_by(person("Marta May Silva"), HILL, "Ok.");
        b.told_by(person("Henrik"), "I may go to Hill with Livia Silva.", "Ok.");
        b.told_by(person("Henrik"), "Marta is at Hill with Livia.", "Ok.");
        let (_, text) = b.purge_one(&b.refs_of(HILL)[0], false);
        assert_eq!(
            b.messages(),
            [GONE, "Ok.", "I may go to Hill with Livia Silva.", "Ok.", GONE, "Ok."],
            "{text}"
        );
        assert!(
            text.contains(": I may go to Hill with Livia Silva.\n") && text.contains(": Marta is at Hill with Livia.\n"),
            "{text}"
        );
    }
}
