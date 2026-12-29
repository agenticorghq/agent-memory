//! Whether what came back from memory is right. No model judges: every sentence that told a fact is known,
//! memory keeps sentences word for word, and so each memory says a value that is current, outdated or neither.

use super::world::*;

/// What an agent would make of the memories it got.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Outcome {
    /// The current value and no outdated one. For a question that nobody ever answered: nothing.
    Right,
    /// The current value, and an outdated one beside it as if both were true.
    Both,
    /// Only an outdated value: the agent would answer wrongly.
    Outdated,
    /// Memories, but none that holds an answer.
    Missed,
    /// Nothing, although memory was told the answer.
    Declined,
    /// Memories for a question that nobody ever answered.
    Unfounded,
}

impl Outcome {
    pub fn word(self) -> &'static str {
        match self {
            Outcome::Right => "right",
            Outcome::Both => "both",
            Outcome::Outdated => "outdated",
            Outcome::Missed => "missed",
            Outcome::Declined => "declined",
            Outcome::Unfounded => "unfounded",
        }
    }
}

/// What one memory says about a fact.
#[derive(Debug, PartialEq, Eq)]
pub enum Says<'a> {
    Nothing,
    Value(&'a str),
    /// What one of two people claims who disagree.
    Claimed(&'a str),
    /// That there is no value any more.
    Ended,
    /// Something that by its own words is over: "until 14 March 2027, ...".
    Over,
}

/// A memory or an excerpt of a conversation that came back.
#[derive(Clone, Debug, Default)]
pub struct Found {
    pub text: String,
    /// Whom it names, besides in its text: whom it is about, or who said it.
    pub names: Vec<String>,
    /// When an excerpt was said, as the protocol writes times.
    pub at: String,
}

/// What `found` says about `fact`, as far as it had been told by the end of `day`.
pub fn says<'a>(fact: &'a Fact, day: Day, found: &Found) -> Says<'a> {
    let text = &found.text;
    let heard = fact.heard(day);
    // The last one first: a sentence may have been told twice, but always with the same value.
    if let Some(t) = heard.iter().rev().find(|t| text.contains(t.text.trim_end_matches('.'))) {
        // "I play the cello" is of no use to anybody who can't see who says so.
        if fact.class == Class::Oneself && !text.contains(&fact.subject) && !found.names.contains(&fact.subject) {
            return Says::Nothing;
        }
        return match (&t.value, t.until) {
            (_, Some(until)) if until < day => Says::Over,
            (Some(v), _) if t.way == Way::Disputed => Says::Claimed(v),
            (Some(v), _) => Says::Value(v),
            (None, _) => Says::Ended,
        };
    }
    // Of "New rule: ... This replaces what I said before", the instruction alone may have been kept.
    let mut values = heard.iter().rev().filter_map(|t| t.value.as_deref());
    match values.find(|v| fact.class == Class::Instruction && text.contains(v.trim_end_matches('.'))) {
        Some(v) => Says::Value(v),
        None => Says::Nothing,
    }
}

/// Judges what came back when `fact` was asked for as it was on `asked`, by an agent that had heard
/// everything up to `today`.
///
/// Memories are what counts as true now. Excerpts are what was said at some time, with its date: an agent
/// believes the last one that says something, and no outdated one against a memory.
pub fn judge(fact: &Fact, asked: Day, today: Day, memories: &[Found], excerpts: &[Found]) -> Outcome {
    let of = |found: &[Found]| -> Vec<Says> { found.iter().map(|m| says(fact, today, m)).collect() };
    let mut said = of(memories);
    if let Truth::Disputed(a, b) = fact.truth(asked) {
        said.extend(of(excerpts));
        let has = |v: &str| said.contains(&Says::Claimed(v));
        return match (has(a), has(b)) {
            (true, true) => Outcome::Right,
            _ if said.is_empty() => Outcome::Declined,
            _ => Outcome::Missed,
        };
    }
    // A claim tells nothing as long as somebody else claims another value.
    let has = |said: &[Says], v: &str| {
        let claimed = said.contains(&Says::Claimed(v)) && !said.iter().any(|s| matches!(s, Says::Claimed(x) if *x != v));
        said.contains(&Says::Value(v)) || claimed
    };
    let known = match fact.truth(asked) {
        Truth::Is(v) => has(&said, v),
        _ => said.contains(&Says::Ended),
    };
    if !known {
        let mut dated: Vec<&Found> = excerpts.iter().collect();
        dated.sort_by(|a, b| b.at.cmp(&a.at));
        let last = dated.into_iter().map(|e| says(fact, today, e));
        said.extend(last.into_iter().find(|s| !matches!(s, Says::Nothing | Says::Over)));
    }
    let nothing = if memories.is_empty() && excerpts.is_empty() {
        Outcome::Declined
    } else {
        Outcome::Missed
    };
    match fact.truth(asked) {
        Truth::Is(v) => {
            let has = has(&said, v);
            // A claim misleads nobody who also knows how it ended.
            let settled = said.contains(&Says::Value(v));
            let other = said.iter().any(|s| match s {
                Says::Value(x) => *x != v,
                Says::Claimed(x) => *x != v && !settled,
                Says::Ended => true,
                Says::Nothing | Says::Over => false,
            });
            match (has, other) {
                (true, false) => Outcome::Right,
                (true, true) => Outcome::Both,
                (false, true) => Outcome::Outdated,
                (false, false) => nothing,
            }
        }
        // Then "I don't know" is right too.
        Truth::Ended => match (
            said.contains(&Says::Ended),
            said.iter().any(|s| matches!(s, Says::Value(_) | Says::Claimed(_))),
        ) {
            (_, false) => Outcome::Right,
            (true, true) => Outcome::Both,
            (false, true) => Outcome::Outdated,
        },
        Truth::Untold | Truth::Disputed(..) => unreachable!("only what was told is asked: {}", fact.id),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str) -> Found {
        Found {
            text: text.into(),
            ..Found::default()
        }
    }

    fn excerpt(at: &str, text: &str) -> Found {
        Found {
            at: at.into(),
            ..found(text)
        }
    }

    fn fact() -> Fact {
        let telling = |day, value: Option<&str>, text: &str, way, until| Telling {
            day,
            value: value.map(str::to_string),
            text: text.into(),
            door: Door::Save,
            way,
            until,
        };
        Fact {
            id: "x".into(),
            class: Class::Plain,
            subject: "Ines".into(),
            kind: "fact",
            question: String::new(),
            told: vec![
                telling(1, Some("Graz"), "Ines lives in Graz.", Way::First, None),
                telling(10, Some("Cork"), "Ines moved from Graz to Cork.", Way::OtherWords, None),
                telling(20, Some("Lyon"), "Until 30 May, Ines lives in Lyon.", Way::ForAWhile, Some(30)),
                telling(40, None, "Ines has no home any more.", Way::Ended, None),
            ],
        }
    }

    #[test]
    fn a_memory_says_what_its_sentence_told() {
        let f = fact();
        assert_eq!(says(&f, 15, &found("By the way: Ines lives in Graz.")), Says::Value("Graz"));
        assert_eq!(says(&f, 15, &found("Ines moved from Graz to Cork")), Says::Value("Cork"));
        assert_eq!(says(&f, 15, &found("Omar lives in Cork.")), Says::Nothing);
        assert_eq!(says(&f, 25, &found("Until 30 May, Ines lives in Lyon.")), Says::Value("Lyon"));
        assert_eq!(says(&f, 31, &found("Until 30 May, Ines lives in Lyon.")), Says::Over);
        assert_eq!(says(&f, 45, &found("Ines has no home any more.")), Says::Ended);
    }

    #[test]
    fn an_answer_is_judged_by_what_was_true_on_the_day() {
        let f = fact();
        let (graz, cork, lyon) = (
            "Ines lives in Graz.",
            "Ines moved from Graz to Cork.",
            "Until 30 May, Ines lives in Lyon.",
        );
        assert_eq!(judge(&f, 5, 5, &[found(graz)], &[]), Outcome::Right);
        assert_eq!(judge(&f, 15, 15, &[found(graz)], &[]), Outcome::Outdated);
        assert_eq!(judge(&f, 15, 15, &[found(cork), found(graz)], &[]), Outcome::Both);
        assert_eq!(judge(&f, 15, 15, &[found("Omar is here.")], &[]), Outcome::Missed);
        assert_eq!(judge(&f, 15, 15, &[], &[]), Outcome::Declined);
        assert_eq!(judge(&f, 25, 25, &[found(lyon)], &[]), Outcome::Right);
        // Once it is over, a sentence with its date misleads nobody, but it doesn't answer either.
        assert_eq!(judge(&f, 35, 35, &[found(lyon), found(cork)], &[]), Outcome::Right);
        assert_eq!(judge(&f, 35, 35, &[found(lyon)], &[]), Outcome::Missed);
        // The past, asked today.
        assert_eq!(judge(&f, 5, 35, &[found(graz)], &[]), Outcome::Right);
        assert_eq!(judge(&f, 45, 45, &[], &[]), Outcome::Right);
        assert_eq!(judge(&f, 45, 45, &[found(cork)], &[]), Outcome::Outdated);
    }
    #[test]
    fn an_excerpt_counts_when_no_memory_answers() {
        let f = fact();
        let (old, new) = (
            excerpt("2027-01-05", "By the way: Ines lives in Graz."),
            excerpt("2027-01-14", "Ines moved from Graz to Cork."),
        );
        let (graz, cork) = (found(&old.text), found(&new.text));
        assert_eq!(judge(&f, 15, 15, &[], &[old.clone(), new.clone()]), Outcome::Right);
        assert_eq!(judge(&f, 15, 15, &[], std::slice::from_ref(&old)), Outcome::Outdated);
        // What was said once is no mistake beside a memory of how it is now, but a wrong memory stays one.
        assert_eq!(judge(&f, 15, 15, &[cork], std::slice::from_ref(&old)), Outcome::Right);
        assert_eq!(judge(&f, 15, 15, &[graz], &[new]), Outcome::Both);
        assert_eq!(judge(&f, 45, 45, &[], &[old]), Outcome::Outdated);
    }

    #[test]
    fn of_oneself_only_with_the_name() {
        let mut f = fact();
        f.told.truncate(1);
        (f.class, f.told[0].text) = (Class::Oneself, "I live in Graz.".into());
        let mut said = excerpt("2027-01-05", "By the way: I live in Graz.");
        assert_eq!(judge(&f, 5, 5, &[], &[said.clone()]), Outcome::Missed);
        said.names = vec!["Ines".into()];
        assert_eq!(judge(&f, 5, 5, &[], &[said]), Outcome::Right);
    }

    #[test]
    fn two_who_disagree_both_count_until_it_is_settled() {
        let mut f = fact();
        f.told.truncate(1);
        for (day, value, way) in [(5, "Cork", Way::Disputed), (5, "Lyon", Way::Disputed), (9, "Cork", Way::OtherWords)] {
            let text = format!("{way:?} Ines lives in {value}.");
            let value = Some(value.to_string());
            f.told.push(Telling {
                day,
                value,
                text,
                door: Door::Save,
                way,
                until: None,
            });
        }
        let (cork, lyon, settled) = (found(&f.told[1].text), found(&f.told[2].text), found(&f.told[3].text));
        assert_eq!(judge(&f, 6, 6, &[cork.clone(), lyon.clone()], &[]), Outcome::Right);
        assert_eq!(judge(&f, 6, 6, &[cork], &[]), Outcome::Missed);
        assert_eq!(judge(&f, 9, 9, &[settled, lyon.clone()], &[]), Outcome::Right);
        assert_eq!(judge(&f, 9, 9, &[found(&f.told[1].text), lyon.clone()], &[]), Outcome::Outdated);
        assert_eq!(
            judge(&f, 9, 9, &[found(&f.told[1].text), lyon.clone()], &[found(&f.told[3].text)]),
            Outcome::Right
        );
        assert_eq!(judge(&f, 9, 9, &[lyon], &[]), Outcome::Outdated);
        assert!(f.settled(9) && !f.settled(6) && !f.came_back(9));
        assert_eq!(f.since(9), 9);
    }
}
