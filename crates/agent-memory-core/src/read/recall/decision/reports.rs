//! Compare claims only after the caller has resolved the subject and snapshot.
//! A disagreement changes the evidence status. It never writes a new belief.

use super::{fts, terms, Decision, HashSet, Kind, Memory};
use crate::text::fts::FtsToken;

mod quantity;
mod records;
use quantity::quantities_disagree;

type Words = HashSet<String>;

pub(super) fn cardinal(word: &str) -> Option<u64> {
    const SMALL: [&str; 20] = [
        "zero",
        "one",
        "two",
        "three",
        "four",
        "five",
        "six",
        "seven",
        "eight",
        "nine",
        "ten",
        "eleven",
        "twelve",
        "thirteen",
        "fourteen",
        "fifteen",
        "sixteen",
        "seventeen",
        "eighteen",
        "nineteen",
    ];
    const TENS: [&str; 8] = ["twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"];
    SMALL
        .iter()
        .position(|&s| s == word)
        .map(|i| i as u64)
        .or_else(|| TENS.iter().position(|&s| s == word).map(|i| 10 * (i as u64 + 2)))
}

/// Return the source assertions, keeping qualifiers that occur in a report's
/// introduction. Quoted and interrogative clauses cannot carry an assertion.
fn clauses(text: &str) -> impl Iterator<Item = &str> {
    let mut start = 0;
    let has_quote = quoted(text);
    text.char_indices()
        .chain(std::iter::once((text.len(), '\n')))
        .filter_map(move |(i, c)| {
            let boundary = match c {
                '.' => !text[..i].ends_with(|ch: char| ch.is_ascii_digit()) || !text[i + 1..].starts_with(|ch: char| ch.is_ascii_digit()),
                ';' | '!' | '?' | '\n' => true,
                _ => false,
            };
            if !boundary || has_quote {
                return None;
            }
            let clause = text[start..i].trim();
            start = i + c.len_utf8();
            (c != '?' && !clause.is_empty()).then_some(clause)
        })
}

fn quoted(text: &str) -> bool {
    text.contains(['"', '“', '”', '‘', '«', '»', '`'])
        || text
            .char_indices()
            .any(|(i, c)| c == '\'' && !text[..i].ends_with(char::is_alphanumeric) && text[i + 1..].starts_with(char::is_alphanumeric))
}

fn attribution(word: &str) -> bool {
    matches!(
        word,
        "said"
            | "says"
            | "say"
            | "stated"
            | "states"
            | "stating"
            | "recorded"
            | "records"
            | "reported"
            | "reports"
            | "shows"
            | "showed"
            | "confirms"
            | "confirmed"
            | "confirming"
            | "gives"
            | "gave"
            | "credits"
            | "credited"
    )
}

fn document(word: &str) -> bool {
    matches!(
        word,
        "report" | "receipt" | "manifest" | "sheet" | "note" | "card" | "log" | "record" | "statement" | "transcript" | "register"
    )
}

fn assertion<'a>(text: &str, tokens: &'a [FtsToken]) -> (&'a [FtsToken], &'a [FtsToken]) {
    let mut document_position = None;
    for (i, t) in tokens.iter().enumerate() {
        let next = tokens.get(i + 1);
        if i > 0 && attribution(&t.text) && (document_position.is_some() || next.is_some_and(|t| t.text == "that")) {
            if tokens[..i].iter().any(|t| {
                matches!(
                    t.text.as_str(),
                    "not" | "never" | "no" | "without" | "might" | "could" | "if" | "whether" | "may" | "will" | "would" | "didn" | "wasn"
                )
            }) {
                return (&tokens[..0], &tokens[..0]);
            }
            let scope = document_position
                .and_then(|start| {
                    (start + 1..i).find(|&j| {
                        matches!(
                            tokens[j].text.as_str(),
                            "for" | "during" | "on" | "at" | "in" | "from" | "about" | "before" | "after"
                        )
                    })
                })
                .map_or(&tokens[..0], |j| &tokens[j..i]);
            let offset = usize::from(next.is_some_and(|t| t.text == "that"));
            return (&tokens[i + 1 + offset..], scope);
        }
        if document(&t.text) {
            document_position = Some(i);
            if next.is_some_and(|next| text[t.end..next.start].contains(':')) {
                return (&tokens[i + 1..], &tokens[..0]);
            }
        }
    }
    (tokens, &tokens[..0])
}

// A redundant negative summary does not alter an already qualified assertion.
fn without_summary(tokens: &[FtsToken]) -> &[FtsToken] {
    if let Some(i) = tokens.iter().rposition(|t| t.text == "and") {
        let tail = &tokens[i + 1..];
        if matches!(tail, [verb, none] if verb.text.ends_with("ed") && none.text == "none")
            || matches!(tail, [there, copula, no, ..] if there.text == "there" && matches!(copula.text.as_str(), "was" | "were") && no.text == "no")
        {
            return &tokens[..i];
        }
    }
    tokens
}

fn word(text: &str, tokens: &[FtsToken], i: usize) -> Option<String> {
    let t = &tokens[i];
    let raw = t.text.as_str();
    if matches!(
        raw,
        "a" | "an" | "the" | "same" | "exactly" | "actual" | "actually" | "very" | "that" | "this"
    ) || raw == "s" && i > 0 && matches!(&text[tokens[i - 1].end..t.start], "'" | "’")
        || matches!(raw, "is" | "are" | "was" | "were" | "be" | "been" | "being" | "does" | "do" | "did")
    {
        return None;
    }
    Some(predicate_stem(raw))
}

fn predicate_stem(word: &str) -> String {
    if let Some(base) = word.strip_prefix("un").filter(|base| base.len() > 2) {
        return format!("un{}", fts::stem(base));
    }
    fts::stem(word)
}

fn normalized(text: &str, tokens: &[FtsToken]) -> Vec<String> {
    (0..tokens.len()).filter_map(|i| word(text, tokens, i)).collect()
}

fn opposite(a: &str, b: &str) -> bool {
    let lexical = [
        ("open", "close"),
        ("attend", "miss"),
        ("approv", "reject"),
        ("accept", "declin"),
        ("accept", "reject"),
        ("allow", "forbid"),
        ("pass", "fail"),
        ("present", "absent"),
        ("enabl", "disabl"),
        ("avail", "unavail"),
        ("connect", "disconnect"),
        ("includ", "exclud"),
    ];
    lexical.iter().any(|&(p, n)| (a, b) == (p, n) || (b, a) == (p, n))
        || a.strip_prefix("un").is_some_and(|tail| tail.len() > 2 && tail == b)
        || b.strip_prefix("un").is_some_and(|tail| tail.len() > 2 && tail == a)
}

fn proposition(words: &[String]) -> Option<(Vec<&str>, Option<usize>)> {
    let mut plain = Vec::new();
    let mut negative = None;
    for (i, w) in words.iter().enumerate() {
        match w.as_str() {
            "not" | "never" | "no" => {
                if negative.is_some()
                    || words
                        .get(i + 1)
                        .is_none_or(|t| matches!(t.as_str(), "onli" | "later" | "earlier" | "fewer" | "less" | "more"))
                {
                    return None;
                }
                negative = Some(plain.len());
            }
            "without" | "neither" | "possibl" | "probabl" | "suppos" | "plan" | "intend" | "might" | "may" | "could" | "would" | "if"
            | "whether" | "will" => return None,
            _ => plain.push(w.as_str()),
        }
    }
    Some((plain, negative))
}

fn opposite_proposition(a: &[String], b: &[String], choices: Option<(&str, &str)>) -> Option<Words> {
    let ((a, na), (b, nb)) = (proposition(a)?, proposition(b)?);
    if a.len() != b.len() || a.len() < 2 {
        return None;
    }
    if a == b {
        if na.is_some() == nb.is_some() || a.contains(&"onli") {
            return None;
        }
        let pivot = a[na.or(nb)?];
        // Negating a quantity does not deny the action or assert a second value.
        if cardinal(pivot).is_some() || pivot.starts_with(char::is_numeric) {
            return None;
        }
        return Some([pivot.to_owned()].into_iter().collect());
    }
    if na.is_some() || nb.is_some() {
        return None;
    }
    let mut heads = Words::new();
    for (&x, &y) in a.iter().zip(&b).filter(|(x, y)| x != y) {
        if !opposite(x, y) && choices != Some((x, y)) && choices != Some((y, x)) {
            return None;
        }
        heads.extend([x.to_owned(), y.to_owned()]);
    }
    (!heads.is_empty() && a.iter().zip(&b).any(|(x, y)| x == y)).then_some(heads)
}

// A method choice may be reported in the active or passive voice. Align the
// actor, action and object explicitly when the passive report names its actor.
fn method(text: &str, tokens: &[FtsToken], selected: &str, rejected: &str) -> Option<Vec<String>> {
    let i = tokens
        .windows(2)
        .position(|pair| pair[0].text == "by" && fts::stem(&pair[1].text) == selected)?;
    let before = &tokens[..i];
    let mut after = &tokens[i + 2..];
    if let Some(j) = after.iter().position(|t| t.text == "and") {
        let summary = &after[j + 1..];
        if !summary.iter().any(|t| fts::stem(&t.text) == rejected)
            || !summary.iter().any(|t| matches!(t.text.as_str(), "never" | "not" | "no"))
        {
            return None;
        }
        after = &after[..j];
    }
    let mut action = normalized(text, before);
    if proposition(&action)?.1.is_some() {
        return None;
    }
    if after.is_empty() {
        return Some(action);
    }
    // Direction can identify the responsible actor in an otherwise passive report.
    let [under, actor @ .., role] = after else { return None };
    if under.text != "under" || !matches!(role.text.as_str(), "direction" | "cue" | "supervision") || actor.len() < 2 {
        return None;
    }
    let owner = actor.last()?;
    let name = &actor[actor.len() - 2];
    if owner.text != "s" || !matches!(&text[name.end..owner.start], "'" | "’") {
        return None;
    }
    let [object @ .., copula, verb] = before else { return None };
    if !matches!(copula.text.as_str(), "was" | "were" | "is" | "are") || !verb.text.ends_with("ed") {
        return None;
    }
    action = normalized(text, actor);
    action.push(fts::stem(&verb.text));
    action.extend(normalized(text, object));
    Some(action)
}

fn method_disagreement(a: &str, at: &[FtsToken], b: &str, bt: &[FtsToken], options: (&str, &str)) -> Option<Words> {
    let (x, y) = options;
    let aligned = |x, y| match (method(a, at, x, y), method(b, bt, y, x)) {
        (Some(left), Some(right)) => left.len() >= 3 && left == right,
        _ => false,
    };
    (aligned(x, y) || aligned(y, x)).then(|| [x.to_owned(), y.to_owned()].into_iter().collect())
}

// A coordinated state shares the object of "kept" or "left". Compare
// the particular predicative state with the same explicit duration.
struct SustainedState<'a> {
    actor: &'a [FtsToken],
    object: &'a [FtsToken],
    predicate: &'a FtsToken,
    scope: &'a [FtsToken],
}

fn sustained_state(tokens: &[FtsToken]) -> Option<SustainedState<'_>> {
    let action = tokens.iter().position(|t| matches!(t.text.as_str(), "kept" | "left"))?;
    let and = tokens.iter().position(|t| t.text == "and")?;
    let (state, scope) = (tokens.get(and + 1)?, tokens.get(and + 2..)?);
    if and <= action + 2 || !scope.first().is_some_and(|t| t.text == "throughout") {
        return None;
    }
    let mut adjunct = and - 1;
    if matches!(tokens[adjunct].text.as_str(), "in" | "out" | "up" | "down" | "on" | "off") {
        adjunct -= 1;
    }
    if !tokens[adjunct].text.ends_with("ed") || adjunct <= action + 1 {
        return None;
    }
    Some(SustainedState {
        actor: &tokens[..action],
        object: &tokens[action + 1..adjunct],
        predicate: state,
        scope,
    })
}

fn named_object(text: &str, tokens: &[FtsToken]) -> Option<(Vec<String>, String)> {
    let start = usize::from(tokens.first()?.text == "the");
    let (head, phrase) = tokens[start..].split_last()?;
    let size = phrase
        .iter()
        .take_while(|t| text[t.start..t.end].starts_with(char::is_uppercase))
        .count();
    // A definite multiword name can have a class descriptor before its head.
    if size < 2 || phrase.len() - size > 1 || start != 1 {
        return None;
    }
    Some((normalized(text, &phrase[..size]), fts::stem(&head.text)))
}

fn state_disagreement(a: &str, at: &[FtsToken], b: &str, bt: &[FtsToken]) -> Option<Words> {
    let SustainedState {
        actor: actor_a,
        object: object_a,
        predicate: state_a,
        scope: scope_a,
    } = sustained_state(at)?;
    let SustainedState {
        actor: actor_b,
        object: object_b,
        predicate: state_b,
        scope: scope_b,
    } = sustained_state(bt)?;
    let actor_a = normalized(a, actor_a);
    let actor_b = normalized(b, actor_b);
    let name_a = named_object(a, object_a);
    let name_b = named_object(b, object_b);
    let shorter = object_a.len().min(object_b.len());
    let same_object = normalized(a, object_a) == normalized(b, object_b)
        || object_a.len().abs_diff(object_b.len()) == 1 && shorter >= 4 && name_a.is_some() && name_a == name_b;
    let duration = |text, tokens| normalized(text, tokens).into_iter().filter(|w| w != "entir").collect::<Vec<_>>();
    if actor_a.is_empty()
        || actor_a != actor_b
        || !proposition(&actor_a).is_some_and(|(_, neg)| neg.is_none())
        || !same_object
        || duration(a, scope_a) != duration(b, scope_b)
    {
        return None;
    }
    let x = predicate_stem(&state_a.text);
    let y = predicate_stem(&state_b.text);
    opposite(&x, &y).then(|| [x, y].into_iter().collect())
}

/// The two reporting sources may differ. The proposition and its explicit
/// qualifiers must align after attribution and the opposed value are removed.
fn compare(
    a: &str,
    b: &str,
    options: Option<(&str, &str)>,
    count: Option<&str>,
    relevant: impl Fn(&Words, &Words, &Words) -> bool,
) -> bool {
    for a in clauses(a) {
        let at = fts::unicode61(a);
        let (at, asc) = assertion(a, &at);
        let at = without_summary(at);
        let left = normalized(a, at);
        let scope = normalized(a, asc);
        for b in clauses(b) {
            let bt = fts::unicode61(b);
            let (bt, bsc) = assertion(b, &bt);
            let bt = without_summary(bt);
            if scope != normalized(b, bsc) {
                continue;
            }
            let right = normalized(b, bt);
            if let Some(heads) = opposite_proposition(&left, &right, options)
                .or_else(|| options.and_then(|options| method_disagreement(a, at, b, bt, options)))
                .or_else(|| state_disagreement(a, at, b, bt))
                .or_else(|| quantities_disagree(a, at, b, bt, count))
            {
                let a = left.iter().chain(&scope).cloned().collect();
                let b = right.iter().chain(&scope).cloned().collect();
                if relevant(&heads, &a, &b) {
                    return true;
                }
            }
        }
    }
    false
}

pub(super) fn contradictory(a: &str, b: &str, left: &Words, right: &Words) -> bool {
    left.intersection(right).count() >= 2 && compare(a, b, None, None, |_, _, _| true)
}

fn choice(query: &[FtsToken]) -> Option<(String, String)> {
    let i = query.iter().position(|t| t.text == "or")?;
    let (left, right) = (&query.get(i.checked_sub(1)?)?.text, &query.get(i + 1)?.text);
    let right = if query.get(i.checked_sub(2)?).is_some_and(|t| t.text == *right) {
        &query.get(i + 2)?.text
    } else {
        right
    };
    let (left, right) = (fts::stem(left), fts::stem(right));
    (left != right).then_some((left, right))
}

/// Separate the interrogative head and source attribution from the
/// qualifiers. Keep modifiers ("standard", "winter", ...) binding.
pub(super) fn qualifiers(query: &str, topic: &Words) -> Words {
    let tokens = fts::unicode61(query);
    let mut anchors = topic.clone();
    if tokens.first().is_some_and(|t| matches!(t.text.as_str(), "what" | "which")) {
        if let Some(i) = tokens.iter().position(|t| matches!(t.text.as_str(), "do" | "does" | "did")) {
            if (2..=5).contains(&i) {
                anchors.remove(&fts::stem(&tokens[i - 1].text));
            }
        }
    }
    if tokens
        .iter()
        .any(|t| matches!(t.text.as_str(), "agree" | "disagree" | "conflict" | "contradict"))
    {
        for (i, t) in tokens.iter().enumerate() {
            if matches!(t.text.as_str(), "reports" | "accounts" | "sources" | "statements") {
                anchors.remove(&fts::stem(&t.text));
                if i > 0 && tokens[i - 1].text.ends_with("ing") {
                    anchors.remove(&fts::stem(&tokens[i - 1].text));
                }
            }
        }
    }
    anchors
}

// Distinguishing a season, a named product variant or a destination
// matters more than which reporting verb a particular source uses.
pub(super) fn same_qualifiers(topic: &Words, a: &Words, b: &Words) -> bool {
    topic.iter().all(|w| {
        a.contains(w) == b.contains(w)
            || matches!(
                w.as_str(),
                "put"
                    | "use"
                    | "set"
                    | "give"
                    | "show"
                    | "finish"
                    | "place"
                    | "start"
                    | "specifi"
                    | "record"
                    | "reserv"
                    | "book"
                    | "befor"
                    | "after"
            )
    })
}

fn possessive(text: &str, tokens: &[FtsToken]) -> bool {
    tokens.windows(2).any(|p| {
        p[1].text == "s" && text[p[0].start..p[0].end].starts_with(char::is_uppercase) && text[p[0].end..p[1].start].contains(['\'', '’'])
    })
}

/// A report about another owner's object is not proof just because
/// the same people appear in its metadata.
pub(super) fn other_owner(query: &str, topic: &Words, names: &[String], rows: &[&Memory]) -> bool {
    if names.is_empty() || !possessive(query, &fts::unicode61(query)) {
        return false;
    }
    let mut matched = false;
    for m in rows {
        if topic.intersection(&terms(&m.text)).count() < 2 {
            continue;
        }
        if m.kind() != Kind::Fact
            || m.triple.is_some()
            || !possessive(&m.text, &fts::unicode61(&m.text))
            || names.iter().any(|name| super::query_names_subject(&m.text, name))
        {
            return false;
        }
        matched = true;
    }
    matched
}

/// Compare only eligible direct facts and require the question to refer to
/// the differing predicate or value. A conflict over another slot cannot
/// answer a question about this subject.
pub(super) fn claim_conflict(query: &str, topic: &Words, names: &[String], rows: &[&Memory]) -> Option<Decision> {
    if rows.len() < 2 {
        return None;
    }
    let query_tokens = fts::unicode61(query);
    if query_tokens
        .iter()
        .enumerate()
        .filter(|(i, t)| {
            matches!(t.text.as_str(), "which" | "what" | "where" | "who" | "how")
                || t.text == "when" && (*i == 0 || query_tokens[*i - 1].text == "and")
        })
        .count()
        > 1
    {
        return None;
    }
    let options = choice(&query_tokens);
    let options = options.as_ref().map(|(x, y)| (x.as_str(), y.as_str()));
    let count = query_tokens
        .windows(3)
        .find(|p| p[0].text == "how" && p[1].text == "many")
        .map(|p| fts::stem(&p[2].text));
    let required = qualifiers(query, topic);
    let names: Vec<_> = names
        .iter()
        .map(|name| fts::unicode61(name).into_iter().map(|t| t.text).collect::<Vec<_>>())
        .filter(|name| !name.is_empty())
        .collect();
    let facts: Vec<_> = rows
        .iter()
        .filter_map(|m| {
            if m.kind() != Kind::Fact || m.triple.is_some() || m.text.len() > crate::read::recall::pack::GIST_MAX {
                return None;
            }
            let words = terms(&m.text);
            if topic.is_disjoint(&words) {
                return None;
            }
            let tokens = fts::unicode61(&m.text);
            let named = names.is_empty() || {
                names
                    .iter()
                    .any(|name| tokens.windows(name.len()).any(|window| window.iter().map(|w| &w.text).eq(name)))
            };
            // An about link may give an impersonal assertion its scope.
            // An explicit different possessor cannot inherit that scope.
            if !named && possessive(&m.text, &tokens) {
                return None;
            }
            Some((*m, named, words))
        })
        .collect();
    for (i, (a, an, aw)) in facts.iter().enumerate() {
        for (b, bn, bw) in &facts[i + 1..] {
            if aw.is_disjoint(bw) {
                continue;
            }
            if an == bn
                && compare(&a.text, &b.text, options, count.as_deref(), |heads, left, right| {
                    addresses_question(&query_tokens, &required, left, right, heads, options)
                })
                || records::disagree(&query_tokens, topic, options, (&a.text, aw, *an), (&b.text, bw, *bn))
            {
                return Some(Decision::Supported {
                    memories: vec![a.rid, b.rid],
                    snippets: vec![],
                    conflict: true,
                });
            }
        }
    }
    None
}

fn addresses_question(
    query: &[FtsToken],
    required: &Words,
    left: &Words,
    right: &Words,
    heads: &Words,
    options: Option<(&str, &str)>,
) -> bool {
    let count = query
        .windows(2)
        .position(|pair| pair[0].text == "how" && matches!(pair[1].text.as_str(), "many" | "much"));
    let agreement = query
        .iter()
        .any(|t| matches!(t.text.as_str(), "agree" | "disagree" | "conflict" | "contradict"));
    if required.iter().any(|word| {
        let w = word.as_str();
        !(left.contains(w) && right.contains(w)
            || heads.contains(w) && (left.contains(w) || right.contains(w))
            || matches!(w, "dure" | "exactli" | "actual" | "mani" | "much")
            || count.is_some() && w == "get"
            || agreement && matches!(w, "agre" | "disagre" | "conflict" | "contradict"))
    }) {
        return false;
    }
    if let Some((x, y)) = options {
        return heads.contains(x) && heads.contains(y);
    }
    // Opposed actions do not identify an unreported person or place.
    if query.iter().any(|t| matches!(t.text.as_str(), "who" | "where")) {
        return false;
    }
    if let Some(i) = count {
        return query[i + 2..]
            .iter()
            .take_while(|t| {
                !matches!(
                    t.text.as_str(),
                    "did" | "does" | "do" | "were" | "are" | "was" | "is" | "of" | "for" | "in"
                )
            })
            .any(|t| heads.contains(&fts::stem(&t.text)));
    }
    agreement || required.iter().any(|w| heads.contains(w))
}

/// Compare direct facts on one proposition. Exclude typed state and
/// multi-part requests. Specific property questions have a separate guard.
pub(super) fn competing(query: &str, topic: &Words, qualifiers: &Words, rows: &[&Memory]) -> Option<Decision> {
    let mut facts = rows.iter().filter(|m| m.kind() == Kind::Fact && m.triple.is_none());
    let first = facts.next()?;
    let second = facts.next()?;
    let tokens = fts::unicode61(query);
    let wh = tokens.first()?.text.as_str();
    if tokens
        .iter()
        .filter(|t| matches!(t.text.as_str(), "which" | "what" | "where" | "when" | "who" | "how"))
        .count()
        > 1
    {
        return None;
    }
    let mut rows: Vec<_> = [first, second]
        .into_iter()
        .chain(facts)
        .filter_map(|m| {
            let words = terms(&m.text);
            let aligned = topic.intersection(&words).count();
            (aligned > 0).then_some((m.rid, words, aligned))
        })
        .collect();
    rows.sort_by_key(|r| std::cmp::Reverse(r.2));
    let [(rid, a, n), (other, b, m), ..] = rows.as_slice() else {
        return None;
    };
    if *m < 2 || n - m > 1 || rows.get(2).is_some_and(|r| r.2 >= *m) || a.is_subset(b) || b.is_subset(a) {
        return None;
    }
    let shared = topic.iter().filter(|x| a.contains(*x) && b.contains(*x)).count();
    if shared < 2 || shared + 1 < *n {
        return None;
    }
    if !same_qualifiers(qualifiers, a, b) {
        return None;
    }
    if !matches!(wh, "what" | "which" | "when" | "where") || shared < 2 {
        return None;
    }
    if shared * 2 < topic.len() || a.difference(b).count() < 2 || b.difference(a).count() < 2 {
        return None;
    }
    Some(Decision::Alternatives([*rid, *other]))
}

#[cfg(test)]
mod tests;
