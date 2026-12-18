//! Grammatical arguments that can survive a change in wording.

use super::{calendar_word, event_term, occurrence::DayProof, terms, BTreeSet};

pub(super) struct Action {
    pub predicate: String,
    pub raw_predicate: String,
    pub wording: BTreeSet<String>,
    pub actor: BTreeSet<String>,
    pub object: BTreeSet<String>,
    pub head: Option<String>,
    pub elided_object: bool,
    pub date: DayProof,
    pub arguments: Vec<Argument>,
    pub noun_predicate: bool,
    pub ordinal: Option<u8>,
}

pub(super) struct Argument {
    pub relation: String,
    pub terms: BTreeSet<String>,
    pub head: Option<String>,
}

pub(super) fn obliques(words: &[&str]) -> Vec<Argument> {
    let relation = |w: &str| {
        matches!(
            w,
            "along" | "at" | "by" | "for" | "from" | "in" | "into" | "of" | "off" | "on" | "onto" | "to" | "with"
        )
    };
    words
        .iter()
        .enumerate()
        .filter_map(|(i, &w)| {
            if !relation(w) {
                return None;
            }
            let end = (i + 1..words.len())
                .find(|&j| {
                    relation(words[j])
                        || calendar_word(words, j)
                        || matches!(words[j], "and" | "or" | "but" | "while" | "before" | "after" | "since")
                })
                .unwrap_or(words.len());
            let phrase = &words[i + 1..end];
            let anchors = terms(phrase.iter().copied());
            let head = phrase.last().map(|w| event_term(w)).filter(|head| anchors.contains(head));
            (!anchors.is_empty()).then_some(Argument {
                relation: w.into(),
                terms: anchors,
                head,
            })
        })
        .collect()
}

pub(super) fn leading_location(words: &[&str]) -> Option<Argument> {
    if matches!(words.first(), Some(&("at" | "in"))) {
        obliques(words)
            .into_iter()
            .next()
            .filter(|arg| matches!(arg.relation.as_str(), "at" | "in"))
    } else {
        None
    }
}

impl Argument {
    pub(super) fn origin_is(&self, actor: &BTreeSet<String>) -> bool {
        self.relation == "from" && !actor.is_empty() && *actor == self.terms
    }

    pub(super) fn context(&self) -> bool {
        matches!(
            self.relation.as_str(),
            "along" | "at" | "for" | "in" | "of" | "on" | "onto" | "to" | "with"
        )
    }

    pub(super) fn target(&self) -> bool {
        matches!(self.relation.as_str(), "in" | "into" | "on" | "onto" | "to")
    }

    pub(super) fn instrument(&self) -> bool {
        self.relation == "with"
    }

    fn directional(&self) -> bool {
        matches!(self.relation.as_str(), "from" | "off" | "to" | "into" | "onto")
    }

    fn same_direction(&self, observed: &Self) -> bool {
        (self.relation == observed.relation
            || matches!(
                (self.relation.as_str(), observed.relation.as_str()),
                ("off", "from") | ("from", "off")
            ))
            && self.names_object(observed.head.as_deref(), &observed.terms)
    }

    pub(super) fn same_context(&self, observed: &Self) -> bool {
        self.relation == observed.relation && self.names_object(observed.head.as_deref(), &observed.terms)
    }

    pub(super) fn same_location(&self, observed: &Self) -> bool {
        matches!(self.relation.as_str(), "at" | "in")
            && matches!(observed.relation.as_str(), "at" | "in")
            && self.names_object(observed.head.as_deref(), &observed.terms)
    }

    pub(super) fn names_object(&self, head: Option<&str>, anchors: &BTreeSet<String>) -> bool {
        head.is_some() && self.head.as_deref() == head && self.terms.is_subset(anchors)
    }

    pub(super) fn matches_head(&self, head: Option<&str>, anchors: &BTreeSet<String>) -> bool {
        head.is_some() && self.head.as_deref() == head && anchors.is_subset(&self.terms)
    }

    pub(super) fn of_content(&self, container: Option<&str>, head: Option<&str>, anchors: &BTreeSet<String>) -> bool {
        self.relation == "of"
            && container.is_some_and(|c| {
                matches!(
                    c,
                    "roll"
                        | "batch"
                        | "set"
                        | "pair"
                        | "box"
                        | "pack"
                        | "bag"
                        | "jar"
                        | "tin"
                        | "lot"
                        | "sampl"
                        | "collect"
                        | "seri"
                        | "piec"
                        | "run"
                ) || crate::read::recall::decision::lexicon::semantic::is_container_noun(c)
            })
            && self.names_object(head, anchors)
    }

    pub(super) fn alternative_object(&self, verb: &str) -> bool {
        // Some verbs can take the surface or container as their direct
        // object ("scraped the bowl" / "scraped residue off the bowl").
        match verb {
            "clean" | "clear" | "drain" | "empti" | "scrape" | "strip" | "unload" => {
                matches!(self.relation.as_str(), "from" | "off")
            }
            "cover" | "fill" | "load" | "pack" => {
                matches!(self.relation.as_str(), "in" | "into" | "on" | "onto")
            }
            _ => false,
        }
    }
}

/// A deverbal noun can share a productive suffix with its verb. Require a
/// substantial lexical base and leave the actor and argument checks to the caller.
pub(super) fn deverbal_base(word: &str) -> Option<String> {
    if let Some(base) = word.strip_suffix("ification").filter(|base| base.len() >= 3) {
        return Some(event_term(&format!("{base}ify")));
    }
    ["ation", "ition", "ssion", "sion", "tion", "ment", "ance", "ence", "al"]
        .iter()
        .any(|suffix| word.strip_suffix(suffix).is_some_and(|base| base.len() >= 4))
        .then(|| event_term(word))
}

pub(super) fn non_gerund_ing(w: &str) -> bool {
    matches!(
        w,
        "spring"
            | "morning"
            | "evening"
            | "ceiling"
            | "building"
            | "string"
            | "thing"
            | "nothing"
            | "something"
            | "everything"
            | "anything"
            | "during"
            | "bring"
            | "swing"
            | "sterling"
            | "pudding"
            | "shilling"
            | "herring"
            | "sibling"
            | "wedding"
            | "meeting"
            | "briefing"
            | "hearing"
    )
}

pub(super) fn known_verb_stem(stem: &str) -> bool {
    matches!(
        stem,
        "assembl"
            | "build"
            | "bui"
            | "cut"
            | "deliv"
            | "finish"
            | "inspect"
            | "instal"
            | "measur"
            | "open"
            | "paint"
            | "publish"
            | "remov"
            | "reopen"
            | "repair"
            | "return"
            | "send"
            | "sign"
            | "approv"
            | "start"
            | "stop"
            | "submit"
            | "take"
            | "test"
    )
}

pub(super) fn possessive(w: &str) -> bool {
    matches!(w, "my" | "your" | "his" | "her" | "its" | "our" | "their")
}

pub(super) fn ordinal(words: &[&str]) -> Option<u8> {
    let word = words.iter().find(|w| !matches!(**w, "a" | "an" | "the") && !possessive(w))?;
    match *word {
        "first" | "1st" => Some(1),
        "second" | "2nd" => Some(2),
        "third" | "3rd" => Some(3),
        _ => None,
    }
}

impl Action {
    pub(super) fn matches(&self, observed: &Self) -> bool {
        if !self.same_predicate(observed) || !self.actor.is_empty() && self.actor != observed.actor || !self.directions_match(observed) {
            return false;
        }
        // A state change can be reported intransitively. The affected
        // thing in "the session ending" is the subject of "the session
        // ended". Require the entire subject and no competing object.
        if self.actor.is_empty()
            && !self.object.is_empty()
            && observed.object.is_empty()
            && self.object == observed.actor
            && matches!(
                self.predicate.as_str(),
                "open" | "close" | "begin" | "start" | "stop" | "end" | "finish"
            )
        {
            return true;
        }
        (self.object.is_subset(&observed.object) && self.head.as_ref().is_none_or(|head| observed.head.as_ref() == Some(head)))
            || (!self.object.is_empty()
                && self.head.is_some()
                && observed
                    .arguments
                    .iter()
                    .any(|arg| arg.of_content(observed.head.as_deref(), self.head.as_deref(), &self.object)))
    }

    pub(super) fn same_predicate(&self, observed: &Self) -> bool {
        self.predicate == observed.predicate
            || (!(self.object.is_empty() && self.head.is_none())
                && !self.raw_predicate.is_empty()
                && !observed.raw_predicate.is_empty()
                && crate::read::recall::decision::lexicon::semantic::related(&self.raw_predicate, &observed.raw_predicate))
            || self.predicate == "decid"
                && matches!(
                    observed.predicate.as_str(),
                    "approv" | "reject" | "choos" | "select" | "pick" | "accept" | "declin"
                )
            || self.noun_predicate
                && self
                    .predicate
                    .strip_suffix("tr")
                    .is_some_and(|base| observed.predicate.strip_suffix('t') == Some(base))
            || observed.noun_predicate
                && observed
                    .predicate
                    .strip_suffix("tr")
                    .is_some_and(|base| self.predicate.strip_suffix('t') == Some(base))
    }

    pub(super) fn directions_match(&self, observed: &Self) -> bool {
        self.arguments
            .iter()
            .filter(|arg| arg.directional() && arg.head.is_some())
            .all(|requested| {
                observed.arguments.iter().any(|found| requested.same_direction(found))
                    || self.predicate == "remov"
                        && observed.predicate == "remov"
                        && requested.relation == "off"
                        && !observed.arguments.iter().any(|arg| arg.directional())
                        && observed
                            .arguments
                            .iter()
                            .any(|found| found.relation == "on" && requested.names_object(found.head.as_deref(), &found.terms))
            })
    }

    pub(super) fn asserts_label(&self, head: &str) -> bool {
        match self.predicate.as_str() {
            "occur" | "happen" | "take" => self.actor.contains(head),
            "open" | "close" => self.actor.contains(head) || self.head.as_deref() == Some(head),
            "hold" | "host" | "attend" | "celebr" | "finish" | "conduct" | "perform" => self.head.as_deref() == Some(head),
            _ => false,
        }
    }
}
