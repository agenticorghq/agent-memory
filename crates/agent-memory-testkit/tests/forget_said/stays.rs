//! Sentences in the conversations that come close to what was deleted, and stay: the dry run shows them, and neither its
//! answer nor that of the delete brings anything back into memory.

use super::*;

const DELETED: &str = "The meeting is on Thursdays at ten.";
const STAYS: &str = "The meeting is on Mondays at ten.";

/// A conversation with a sentence that no memory was made of, and the ref of the memory to delete.
fn bank(kind: BackendKind) -> (Bank, String) {
    let b = Bank::open(kind, true);
    b.capture(&[("tool", STAYS)]);
    let saved = b.remember(DELETED);
    (b, saved)
}

fn refs(r#ref: &str) -> forget_input::Target {
    forget_input::Target::Refs(RefList { refs: vec![r#ref.into()] })
}

#[test]
fn a_sentence_that_comes_close_is_shown_before_and_only_located_after() {
    for kind in KINDS {
        let (b, saved) = bank(kind);
        let (_, warnings, dry) = b.purge_of(refs(&saved), true, "");
        assert_eq!(warnings, ["said_elsewhere"]);
        let at = dry.find("come close and stay").unwrap_or_else(|| panic!("{dry}"));
        let line = dry[at..].lines().find(|l| l.starts_with("* ")).unwrap();
        assert!(
            line.starts_with("* tool, 2026-03-01, e-") && line.ends_with(&format!(": {STAYS}")),
            "{dry}"
        );
        let place = line[2..].strip_suffix(&format!(": {STAYS}")).unwrap();

        let (_, warnings, text) = b.purge_of(refs(&saved), false, "once");
        assert_eq!(warnings, ["said_elsewhere"]);
        assert!(
            text.contains(&format!("1 sentence in stored conversations comes close and stays: {place}\n")),
            "{text}"
        );
        assert!(!text.contains("Mondays"), "{text}");
        assert_eq!(b.purge_of(refs(&saved), false, "once").2, text, "a repeated call says the same");
        assert_eq!(b.messages(), [STAYS]);
    }
}

#[test]
fn a_caller_without_text_is_told_as_well() {
    for kind in KINDS {
        let (b, saved) = bank(kind);
        for dry_run in [true, false] {
            let meta = RequestMeta {
                dry_run,
                ..Default::default()
            };
            let input = ForgetInput {
                target: Some(refs(&saved)),
                purge: true,
                ..Default::default()
            };
            let r = b.call(&Caller::agent(A, "dev"), "Forget", meta, input);
            let warnings = r.raw().meta.unwrap().warnings;
            assert_eq!(warnings.len(), 1, "{warnings:?}");
            assert!(warnings[0].starts_with("said_elsewhere: tool, 2026-03-01, e-"), "{warnings:?}");
            assert_eq!(warnings[0].contains(STAYS), dry_run, "{warnings:?}");
        }
    }
}

#[test]
fn the_answers_bring_nothing_back() {
    for kind in KINDS {
        // The turn ends after the delete, or the user is asked first and the dry run is captured before it.
        for asks_first in [false, true] {
            let (b, saved) = bank(kind);
            let dry = b.purge_of(refs(&saved), true, "").2;
            let told = format!("This would go: {DELETED} This would stay: {STAYS}");
            let looked = [("tool", dry.as_str()), ("assistant", told.as_str())];
            if asks_first {
                b.capture(&looked);
            }
            let text = b.purge_of(refs(&saved), false, "").2;
            if !asks_first {
                b.capture(&looked);
            }
            b.capture(&[("tool", &text), ("assistant", "Deleted.")]);
            let now = b.messages();
            assert!(!now.concat().contains("Thursdays"), "{now:?}");
            assert!(!b.memories().concat().contains("Thursdays"), "{:?}", b.memories());
            assert!(
                text.contains("1 sentence in stored") || asks_first && text.contains("2 sentences in stored"),
                "{text}"
            );
            if !asks_first {
                assert!(!now[1].contains("Mondays"), "the answer of the dry run: {now:?}");
            }
            // Everybody may go on saying what was not deleted.
            b.capture(&[("user", STAYS), ("assistant", STAYS)]);
            assert!(b.messages().ends_with(&[STAYS.into(), STAYS.into()]), "{:?}", b.messages());
        }
    }
}

#[test]
fn what_stayed_can_be_deleted_too() {
    for (kind, together) in KINDS.into_iter().flat_map(|kind| [(kind, false), (kind, true)]) {
        let (b, saved) = bank(kind);
        let dry = b.purge_of(refs(&saved), true, "").2;
        b.capture(&[("tool", &dry), ("assistant", STAYS)]);
        if together {
            let too = b.remember(STAYS);
            let both = forget_input::Target::Refs(RefList { refs: vec![saved, too] });
            // With what background learning had made of the sentence.
            assert_eq!(b.purge_of(both, false, "").0.purged, 3);
        } else {
            b.purge_of(refs(&saved), false, "");
            let too = b.remember(STAYS);
            b.purge_of(refs(&too), false, "");
        }
        assert!(!b.messages().concat().contains("Mondays"), "{:?}", b.messages());
        assert!(!b.memories().concat().contains("Mondays"), "{:?}", b.memories());
    }
}

#[test]
fn many_are_counted() {
    for kind in KINDS {
        let b = Bank::open(kind, true);
        let days: Vec<String> = (0..30).map(|i| format!("The meeting is on day{i} at ten.")).collect();
        b.capture(&days.iter().map(|d| ("tool", d.as_str())).collect::<Vec<_>>());
        let saved = b.remember(DELETED);
        let dry = b.purge_of(refs(&saved), true, "").2;
        assert_eq!(dry.lines().filter(|l| l.starts_with("* ")).count(), 10, "{dry}");
        assert!(dry.contains("and 20 more"), "{dry}");
        assert!(b
            .purge_of(refs(&saved), false, "")
            .2
            .contains("30 sentences in stored conversations come close and stay"));
    }
}

/// The bullet lines of an answer without who said each, where and when.
fn going(answer: &str) -> Vec<&str> {
    let lines = answer.lines().filter(|l| l.starts_with("- "));
    lines.map(|l| l.rsplit(": ").next().unwrap()).collect()
}

#[test]
fn a_sentence_that_goes_is_not_cut_out_of_others() {
    // Too long for the models, so only words in a row could be found in it.
    let long = format!(
        "I wrote about it, Livia is a pupil at Hill, {}and so on.",
        "in a long letter ".repeat(30)
    );
    for kind in KINDS {
        let b = Bank::open(kind, true);
        b.capture(&[("tool", REWORDED)]);
        b.capture(&[("tool", &long)]);
        let saved = b.remember("Livia goes to Hill School.");
        let (_, _, text) = b.purge_of(refs(&saved), false, "");
        assert_eq!(b.messages(), [GONE, &long]);
        assert!(text.contains("out of 1 stored messages"), "{text}");
    }
}

#[test]
fn a_sentence_that_a_kept_memory_has_stays() {
    for kind in KINDS {
        let b = Bank::open(kind, true);
        b.capture(&[("user", REWORDED)]);
        let kept = format!("{REWORDED} The gate is blue.");
        b.remember(&kept);
        let saved = b.remember("Livia goes to Hill School.");
        b.purge_of(refs(&saved), false, "");
        assert_eq!(b.messages(), [REWORDED]);
        assert!(b.memories().contains(&kept));
    }
}

#[test]
fn an_answer_that_was_captured_is_no_place_of_its_own() {
    for kind in KINDS {
        let b = Bank::open(kind, true);
        b.capture(&[("tool", STAYS), ("tool", "The meeting on Thursdays is a long one.")]);
        let saved = b.remember(DELETED);
        let first = b.purge_of(refs(&saved), true, "").2;
        let as_json = format!("{{\"text\":\"{}\"}}", first.replace('\n', "\\n"));
        b.capture(&[("tool", &first), ("tool", &as_json)]);
        let second = b.purge_of(refs(&saved), true, "").2;
        // To the test's models the headlines of the answer say the same as anything. `forget_quality` has the real ones.
        let meetings = |text| {
            going(text)
                .into_iter()
                .filter(|l| l.contains("meeting is"))
                .map(str::to_string)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            meetings(&second),
            meetings(&first),
            "nothing new would go, so the code of the first call is good"
        );
        let shown = |text: &str| text.lines().filter(|l| l.starts_with("* ")).map(str::to_string).collect::<Vec<_>>();
        assert_eq!(shown(&second), shown(&first));
        b.purge_of(refs(&saved), false, "");
        let now = b.messages();
        assert!(!now[2..].concat().contains("is on Thursdays at ten"), "{now:?}");
        assert_eq!(now[2].matches(STAYS).count(), 1, "what stays may stand there: {now:?}");
    }
}

#[test]
fn all_that_a_dry_run_quotes_is_left_out_after_the_delete() {
    for kind in KINDS {
        let b = Bank::open(kind, false);
        // The second sentence leans on the one before, and goes with it.
        b.capture(&[("user", "Livia goes to Hill School. It has a blue gate.")]);
        let input = RememberInput {
            text: "Livia goes to Hill School. It has a blue gate.".into(),
            ..Default::default()
        };
        let out: RememberOutput = b.agent("Remember", RequestMeta::default(), input);
        let saved = &out.written[0].r#ref;
        let dry = b.purge_of(refs(saved), true, "").2;
        b.purge_of(refs(saved), false, "");
        b.capture(&[("tool", &dry)]);
        let last = b.messages().pop().unwrap();
        assert!(!last.contains("gate") && !last.contains("Hill"), "{last}");
    }
}

#[test]
fn a_long_name_with_dots_is_never_taken_for_a_sentence() {
    let named = |name: &str, text: &str| CapturedMessage {
        role: "user".into(),
        text: text.into(),
        author: Some(Author {
            name: name.into(),
            kind: "person".into(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let met = "I met Frau Prof. Dr. med. Keller yesterday.";
    for kind in KINDS {
        let b = Bank::open(kind, true);
        b.capture_all(None, vec![named("Frau Prof. Dr. med. Keller", STAYS)]);
        b.capture(&[("tool", met)]);
        let saved = b.remember(DELETED);
        let dry = b.purge_of(refs(&saved), true, "").2;
        b.purge_of(refs(&saved), false, "");
        b.capture(&[("tool", &dry), ("tool", met)]);
        let now = b.messages();
        assert_eq!((now[1].as_str(), now[3].as_str()), (met, met));
    }
}

#[test]
fn only_a_line_that_repeats_another_place_is_a_copy() {
    let alone = [
        format!("I looked it up in 2026-03-01, e-5b0c9d1e2f: {REWORDED}"),
        format!("- m-5b0c9d1e2f: {REWORDED}"),
        format!("item-1735600000: {REWORDED}"),
        // Cut by a harness, so its words are not those of any other sentence.
        format!("- user, 2026-03-01, e-5b0c9d1e2f: {} [truncated]", REWORDED.trim_end_matches('.')),
    ];
    for kind in KINDS {
        for (i, text) in alone.iter().enumerate() {
            let b = Bank::open(kind, true);
            b.capture(&[("tool", text)]);
            if i == 3 {
                b.capture(&[("tool", REWORDED)]);
            }
            let saved = b.remember("Livia goes to Hill School.");
            let dry = b.purge_of(refs(&saved), true, "").2;
            assert!(dry.contains(text.as_str()), "{dry}");
            b.purge_of(refs(&saved), false, "");
            assert!(!b.messages().concat().contains("Livia"), "{:?}", b.messages());
        }
    }
}

#[test]
fn what_was_saved_again_is_stored_in_an_answer_too() {
    for kind in KINDS {
        let b = Bank::open(kind, true);
        b.capture(&[("tool", REWORDED)]);
        let saved = b.remember("Livia goes to Hill School.");
        b.purge_of(refs(&saved), false, "");
        let line = |r#ref: &str| format!("- {}: {REWORDED}", r#ref);
        b.capture(&[("tool", &line("m-5b0c9d1e2f"))]);
        assert_eq!(b.messages().last().unwrap(), "- m-5b0c9d1e2f: […]");
        let again = b.remember(REWORDED);
        b.capture(&[("tool", &line(&again))]);
        assert_eq!(b.messages().last().unwrap(), &line(&again));
    }
}

#[test]
fn a_message_of_a_more_trusted_source_is_left_and_counted_once() {
    let audit = format!("From the audit, m-5b0c9d1e2f: {REWORDED}");
    for kind in KINDS {
        for own in [false, true] {
            let b = Bank::open(kind, true);
            let messages = [REWORDED, &audit].map(|text| CapturedMessage {
                role: "user".into(),
                text: text.into(),
                ..Default::default()
            });
            let events = messages.map(|m| CaptureEvent {
                at: None,
                event: Some(capture_event::Event::Episode(EpisodeEvent { messages: vec![m] })),
            });
            let input = CaptureInput {
                events: events.into(),
                hook: None,
            };
            assert!(b.call(&Caller::admin("adm"), "Capture", RequestMeta::default(), input).ok());
            if own {
                b.capture(&[("tool", REWORDED)]);
            }
            let saved = b.remember("Livia goes to Hill School.");
            let text = b.purge_of(refs(&saved), false, "").2;
            assert!(text.contains("2 messages of a more trusted source stay"), "{text}");
            let expected = [REWORDED, &audit, GONE];
            assert_eq!(b.messages(), expected[..2 + usize::from(own)]);
        }
    }
}

#[test]
fn other_scripts_in_front_of_a_colon_and_lists_of_warnings() {
    let said = [
        "The door code: €123456789: yes",
        "Livia 他说今天开会他说今天: Hill",
        "Livia “hello you: Hill",
    ];
    for kind in KINDS {
        let b = Bank::open(kind, false);
        b.capture(&said.map(|text| ("tool", text)));
        let saved = b.remember("The door code is 5512.");
        b.purge_of(refs(&saved), false, "");
        b.capture(&said.map(|text| ("tool", text)));
        assert_eq!(b.messages(), [said, said].concat());

        // A caller without text gets a list, which may be stored as one.
        for before in [false, true] {
            let b = Bank::open(kind, true);
            b.capture(&[("tool", REWORDED), ("tool", "The pupil Livia is maybe at Hill.")]);
            let saved = b.remember("Livia goes to Hill School.");
            let meta = RequestMeta {
                dry_run: true,
                ..Default::default()
            };
            let input = ForgetInput {
                target: Some(refs(&saved)),
                purge: true,
                ..Default::default()
            };
            let r = b.call(&Caller::agent(A, "dev"), "Forget", meta, input);
            let warnings = r.raw().meta.unwrap().warnings;
            assert_eq!(warnings.len(), 2, "{warnings:?}");
            let list = format!("[\"{}\"]", warnings.join("\",\""));
            if before {
                b.capture(&[("tool", &list)]);
            }
            b.purge_of(refs(&saved), false, "");
            if !before {
                b.capture(&[("tool", &list)]);
            }
            assert!(!b.messages().concat().contains("Livia"), "{:?}", b.messages());
        }
    }
}

#[test]
fn a_line_of_the_answer_goes_to_its_end() {
    let said = [
        "Livia says \"hi\", \"hello\" and \"bye\" to every pupil at Hill.",
        "Livia has the fields \"user_id\", \"max_tokens\" and \"dry_run\" at Hill.",
        "Livia has the log of Hill in C:\\nginx\\new.",
    ];
    for (kind, said) in KINDS.into_iter().flat_map(|kind| said.map(|said| (kind, said))) {
        for json in [false, true] {
            let b = Bank::open(kind, true);
            b.capture(&[("user", said)]);
            let saved = b.remember("Livia goes to Hill School.");
            let first = b.purge_of(refs(&saved), true, "").2;
            assert!(first.contains(said), "{first}");
            let stored = first.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n");
            b.capture(&[("tool", if json { &stored } else { &first })]);
            let second = b.purge_of(refs(&saved), true, "").2;
            assert_eq!(second.lines().count(), first.lines().count(), "{first}\n{second}");
            b.purge_of(refs(&saved), false, "");
            assert!(!b.messages().concat().contains("Livia"), "{:?}", b.messages());
        }
    }
}
