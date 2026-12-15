//! Single-witness support for actions and preferences of a resolved person.
//! The caller owns eligibility and ranking. A witness has to bind each
//! requested role before its relevance can affect the decision.

use super::{fts, passage_window, Kind, Memory};
use crate::read::recall::pack::GIST_MAX;
use crate::read::recall::temporal::{month_of, weekday_of};
use crate::text::name_key;
use fts::FtsToken as Word;

mod preferred;

const MAX_QUERY_BYTES: usize = 384;
const MAX_TOKENS: usize = 48;

pub(super) fn witness<'a>(query: &str, names: &[String], memory: &'a Memory) -> Option<&'a str> {
    if !matches!(memory.kind(), Kind::Fact | Kind::Event | Kind::Observation | Kind::Preference)
        || memory
            .triple
            .as_ref()
            .is_some_and(|t| !names.iter().any(|name| name_key(name) == name_key(&t.subject)))
    {
        return None;
    }
    witness_in(query, names, &memory.text, memory.kind() == Kind::Preference)
}

fn witness_in<'a>(query: &str, names: &[String], source: &'a str, typed_preference: bool) -> Option<&'a str> {
    if query.len() > MAX_QUERY_BYTES || source.len() != passage_window(source).len() {
        return None;
    }
    let question_words = fts::unicode61(query);
    let mut names: Vec<_> = names
        .iter()
        .take(24)
        .filter(|n| n.len() <= MAX_QUERY_BYTES)
        .map(|name| fts::unicode61(name))
        .collect();
    let literal_actor = names.is_empty();
    if literal_actor {
        names.push(explicit_actor(query, &question_words)?.to_vec());
    }
    let request = Request::parse(query, &question_words, &names)?;
    if typed_preference && !literal_actor {
        if let Some(statement) = preferred::witness(&request, &names, source) {
            return Some(statement);
        }
    }
    let query_action = key(request.action.word);
    let mut matched = None;
    for passage in sentences(source) {
        let words = fts::unicode61(passage);
        // A caveat or discontinuation may qualify a previous sentence.
        // Inspect it even if it is too long to supply a witness itself.
        if passage.contains(['?', '？', '…', '"', '“', '”', '‘'])
            || passage.starts_with('\'')
            || passage.contains("...")
            || words.iter().any(blocked)
        {
            return None;
        }
        let Some(observation) = Claim::parse(passage, &words, &names) else {
            let mentions_actor = words.iter().enumerate().any(|(i, _)| name_prefix(&words[i..], &names).is_some());
            if mentions_actor && words.iter().any(|w| key(w) == query_action) {
                return None;
            }
            continue;
        };
        if !request.action.matches(&observation.action, typed_preference) {
            continue;
        }
        // Every assertion about this action and the anchored object
        // competes, including a conditional or differently placed value.
        if !request.nominal_field && !request.arguments.shares_object(&observation.arguments, query) {
            continue;
        }
        if passage.len() > GIST_MAX
            || words.len() > MAX_TOKENS
            || !request.accepts(&observation)
            || literal_actor && !request.names_in_order(&words)
            || matched.is_some()
        {
            return None;
        }
        matched = Some(passage);
    }
    matched
}

fn sentences(text: &str) -> impl Iterator<Item = &str> {
    let mut start = 0;
    let mut chars = text.char_indices();
    std::iter::from_fn(move || {
        for (i, c) in chars.by_ref() {
            let stop = match c {
                '.' => {
                    let before = text.as_bytes().get(i.wrapping_sub(1));
                    let after = text.as_bytes().get(i + 1);
                    before != Some(&b'.')
                        && after != Some(&b'.')
                        && !before.zip(after).is_some_and(|(a, b)| a.is_ascii_digit() && b.is_ascii_digit())
                }
                '!' | '?' | '\n' | '。' | '！' | '？' => true,
                _ => false,
            };
            if stop {
                let end = i + c.len_utf8();
                let sentence = text[start..end].trim();
                start = end;
                if !sentence.is_empty() {
                    return Some(sentence);
                }
            }
        }
        let last = text[start..].trim();
        start = text.len();
        (!last.is_empty()).then_some(last)
    })
}

fn raw(w: &Word) -> &str {
    &w.text
}

fn article(w: &Word) -> bool {
    matches!(raw(w), "a" | "an" | "the")
}

fn blocked(w: &Word) -> bool {
    const NEGATION: &[&str] = &[
        "not", "never", "no", "t", "cannot", "without", "only", "hardly", "rarely", "seldom", "nothing",
    ];
    const CONTINGENCY: &[&str] = &["if", "unless", "except", "whether", "although", "provided", "assuming", "depending"];
    const MODALITY: &[&str] = &["can", "could", "should", "would", "will", "must", "shall", "may", "might"];
    const DOUBT: &[&str] = &["perhaps", "maybe", "possibly", "probably", "apparently", "allegedly", "reportedly"];
    const NO_VALUE: &[&str] = &[
        "unknown",
        "unspecified",
        "unclear",
        "unconfirmed",
        "unavailable",
        "undetermined",
        "none",
        "tbd",
    ];
    const NONFACTUAL: &[&str] = &["undecided", "pending", "fictional", "rumor", "rumour", "hypothetical"];
    const REVISION: &[&str] = &["formerly", "previously", "discontinued", "mistaken", "incorrect", "instead"];
    const WITHDRAWAL: &[&str] = &["ceased", "quit", "refused", "retracted", "revoked", "abandoned", "switched"];
    const ALTERNATIVE: &[&str] = &["or", "but", "however", "whereas", "rather", "over"];
    [
        NEGATION,
        CONTINGENCY,
        MODALITY,
        DOUBT,
        NO_VALUE,
        NONFACTUAL,
        REVISION,
        WITHDRAWAL,
        ALTERNATIVE,
    ]
    .iter()
    .any(|words| words.contains(&raw(w)))
}

fn auxiliary(w: &Word) -> bool {
    matches!(
        raw(w),
        "do" | "does" | "did" | "has" | "have" | "had" | "is" | "are" | "was" | "were"
    )
}

fn copula(w: &Word) -> bool {
    matches!(raw(w), "is" | "are" | "was" | "were")
}

fn preference(w: &Word) -> bool {
    const PREFER: &[&str] = &["prefer", "prefers", "preferred", "preferring", "preference", "preferences"];
    const FAVOR: &[&str] = &["favor", "favors", "favored", "favoring", "favorite"];
    const FAVOUR: &[&str] = &["favour", "favours", "favoured", "favouring", "favourite"];
    PREFER.contains(&raw(w)) || FAVOR.contains(&raw(w)) || FAVOUR.contains(&raw(w))
}

fn routine(w: &Word) -> bool {
    matches!(
        raw(w),
        "usually" | "normally" | "typically" | "generally" | "routinely" | "habitually" | "always"
    )
}

fn irregular(w: &Word) -> Option<&'static str> {
    Some(match raw(w) {
        "bought" => "buy",
        "chose" | "chosen" => "choose",
        "drove" | "driven" => "drive",
        "did" | "done" => "do",
        "gave" | "given" => "give",
        "went" | "gone" => "go",
        "made" => "make",
        "ran" => "run",
        "sent" => "send",
        "took" | "taken" => "take",
        "wrote" | "written" => "write",
        _ => return None,
    })
}

fn past(w: &Word) -> bool {
    raw(w).ends_with("ed") || irregular(w).is_some()
}

fn key(w: &Word) -> String {
    if preference(w) {
        return "prefer".into();
    }
    let word = irregular(w).unwrap_or(raw(w));
    match fts::stem(word).as_str() {
        "favourit" => "prefer".into(),
        "purchas" | "bui" => "buy".into(),
        "select" => "choos".into(),
        "goe" => "go".into(),
        other => other.into(),
    }
}

fn name_prefix(words: &[Word], names: &[Vec<Word>]) -> Option<usize> {
    names
        .iter()
        .filter(|name| {
            !name.is_empty()
                && words
                    .get(..name.len())
                    .is_some_and(|prefix| prefix.iter().map(raw).eq(name.iter().map(raw)))
        })
        .map(Vec::len)
        .max()
}

fn capitalized(text: &str, w: &Word) -> bool {
    text[w.start..w.end].starts_with(char::is_uppercase)
}

// Multiple named participants can leave entity resolution without a
// unique subject. Inversion identifies a literal actor in this case.
// The other names still have to appear in their own argument roles.
fn explicit_actor<'a>(query: &str, words: &'a [Word]) -> Option<&'a [Word]> {
    let (_, body) = fronted(query, words)?;
    let tail = &body[body.iter().position(auxiliary)? + 1..];
    let i = tail.iter().take_while(|w| capitalized(query, w)).count();
    (i > 0 && raw(&tail[0]) != "i" && tail[i..].iter().any(|w| capitalized(query, w))).then_some(&tail[..i])
}

fn possessive(text: &str, words: &[Word], i: usize) -> bool {
    words
        .get(i)
        .is_some_and(|w| raw(w) == "s" && matches!(&text[words[i - 1].end..w.start], "'" | "’"))
}

const SPATIAL: &[&str] = &[
    "at", "in", "on", "under", "above", "beside", "near", "inside", "outside", "into", "from",
];

fn connector(w: &Word) -> bool {
    const ARGUMENT: &[&str] = &[
        "to",
        "for",
        "of",
        "about",
        "regarding",
        "with",
        "using",
        "by",
        "via",
        "as",
        "because",
    ];
    SPATIAL.contains(&raw(w)) || ARGUMENT.contains(&raw(w)) || restricted(w)
}

fn restricted(w: &Word) -> bool {
    matches!(
        raw(w),
        "before" | "after" | "during" | "while" | "when" | "since" | "until" | "every"
    )
}

fn link_matches(a: &Word, b: &Word) -> bool {
    raw(a) == raw(b)
        || matches!(
            (raw(a), raw(b)),
            ("at" | "in", "at" | "in") | ("about" | "regarding", "about" | "regarding")
        )
}

// The last word of the requested noun phrase must remain the head. Extra
// descriptive words can specialize that same object. A possessive, a
// different head, or material beyond a connector cannot supply the object.
fn phrase_matches(required: &[Word], stated: &[Word], query: &str) -> bool {
    let required = required.iter().filter(|w| !article(w)).rev();
    let mut stated = stated.iter().filter(|w| !article(w)).rev();
    let mut head = true;
    for expected in required {
        loop {
            let Some(word) = stated.next() else {
                return false;
            };
            let same = if capitalized(query, expected) {
                raw(word) == raw(expected)
            } else {
                key(word) == key(expected)
            };
            if same {
                break;
            }
            if head || auxiliary(word) || past(word) || raw(word).ends_with("ing") || raw(word) == "s" {
                return false;
            }
        }
        head = false;
    }
    !head && stated.all(|w| !auxiliary(w) && !past(w) && !raw(w).ends_with("ing") && raw(w) != "s")
}

fn value(phrase: &[Word]) -> bool {
    const PRONOUNS: &[&str] = &[
        "i",
        "me",
        "we",
        "you",
        "he",
        "she",
        "it",
        "they",
        "him",
        "her",
        "them",
        "one",
        "something",
        "anything",
        "there",
        "here",
        "this",
        "that",
        "same",
    ];
    phrase.iter().any(|w| !article(w) && !PRONOUNS.contains(&raw(w)) && !auxiliary(w))
        && phrase
            .last()
            .is_some_and(|w| !article(w) && !connector(w) && !PRONOUNS.contains(&raw(w)))
}

#[derive(Default)]
struct Arguments<'a> {
    object: &'a [Word],
    scopes: Vec<(&'a Word, &'a [Word])>,
}

impl<'a> Arguments<'a> {
    fn parse(words: &'a [Word]) -> Self {
        let mut end = words.len();
        let mut scopes = Vec::new();
        // The rest of a condition or explanation belongs to that
        // clause. Its own place or method is never the main answer.
        let nested = words
            .iter()
            .position(|w| restricted(w) || raw(w) == "because")
            .map_or(end, |i| i + 1);
        for (i, link) in words[..nested].iter().enumerate().rev().filter(|(_, w)| connector(w)) {
            scopes.push((link, &words[i + 1..end]));
            end = i;
        }
        Self {
            object: &words[..end],
            scopes,
        }
    }

    fn add_front(&mut self, front: &'a [Word]) -> Option<()> {
        if let Some((link, rest)) = front.split_first() {
            if rest.is_empty() && routine(link) {
                return Some(());
            }
            if restricted(link) && value(rest) {
                self.scopes.push((link, rest));
                return Some(());
            }
            let args = Self::parse(rest);
            if !connector(link) || !value(args.object) {
                return None;
            }
            self.scopes.push((link, args.object));
            self.scopes.extend(args.scopes);
        }
        Some(())
    }

    fn has(&self, link: &Word, phrase: &[Word], text: &str) -> bool {
        self.scopes
            .iter()
            .any(|(actual, words)| link_matches(link, actual) && phrase_matches(phrase, words, text))
    }

    fn shares_object(&self, actual: &Self, query: &str) -> bool {
        self.object.is_empty() || phrase_matches(self.object, actual.object, query)
    }
}

struct Action<'a> {
    word: &'a Word,
    embedded: Option<&'a Word>,
    nominal: bool,
    particle: Option<&'a Word>,
}

impl<'a> Action<'a> {
    fn new(word: &'a Word) -> Self {
        Self {
            word,
            embedded: None,
            nominal: false,
            particle: None,
        }
    }

    fn key(&self) -> (String, Option<&str>) {
        let predicate = key(self.word);
        let particle = self.particle.map(raw);
        // Distinguish the transitive phrasal predicate from bare dropping.
        if predicate == "drop" && particle == Some("off") {
            return (fts::stem("deliver"), None);
        }
        (predicate, particle)
    }

    fn matches(&self, actual: &Self, typed_preference: bool) -> bool {
        let action = self.key();
        let candidate = actual.key();
        let same = action == candidate
            || self.particle.is_none()
                && actual.particle.is_none()
                && (actual.nominal && nominalizes(self.word, actual.word)
                    || typed_preference && action.0 == "prefer" && candidate.0 == "choos" && !actual.nominal);
        same && match (self.embedded, actual.embedded) {
            (Some(wanted), Some(stated)) => key(wanted) == key(stated),
            (None, None) => true,
            _ => false,
        }
    }
}

fn nominalizes(verb: &Word, noun: &Word) -> bool {
    let root = raw(verb);
    let form = raw(noun);
    let prefix = root.bytes().zip(form.bytes()).take_while(|(a, b)| a == b).count();
    prefix >= 4
        && prefix * 5 >= root.len() * 4
        && ["tion", "ment", "ance", "ence", "ure", "al", "ing"]
            .iter()
            .any(|suffix| form.ends_with(suffix))
}

fn particle(word: &Word) -> bool {
    matches!(raw(word), "off" | "up" | "back" | "away" | "down" | "out")
}

fn action<'a>(predicate: &'a Word, body: &'a [Word]) -> (Action<'a>, &'a [Word]) {
    let (embedded, rest) = if preference(predicate) {
        match body {
            [link, action, rest @ ..] if raw(link) == "to" && !connector(action) => (Some(action), rest),
            [action, rest @ ..] if raw(action).ends_with("ing") && !rest.is_empty() && !connector(&rest[0]) => (Some(action), rest),
            _ => (None, body),
        }
    } else {
        (None, body)
    };
    let prefix = rest.first().filter(|w| particle(w));
    (
        Action {
            word: predicate,
            embedded,
            nominal: false,
            particle: prefix,
        },
        &rest[usize::from(prefix.is_some())..],
    )
}

fn action_tail<'a>(action: &mut Action<'a>, args: &mut Arguments<'a>) {
    if action.particle.is_none() && args.object.len() > 1 {
        if let Some((w, phrase)) = args.object.split_last().filter(|(w, _)| particle(w)) {
            action.particle = Some(w);
            args.object = phrase;
        }
    }
}

fn fronted<'a>(text: &str, words: &'a [Word]) -> Option<(&'a [Word], &'a [Word])> {
    let Some((prefix, rest)) = text.split_once(',') else {
        return Some((&[], words));
    };
    if rest.contains(',') {
        return None;
    }
    let i = words.partition_point(|w| w.end <= prefix.len());
    Some(words.split_at(i))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Slot {
    Object,
    Place,
    Method,
    Reason,
    YesNo,
}

struct Request<'a> {
    slot: Slot,
    action: Action<'a>,
    arguments: Arguments<'a>,
    class: &'a [Word],
    past: bool,
    routine: bool,
    always: bool,
    nominal_field: bool,
    text: &'a str,
}

impl<'a> Request<'a> {
    fn parse(text: &'a str, words: &'a [Word], names: &[Vec<Word>]) -> Option<Self> {
        if words.len() > MAX_TOKENS || words.iter().any(|w| blocked(w) || raw(w) == "and") {
            return None;
        }
        let (front, body) = fronted(text, words)?;
        let aux = body.iter().position(auxiliary)?;
        let slot = match body.get(..aux)? {
            [] => Slot::YesNo,
            [ask, ..] if matches!(raw(ask), "what" | "which") => Slot::Object,
            [ask] if raw(ask) == "where" => Slot::Place,
            [ask] if raw(ask) == "how" => Slot::Method,
            [ask] if raw(ask) == "why" => Slot::Reason,
            _ => return None,
        };
        let class = if aux > 1 { &body[1..aux] } else { &[] };
        let inverted = &body[aux + 1..];
        let name = name_prefix(inverted, names)?;
        let routine = words.iter().any(routine);
        let always = words.iter().any(|w| raw(w) == "always");
        let nominal_field = copula(&body[aux]) && possessive(text, inverted, name);
        let rest = &inverted[name + usize::from(nominal_field)..];
        let past = matches!(raw(&body[aux]), "did" | "has" | "have" | "had" | "was" | "were");
        let (predicate, tail) = rest
            .iter()
            .position(|w| !preferred::routine_or_current(w))
            .and_then(|i| rest[i..].split_first())?;
        let tail = if tail.last().is_some_and(self::routine) {
            &tail[..tail.len() - 1]
        } else {
            tail
        };
        if auxiliary(predicate)
            || connector(predicate)
            || article(predicate)
            || copula(&body[aux]) && (!nominal_field || slot != Slot::Object || !preference(predicate))
        {
            return None;
        }
        let (mut action, tail) = if nominal_field {
            (Action::new(predicate), tail)
        } else {
            action(predicate, tail)
        };
        let mut arguments = Arguments::parse(tail);
        action_tail(&mut action, &mut arguments);
        arguments.add_front(front)?;
        if nominal_field && !class.is_empty() || slot == Slot::Object && !nominal_field && !arguments.object.is_empty() {
            return None;
        }
        Some(Self {
            slot,
            action,
            arguments,
            class,
            past,
            routine,
            always,
            nominal_field,
            text,
        })
    }

    fn accepts(&self, observed: &Claim<'_>) -> bool {
        if self.past != observed.past || self.routine && !observed.routine || self.always && !observed.always {
            return false;
        }
        let required = &self.arguments;
        let actual = &observed.arguments;
        if required
            .scopes
            .iter()
            .any(|(link, phrase)| !phrase.is_empty() && !actual.has(link, phrase, self.text))
            || actual
                .scopes
                .iter()
                .any(|(link, phrase)| restricted(link) && !required.has(link, phrase, observed.text))
        {
            return false;
        }
        if self.nominal_field && !required.object.is_empty() && !self.class_matches(required.object, observed.field, actual.object) {
            return false;
        }
        // A scoped choice does not establish a general preference, nor
        // can a circumstance be filled by a phrase giving only the value.
        if preference(self.action.word)
            && actual
                .scopes
                .iter()
                .any(|(link, phrase)| matches!(raw(link), "for" | "about" | "regarding") && !required.has(link, phrase, observed.text))
        {
            return false;
        }
        let gap = required.scopes.iter().find(|(_, bound)| bound.is_empty());
        match self.slot {
            Slot::YesNo => gap.is_none(),
            Slot::Object => match gap {
                Some((link, _)) => actual
                    .scopes
                    .iter()
                    .any(|(l, text)| link_matches(link, l) && self.object_value(&[], text)),
                None => self.object_value(observed.field, actual.object),
            },
            _ if gap.is_some() => false,
            slot => actual.scopes.iter().any(|(link, phrase)| {
                !required.has(link, phrase, observed.text)
                    && value(phrase)
                    && match slot {
                        Slot::Place => place(link, phrase, observed.text),
                        Slot::Method => {
                            matches!(raw(link), "using" | "via")
                                || raw(link) == "by"
                                    && phrase
                                        .first()
                                        .is_some_and(|w| raw(w).ends_with("ing") || matches!(raw(w), "hand" | "phone" | "email"))
                        }
                        Slot::Reason => raw(link) == "because",
                        _ => false,
                    }
            }),
        }
    }

    fn object_value(&self, stated_class: &[Word], words: &[Word]) -> bool {
        value(words) && (self.class.is_empty() || self.class_matches(self.class, stated_class, words))
    }

    fn class_matches(&self, required: &[Word], stated: &[Word], answer: &[Word]) -> bool {
        let join = |words: &[Word]| words.iter().filter(|w| !article(w)).map(raw).collect::<Vec<_>>().join(" ");
        let answer_text = join(answer);
        let class_text = join(required);
        answer_text != class_text
            && (phrase_matches(required, stated, self.text)
                || phrase_matches(required, answer, self.text)
                || super::lexicon::instance_of(&answer_text, &class_text))
    }

    fn names_in_order(&self, words: &[Word]) -> bool {
        let mut names: Vec<_> = self
            .arguments
            .object
            .iter()
            .chain(self.arguments.scopes.iter().flat_map(|(_, phrase)| phrase.iter()))
            .filter(|w| capitalized(self.text, w))
            .collect();
        names.sort_unstable_by_key(|w| w.start);
        let mut visible = words.iter();
        names.iter().all(|w| visible.any(|candidate| raw(candidate) == raw(w)))
    }
}

struct Claim<'a> {
    action: Action<'a>,
    arguments: Arguments<'a>,
    field: &'a [Word],
    past: bool,
    routine: bool,
    always: bool,
    text: &'a str,
}

impl<'a> Claim<'a> {
    fn parse(text: &'a str, words: &'a [Word], names: &[Vec<Word>]) -> Option<Self> {
        if words.iter().any(|w| matches!(raw(w), "and" | "that")) || text.contains([';', ':', '(', ')']) {
            return None;
        }
        let (front, body) = fronted(text, words)?;
        let name = name_prefix(body, names)?;
        let is_possessive = possessive(text, body, name);
        let body = &body[name + usize::from(is_possessive)..];
        let routine = words.iter().any(self::routine);
        let always = words.iter().any(|w| raw(w) == "always");
        let body = &body[body.iter().take_while(|w| self::routine(w)).count()..];
        let body = if body.last().is_some_and(self::routine) {
            &body[..body.len() - 1]
        } else {
            body
        };
        let (predicate, fields) = body.split_first()?;
        let (mut action, values, field, qualifiers, past) = if is_possessive {
            let cop = fields.iter().position(copula)?;
            let (field, scopes) = fields[..cop].split_at(fields[..cop].iter().position(connector).unwrap_or(cop));
            if !preference(predicate) || !value(&fields[cop + 1..]) {
                return None;
            }
            let past = matches!(raw(&fields[cop]), "was" | "were");
            (Action::new(predicate), &fields[cop + 1..], field, scopes, past)
        } else {
            let (verb, tail, perfect) = if matches!(raw(predicate), "has" | "have" | "had") && fields.first().is_some_and(past) {
                (&fields[0], &fields[1..], true)
            } else {
                (predicate, fields, false)
            };
            if copula(verb)
                || connector(verb)
                || article(verb)
                || raw(verb).ends_with("ing")
                || matches!(
                    key(verb).as_str(),
                    "plan" | "intend" | "want" | "hope" | "consid" | "discuss" | "propos" | "expect" | "tri"
                )
            {
                return None;
            }
            let nominal = if matches!(key(verb).as_str(), "perform" | "complet" | "conduct" | "give" | "make" | "do") {
                match &tail[tail.iter().take_while(|w| article(w)).count()..] {
                    [noun, link, rest @ ..] if raw(link) == "of" && value(rest) => Some((
                        Action {
                            nominal: true,
                            ..Action::new(noun)
                        },
                        rest,
                    )),
                    _ => None,
                }
            } else {
                None
            };
            let (action, values) = nominal.unwrap_or_else(|| action(verb, tail));
            (action, values, &[][..], &[][..], perfect || past(verb))
        };
        let mut arguments = Arguments::parse(values);
        action_tail(&mut action, &mut arguments);
        arguments.add_front(front)?;
        arguments.scopes.extend(Arguments::parse(qualifiers).scopes);
        if arguments.scopes.iter().any(|(_, words)| !value(words)) {
            return None;
        }
        Some(Self {
            action,
            arguments,
            field,
            past,
            routine,
            always,
            text,
        })
    }
}

fn place(link: &Word, phrase: &[Word], text: &str) -> bool {
    if !SPATIAL.contains(&raw(link)) || raw(link) == "from" {
        return false;
    }
    let Some(head) = phrase.last().map(raw) else { return false };
    let singular = head.strip_suffix('s').unwrap_or(head);
    const CLOCK: &[&str] = &[
        "noon",
        "midnight",
        "morning",
        "afternoon",
        "evening",
        "night",
        "time",
        "hour",
        "am",
        "pm",
    ];
    const CALENDAR: &[&str] = &["today", "yesterday", "tomorrow", "day", "week", "weekend", "month", "year"];
    month_of(singular).is_none()
        && weekday_of(singular).is_none()
        && !CLOCK.contains(&singular)
        && !CALENDAR.contains(&singular)
        && phrase
            .first()
            .is_some_and(|w| article(w) || capitalized(text, w) || matches!(raw(w), "home" | "school" | "work"))
}

#[cfg(test)]
mod tests;
