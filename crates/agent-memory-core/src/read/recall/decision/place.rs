//! Evaluate a scoped place relation in the caller's visible snapshot.

use super::{attribute, Decision, Memory};
use crate::model::{
    enums::{Kind, Status},
    predicates,
};
use crate::read::recall::pack::GIST_MAX;
use crate::text::fts::{self, FtsToken};

const MAX_QUERY: usize = 384;
const MAX_TOKENS: usize = 48;

mod field;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tense {
    Present,
    Past,
}

#[derive(Clone, Copy)]
enum Relation<'a> {
    Residence { settlement: bool },
    Storage { item: &'a [Word<'a>], possessive: bool },
}

struct Request<'a> {
    actor: &'a [Word<'a>],
    relation: Relation<'a>,
    tense: Tense,
    scope: &'a [Word<'a>],
    // All supplied spellings are for the one already resolved identity.
    aliases: Vec<Vec<FtsToken>>,
}

struct Word<'a> {
    lower: String,
    raw: &'a str,
    possessive: bool,
}

impl Word<'_> {
    fn is(&self, word: &str) -> bool {
        self.lower == word
    }
}

fn words(text: &str) -> Vec<Word<'_>> {
    let tokens = fts::unicode61(text);
    tokens
        .iter()
        .enumerate()
        .map(|(i, t)| Word {
            lower: t.text.clone(),
            raw: &text[t.start..t.end],
            possessive: t.text == "s" && i > 0 && matches!(&text[tokens[i - 1].end..t.start], "'" | "’"),
        })
        .collect()
}

// A fronted time or purpose phrase scopes the same question or assertion
// as a trailing one. Only the clause immediately after the comma can use it.
fn scoped_words(text: &str) -> Vec<Word<'_>> {
    if let Some((front, body)) = text.split_once(',') {
        let scope = words(front);
        if scope.first().is_some_and(scope_marker) && scope.len() > 1 {
            let mut assertion = words(body);
            assertion.extend(scope);
            return assertion;
        }
    }
    words(text)
}

fn equal(a: &[Word<'_>], b: &[Word<'_>]) -> bool {
    a.iter()
        .map(|w| (&w.lower, w.possessive))
        .eq(b.iter().map(|w| (&w.lower, w.possessive)))
}

fn article(word: &Word<'_>) -> bool {
    matches!(word.lower.as_str(), "a" | "an" | "the")
}

fn habit(word: &Word<'_>) -> bool {
    matches!(
        word.lower.as_str(),
        "current" | "currently" | "usually" | "normally" | "typically" | "regularly" | "now"
    )
}

fn without_habit<'a>(words: &'a [Word<'a>]) -> &'a [Word<'a>] {
    let start = words.iter().take_while(|w| habit(w)).count();
    let tail = &words[start..];
    &tail[..tail.len() - tail.iter().rev().take_while(|w| habit(w)).count()]
}

fn residence(word: &Word<'_>) -> bool {
    matches!(
        word.lower.as_str(),
        "live" | "lives" | "lived" | "living" | "reside" | "resides" | "resided" | "residing"
    )
}

fn home_field(words: &[Word<'_>]) -> bool {
    match without_habit(words) {
        [field] => matches!(field.lower.as_str(), "home" | "residence"),
        [class, of, residence] => matches!(class.lower.as_str(), "town" | "city" | "village") && of.is("of") && residence.is("residence"),
        _ => false,
    }
}

fn storage(word: &Word<'_>) -> bool {
    matches!(
        word.lower.as_str(),
        "keep"
            | "keeps"
            | "kept"
            | "keeping"
            | "store"
            | "stores"
            | "stored"
            | "storing"
            | "stash"
            | "stashes"
            | "stashed"
            | "stashing"
            | "stow"
            | "stows"
            | "stowed"
            | "stowing"
    )
}

fn past(word: &Word<'_>) -> bool {
    matches!(word.lower.as_str(), "lived" | "resided")
}

fn locative(word: &Word<'_>) -> bool {
    matches!(
        word.lower.as_str(),
        "in" | "inside" | "at" | "on" | "under" | "underneath" | "above" | "below" | "behind" | "beside" | "within" | "by" | "near"
    )
}

fn scope_marker(word: &Word<'_>) -> bool {
    matches!(
        word.lower.as_str(),
        "for" | "after" | "before" | "during" | "since" | "until" | "when" | "while"
    )
}

fn with_scope<'a>(words: &'a [Word<'a>]) -> (&'a [Word<'a>], &'a [Word<'a>]) {
    words.split_at(words.iter().position(scope_marker).unwrap_or(words.len()))
}

fn coordination(word: &Word<'_>) -> bool {
    matches!(word.lower.as_str(), "and" | "or" | "but" | "nor" | "except" | "rather" | "instead")
}

fn name_spelling(name: &[Word<'_>], spelling: &[FtsToken]) -> bool {
    !name.is_empty() && name.iter().map(|w| &w.lower).eq(spelling.iter().map(|t| &t.text))
}

fn name_phrase(name: &[Word<'_>]) -> bool {
    (1..=5).contains(&name.len())
        && name.iter().all(|w| {
            w.raw.starts_with(char::is_alphabetic)
                && !w.possessive
                && !matches!(
                    w.lower.as_str(),
                    "i" | "it" | "we" | "you" | "he" | "she" | "they" | "the" | "a" | "an" | "this" | "that"
                )
        })
}

fn noun_phrase<'a>(item: &'a [Word<'a>]) -> Option<&'a [Word<'a>]> {
    let item = &item[usize::from(item.first().is_some_and(article))..];
    (!item.is_empty()
        && item.len() <= 12
        && !item.iter().any(|w| {
            coordination(w)
                || w.possessive
                || scope_marker(w)
                || locative(w)
                || matches!(
                    w.lower.as_str(),
                    "it" | "them" | "this" | "that" | "my" | "our" | "your" | "their" | "his" | "her"
                )
        }))
    .then_some(item)
}

impl<'a> Request<'a> {
    fn parse(words: &'a [Word<'a>], names: &[String], historical: bool) -> Option<Self> {
        let words = &words[usize::from(words.first().is_some_and(|w| w.is("please")))..];
        let (aux, tail, settlement, field_only) = match words {
            [ask, aux, tail @ ..] if ask.is("where") => (aux, tail, false, false),
            [ask, aux, tail @ ..] if ask.is("what") && matches!(aux.lower.as_str(), "is" | "was") => (aux, tail, false, true),
            [ask, class, aux, tail @ ..]
                if matches!(ask.lower.as_str(), "what" | "which")
                    && matches!(class.lower.as_str(), "town" | "city" | "village" | "municipality") =>
            {
                (aux, tail, true, false)
            }
            [prefix, ask, class, aux, tail @ ..]
                if prefix.is("in")
                    && matches!(ask.lower.as_str(), "what" | "which")
                    && matches!(class.lower.as_str(), "town" | "city" | "village" | "municipality") =>
            {
                (aux, tail, true, false)
            }
            _ => return None,
        };
        let tense = match aux.lower.as_str() {
            "does" | "do" | "is" | "are" | "can" => Tense::Present,
            "did" | "was" | "were" => Tense::Past,
            _ => return None,
        };
        let (body, scope) = with_scope(tail);
        if scope.len() == 1 || body.is_empty() || words.len() > MAX_TOKENS || words.iter().any(coordination) {
            return None;
        }
        let (actor, relation) = match aux.lower.as_str() {
            "can" | "do" if !settlement && matches!(body, [i, find, ..] if matches!(i.lower.as_str(), "i" | "we") && find.is("find")) => {
                let (actor, item) = possessive(&body[2..])?;
                (
                    actor,
                    Relation::Storage {
                        item: noun_phrase(item)?,
                        possessive: true,
                    },
                )
            }
            "do" | "does" | "did" => {
                let verb = body.iter().position(|w| residence(w) || storage(w))?;
                let actor = without_habit(&body[..verb]);
                let object = without_habit(&body[verb + 1..]);
                if residence(&body[verb]) && (object.is_empty() || matches!(object, [prep] if prep.is("in"))) {
                    (actor, Relation::Residence { settlement })
                } else if storage(&body[verb]) && !settlement && tense == Tense::Present {
                    (
                        actor,
                        Relation::Storage {
                            item: noun_phrase(object)?,
                            possessive: false,
                        },
                    )
                } else {
                    return None;
                }
            }
            "is" | "are" | "was" | "were" => {
                if let Some((actor, field)) = possessive(body) {
                    if home_field(field) {
                        (actor, Relation::Residence { settlement })
                    } else if !settlement && !field_only && tense == Tense::Present {
                        let field = without_habit(field);
                        let item = field
                            .split_last()
                            .filter(|(w, _)| storage(w))
                            .map_or(field, |(_, item)| without_habit(item));
                        (
                            actor,
                            Relation::Storage {
                                item: noun_phrase(item)?,
                                possessive: true,
                            },
                        )
                    } else {
                        return None;
                    }
                } else {
                    let (verb, actor) = without_habit(body).split_last()?;
                    if field_only || !matches!(verb.lower.as_str(), "living" | "residing") {
                        return None;
                    }
                    (without_habit(actor), Relation::Residence { settlement })
                }
            }
            _ => return None,
        };
        let mut aliases: Vec<_> = names.iter().map(|name| fts::unicode61(name)).collect();
        let named = if aliases.is_empty() {
            name_phrase(actor)
        } else {
            aliases.iter().any(|name| name_spelling(actor, name))
        };
        if !named {
            return None;
        }
        // A historical selector can constrain the question. It cannot
        // substitute a different spelling in the assertion itself.
        if historical {
            aliases.clear();
        }
        Some(Self {
            actor,
            relation,
            tense,
            scope,
            aliases,
        })
    }

    fn actor(&self, words: &[Word<'_>]) -> bool {
        equal(self.actor, words)
            && (self.actor.iter().all(|w| w.raw.starts_with(char::is_uppercase))
                || words.iter().all(|w| w.raw.starts_with(char::is_uppercase)))
            || self.aliases.iter().any(|name| name_spelling(words, name))
    }

    fn actor_prefix<'b>(&self, words: &'b [Word<'b>]) -> Option<&'b [Word<'b>]> {
        (1..=words.len().min(5))
            .rev()
            .find(|&n| self.actor(&words[..n]))
            .map(|n| &words[n..])
    }

    fn owns(&self, words: &[Word<'_>], item: &[Word<'_>], required: bool) -> bool {
        let ownership = possessive(words)
            .map(|(name, rest)| (self.actor(name), rest))
            .or_else(|| match words {
                [whose, own, rest @ ..] if matches!(whose.lower.as_str(), "his" | "her" | "their") && own.is("own") => Some((true, rest)),
                _ => None,
            });
        let (owner, words) = ownership.unwrap_or((!required, words));
        fn norm_spare(w: &str) -> &str {
            match w {
                "extra" | "spare" | "backup" | "reserve" | "replacement" => "spare",
                other => other,
            }
        }
        let spare_eq = |a: &Word<'_>, b: &Word<'_>| norm_spare(&a.lower) == norm_spare(&b.lower) && a.possessive == b.possessive;
        owner
            && noun_phrase(words).is_some_and(|object| {
                equal(object, item)
                    || object.len() == item.len()
                        && object.last().zip(item.last()).is_some_and(|(a, b)| a.lower == b.lower)
                        && object.iter().zip(item).all(|(a, b)| spare_eq(a, b))
            })
    }

    fn statement(&self, words: &[Word<'_>], uncertain: bool) -> Option<Statement> {
        let rest = self.actor_prefix(words)?;
        match self.relation {
            Relation::Residence { settlement } => self.residence(rest, uncertain, settlement),
            Relation::Storage {
                item,
                possessive: required,
            } => self.storage(rest, item, required, uncertain),
        }
    }

    fn residence(&self, rest: &[Word<'_>], uncertain: bool, settlement: bool) -> Option<Statement> {
        let rest = without_habit(rest);
        let (tense, tail, nominal) = match rest {
            [verb, link, tail @ ..]
                if matches!(verb.lower.as_str(), "moved" | "relocated")
                    && matches!(link.lower.as_str(), "to" | "from" | "into" | "out") =>
            {
                return Some(
                    if self.tense == Tense::Present && !uncertain && equal(with_scope(tail).1, self.scope) {
                        Statement::Transition
                    } else {
                        Statement::Related
                    },
                );
            }
            [owner, ..] if owner.possessive => {
                let at = rest
                    .iter()
                    .position(|w| matches!(w.lower.as_str(), "is" | "was" | "isn" | "wasn"))?;
                if !home_field(&rest[1..at]) {
                    return None;
                }
                (copular_tense(&rest[at]), without_habit(&rest[at + 1..]), true)
            }
            [aux, tail @ ..]
                if matches!(aux.lower.as_str(), "is" | "was" | "isn" | "wasn")
                    && matches!(tail, [art, resident, link, ..] if article(art) && resident.is("resident") && link.is("of")) =>
            {
                (copular_tense(aux), &tail[3..], true)
            }
            [aux, tail @ ..]
                if uncertain
                    && matches!(aux.lower.as_str(), "is" | "was" | "isn" | "wasn")
                    && tail.windows(2).any(|p| p[0].is("resident") && p[1].is("of")) =>
            {
                return Some(Statement::Blocked);
            }
            _ => {
                let (tense, tail) = self.residence_verb(rest, uncertain)?;
                (tense, tail, false)
            }
        };
        let (place, scope) = with_scope(tail);
        let (prep, candidate) = split_place(place);
        if !equal(scope, self.scope) || tense != self.tense {
            return Some(Statement::Related);
        }
        if uncertain {
            return Some(Statement::Blocked);
        }
        if !nominal && !matches!(prep, "in" | "inside" | "at" | "within") {
            return Some(Statement::Related);
        }
        Some(place_value(candidate, settlement).map_or(Statement::Related, |value| Statement::Value(value, String::new())))
    }

    fn residence_verb<'b>(&self, rest: &'b [Word<'b>], uncertain: bool) -> Option<(Tense, &'b [Word<'b>])> {
        let at = rest.iter().position(residence)?;
        let prefix = without_habit(&rest[..at]);
        let tense = match prefix {
            [] if !matches!(rest[at].lower.as_str(), "living" | "residing") => {
                if past(&rest[at]) {
                    Tense::Past
                } else {
                    Tense::Present
                }
            }
            [aux] if matches!(aux.lower.as_str(), "is" | "was") && matches!(rest[at].lower.as_str(), "living" | "residing") => {
                copular_tense(aux)
            }
            [used, to] if used.is("used") && to.is("to") => Tense::Past,
            [adverb] if matches!(adverb.lower.as_str(), "formerly" | "previously" | "once") && past(&rest[at]) => Tense::Past,
            [_, ..] if uncertain => self.tense,
            _ => return None,
        };
        Some((tense, without_habit(&rest[at + 1..])))
    }

    fn storage(&self, rest: &[Word<'_>], item: &[Word<'_>], required: bool, uncertain: bool) -> Option<Statement> {
        let rest = without_habit(rest);
        let verb = rest.iter().position(storage)?;
        let (prefix_scope, tail) = if rest.first().is_some_and(|w| w.possessive) {
            if !required {
                return None;
            }
            let at = rest
                .iter()
                .position(|w| matches!(w.lower.as_str(), "is" | "are" | "was" | "were"))?;
            if !noun_phrase(&rest[1..at]).is_some_and(|object| equal(object, item)) {
                return None;
            }
            if !matches!(rest[at].lower.as_str(), "is" | "are") || !matches!(rest[verb].lower.as_str(), "kept" | "stored" | "stashed") {
                return Some(Statement::Related);
            }
            if !uncertain && (at >= verb || !rest[at + 1..verb].iter().all(habit)) {
                return Some(Statement::Related);
            }
            (&[][..], without_habit(&rest[verb + 1..]))
        } else {
            let tail = without_habit(&rest[verb + 1..]);
            let end = tail.iter().position(locative).unwrap_or(tail.len());
            let (object, place) = tail.split_at(end);
            let (object, prefix_scope) = with_scope(object);
            if !self.owns(object, item, required) {
                return None;
            }
            let (_, scope) = with_scope(place);
            // Qualify the same storage assertion, either through its item
            // or through its locative phrase. Two scopes need more parsing.
            if !prefix_scope.is_empty() && (!scope.is_empty() || !equal(prefix_scope, self.scope)) {
                return Some(Statement::Related);
            }
            if !rest[..verb].is_empty() && (uncertain || !rest[..verb].iter().all(habit)) {
                return Some(if uncertain { Statement::Blocked } else { Statement::Related });
            }
            if !matches!(
                rest[verb].lower.as_str(),
                "keep" | "keeps" | "store" | "stores" | "stash" | "stashes" | "stow" | "stows"
            ) {
                return Some(Statement::Related);
            }
            (prefix_scope, place)
        };
        let (place, scope) = with_scope(tail);
        if prefix_scope.is_empty() && !equal(scope, self.scope) {
            return Some(Statement::Related);
        }
        if uncertain {
            return Some(Statement::Blocked);
        }
        let (prep, candidate) = split_place(place);
        if prep.is_empty() {
            return Some(Statement::Related);
        }
        Some(place_value(candidate, false).map_or(Statement::Related, |value| Statement::Value(value, canonical_prep(prep).to_owned())))
    }
}

fn copular_tense(word: &Word<'_>) -> Tense {
    if matches!(word.lower.as_str(), "was" | "wasn") {
        Tense::Past
    } else {
        Tense::Present
    }
}

// Return the value independently of the locative particle, which is part
// of location equality for storage (on a shelf and under it differ).
fn split_place<'a>(words: &'a [Word<'a>]) -> (&'a str, &'a [Word<'a>]) {
    match words {
        [first, tail @ ..] if locative(first) => (&first.lower, tail),
        _ => ("", words),
    }
}

fn place_value(words: &[Word<'_>], settlement: bool) -> Option<String> {
    let determiner = |w: &Word<'_>| article(w) || matches!(w.lower.as_str(), "his" | "her" | "their" | "its");
    let nominal = &words[usize::from(words.first().is_some_and(determiner))..];
    let head = nominal.first()?;
    let named = head.raw.starts_with(char::is_uppercase) || words.iter().skip(1).any(|w| w.raw.starts_with(char::is_uppercase));
    let definite = words.first().is_some_and(|w| determiner(w) || w.is("home"));
    let vague = words.iter().any(|w| {
        coordination(w)
            || habit(w)
            || matches!(
                w.lower.as_str(),
                "there"
                    | "here"
                    | "away"
                    | "somewhere"
                    | "anywhere"
                    | "nowhere"
                    | "nearby"
                    | "same"
                    | "unknown"
                    | "unclear"
                    | "unspecified"
                    | "unconfirmed"
                    | "possibly"
                    | "probably"
                    | "maybe"
                    | "perhaps"
                    | "right"
                    | "when"
                    | "while"
                    | "because"
            )
    });
    let temporal = matches!(
        head.lower.as_str(),
        "morning" | "afternoon" | "evening" | "night" | "noon" | "midnight" | "daytime" | "nighttime" | "weekend"
    ) || words.len() == 1
        && (crate::read::recall::temporal::month_of(&head.lower).is_some()
            || crate::read::recall::temporal::weekday_of(head.lower.trim_end_matches('s')).is_some());
    let conditional = matches!(nominal, [noun, link, ..]
        if matches!(noun.lower.as_str(), "case" | "event") && link.is("of"));
    if words.len() > 14
        || vague
        || temporal
        || conditional
        || locative(head)
        || words.last().is_some_and(|w| article(w) || locative(w))
        || (!named && (!definite || settlement))
        || head.lower.chars().all(char::is_numeric)
    {
        return None;
    }
    Some(
        words
            .iter()
            .filter(|w| !article(w))
            .map(|w| w.lower.as_str())
            .collect::<Vec<_>>()
            .join(" "),
    )
}

fn canonical_prep(prep: &str) -> &str {
    match prep {
        "inside" | "within" => "in",
        "underneath" => "under",
        other => other,
    }
}

fn possessive<'a>(words: &'a [Word<'a>]) -> Option<(&'a [Word<'a>], &'a [Word<'a>])> {
    let pos = words.iter().position(|w| w.possessive)?;
    (pos > 0).then(|| (&words[..pos], &words[pos + 1..]))
}

enum Statement {
    Value(String, String),
    Transition,
    Blocked,
    Related,
}

fn doubt(text: &str) -> bool {
    let tokens = fts::unicode61(text);
    attribute::is_prospective_or_denied(&tokens)
        || tokens.iter().any(|t| {
            matches!(
                t.text.as_str(),
                "maybe"
                    | "perhaps"
                    | "probably"
                    | "possibly"
                    | "whether"
                    | "allegedly"
                    | "supposedly"
                    | "reported"
                    | "reportedly"
                    | "apparently"
                    | "rumored"
                    | "rumoured"
                    | "uncertain"
                    | "seems"
                    | "unconfirmed"
            )
        })
        || text.contains(['?', '？'])
}

fn plain(text: &str) -> bool {
    !text.contains([':', '"', '“', '”', '«', '»', '…', '(', ')', '[', ']', '/', '\\', '�']) && !text.contains("...")
}

fn witness(request: &Request<'_>, row: &Memory) -> Option<Statement> {
    if row.stale || row.status != Status::Active || !matches!(row.kind(), Kind::Observation | Kind::Fact) {
        return None;
    }
    let mut result = None;
    let mut clauses = row
        .text
        .trim()
        .split_inclusive(['.', ';', '!', '?', '\n', '。', '！', '？'])
        .peekable();
    while let Some(clause) = clauses.next() {
        let clause = clause.trim();
        let words = scoped_words(clause);
        if words.len() > MAX_TOKENS {
            continue;
        }
        let uncertain = !plain(clause)
            || doubt(clause)
            || words.iter().any(coordination)
            // A short capitalized token before an internal period may
            // abbreviate part of a name. Keep the whole named place intact.
            || clauses.peek().is_some()
                && clause.ends_with('.')
                && words.last().is_some_and(|w| w.raw.len() <= 3 && w.raw.starts_with(char::is_uppercase));
        match request.statement(&words, uncertain) {
            Some(Statement::Value(value, prep)) => {
                if row.text.len() > GIST_MAX || !typed(request, row, &value) {
                    return Some(Statement::Blocked);
                }
                if matches!(&result, Some(Statement::Value(prior, locative)) if prior != &value || locative != &prep) {
                    return Some(Statement::Blocked);
                }
                result = Some(Statement::Value(value, prep));
            }
            Some(Statement::Blocked) => return Some(Statement::Blocked),
            Some(Statement::Transition) => result = Some(Statement::Transition),
            Some(Statement::Related) if result.is_none() => result = Some(Statement::Related),
            _ => {}
        }
    }
    result
}

fn typed(request: &Request<'_>, row: &Memory, value: &str) -> bool {
    let Some(t) = &row.triple else { return true };
    if !matches!(request.relation, Relation::Residence { .. })
        || predicates::canonical(&t.predicate) != "LIVES_IN"
        || !request.actor(&words(&t.subject))
    {
        return false;
    }
    let object = words(&t.object);
    place_value(&object, false).is_some_and(|object| object == value)
}

/// The caller supplies only the bounded, already authorized candidate set.
/// The current identity's alternate spellings are usable only in a live read.
pub(super) fn select(query: &str, names: &[String], rows: &[&Memory], historical: bool) -> Option<Decision> {
    let query = query.trim().trim_end_matches(['?', '？', '.']);
    if query.len() > MAX_QUERY || !plain(query) || query.contains(['.', ';', '!', '?', '？']) || doubt(query) {
        return None;
    }
    let words = scoped_words(query);
    if let Some(decision) = field::select(&words, names, rows) {
        return Some(decision);
    }
    let request = Request::parse(&words, names, historical)?;
    let mut answer = None;
    let mut transition = None;
    let mut bound = false;
    let rows = &rows[..rows.len().min(24)];
    for row in rows {
        if rows
            .iter()
            .any(|other| other.status == Status::Active && !other.stale && other.supersedes == Some(row.rid))
        {
            continue;
        }
        match witness(&request, row) {
            Some(Statement::Value(value, prep)) => {
                if answer
                    .as_ref()
                    .is_some_and(|(_, _, prior, locative)| prior != &value || locative != &prep)
                {
                    return Some(Decision::Abstain);
                }
                if answer.as_ref().is_none_or(|(_, date, _, _)| row.valid_from > *date) {
                    answer = Some((row.rid, row.valid_from, value, prep));
                }
            }
            Some(Statement::Blocked) => return Some(Decision::Abstain),
            Some(Statement::Transition) => transition = Some(transition.map_or(row.valid_from, |t: i64| t.max(row.valid_from))),
            Some(Statement::Related) => bound = true,
            None => {}
        }
    }
    match answer {
        Some((rid, date, _, _)) if transition.is_none_or(|moved| moved < date) => Some(Decision::selected(vec![rid], vec![])),
        _ if transition.is_some() || bound && matches!(request.relation, Relation::Residence { .. }) => Some(Decision::Abstain),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
