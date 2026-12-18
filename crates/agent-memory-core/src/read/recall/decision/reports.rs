//! Compare claims only after the caller has resolved the subject and snapshot.
//! A disagreement changes the evidence status. It never writes a new belief.

use super::{fts, terms, Decision, HashSet, Kind, Memory};
use crate::text::fts::FtsToken;
use std::cell::OnceCell;

mod alternatives;
mod attributed;
mod order;
mod quantity;
mod records;
mod rivals;
mod semantic;
use alternatives::{choice_values, method_disagreement, opposite, opposite_proposition, proposition};
use quantity::quantities_disagree;

type Words = HashSet<String>;

pub(super) fn order_conflict(query: &str, names: &[String], rows: &[&Memory]) -> Option<Decision> {
    order::select(query, names, rows)
}

fn independent(a: &Memory, b: &Memory) -> bool {
    a.rid != b.rid
        && a.text != b.text
        && a.supersedes != Some(b.rid)
        && b.supersedes != Some(a.rid)
        && a.valid_to.is_none_or(|end| end > b.valid_from)
        && b.valid_to.is_none_or(|end| end > a.valid_from)
        && !a.source.as_ref().zip(b.source.as_ref()).is_some_and(|(a, b)| a.source == b.source)
}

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

use alternatives::{attribution, document};

fn assertion<'a>(text: &str, tokens: &'a [FtsToken], prefix_has_doc: bool) -> (&'a [FtsToken], &'a [FtsToken]) {
    if matches!(tokens, [according, to, ..] if according.text == "according" && to.text == "to") {
        if let Some(i) = tokens.windows(2).position(|p| text[p[0].end..p[1].start].contains(',')) {
            let frame = (2..=i)
                .find(|&j| records::contextual(&tokens[j].text))
                .map_or(&tokens[..0], |j| &tokens[j..=i]);
            return (&tokens[i + 1..], frame);
        }
    }
    let mut document_position = None;
    for (i, t) in tokens.iter().enumerate() {
        let next = tokens.get(i + 1);
        if i > 0 && matches!(t.text.as_str(), "told" | "informed" | "notified") {
            if let Some(rel) = tokens[i + 1..].iter().take(4).position(|w| w.text == "that") {
                return (&tokens[i + 2 + rel..], &tokens[..0]);
            }
        }
        if i > 0 && attribution(&t.text) && (document_position.is_some() || prefix_has_doc || next.is_some_and(|t| t.text == "that")) {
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
    // Keep the predicate in an inflected statement comparable to the
    // infinitive in a question without merging payer and recipient.
    let word = match word {
        "paid" => "pay",
        "spent" => "spend",
        "bought" => "buy",
        "sold" => "sell",
        _ => word,
    };
    if let Some(base) = word.strip_prefix("un").filter(|base| base.len() > 2) {
        return format!("un{}", fts::stem(base));
    }
    fts::stem(word)
}

fn normalized(text: &str, tokens: &[FtsToken]) -> Vec<String> {
    (0..tokens.len()).filter_map(|i| word(text, tokens, i)).collect()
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
struct Clause<'a> {
    text: &'a str,
    tokens: Vec<FtsToken>,
    claim: std::ops::Range<usize>,
    words: Vec<String>,
    scope: Vec<String>,
    claims: [Option<records::Claim>; 2],
    interval: Option<rivals::Reading>,
}

fn leading_scope<'a>(text: &str, tokens: &'a [FtsToken]) -> (&'a [FtsToken], &'a [FtsToken]) {
    if tokens.first().is_some_and(|t| records::contextual(&t.text)) {
        if let Some(i) = tokens.windows(2).position(|pair| text[pair[0].end..pair[1].start].contains(',')) {
            return tokens.split_at(i + 1);
        }
    }
    (&tokens[..0], tokens)
}

fn assertions(text: &str) -> Vec<Clause<'_>> {
    clauses(text)
        .map(|text| {
            let tokens = fts::unicode61(text);
            let (prefix, rest) = leading_scope(text, &tokens);
            let (claim, introduction) = assertion(text, rest, prefix.iter().any(|t| document(&t.text)));
            let (claim_prefix, claim) = leading_scope(text, claim);
            let start = tokens.len() - claim.len();
            let claim = without_summary(claim);
            let range = start..start + claim.len();
            let words = normalized(text, claim);
            let mut scope = normalized(text, prefix);
            scope.extend(normalized(text, introduction));
            scope.extend(normalized(text, claim_prefix));
            let claims = records::claims(text, claim, &scope, &words);
            let mut clause = Clause {
                text,
                tokens,
                claim: range,
                words,
                scope,
                claims,
                interval: None,
            };
            clause.interval = rivals::reading(&clause);
            clause
        })
        .collect()
}

fn compare_assertions(
    a: &[Clause<'_>],
    b: &[Clause<'_>],
    options: Option<(&str, &str)>,
    count: Option<&str>,
    same_named_scope: bool,
    relevant: impl Fn(&Words, &Words, &Words) -> bool,
) -> bool {
    for a in a {
        for b in b {
            let words = OnceCell::new();
            let matches = |heads: Words| {
                let (left, right) = words.get_or_init(|| {
                    (
                        a.words.iter().chain(&a.scope).cloned().collect(),
                        b.words.iter().chain(&b.scope).cloned().collect(),
                    )
                });
                relevant(&heads, left, right)
            };
            for (x, y) in a.claims.iter().zip(&b.claims) {
                if x.as_ref().zip(y.as_ref()).and_then(|(x, y)| x.disagreement(y)).is_some_and(matches) {
                    return true;
                }
            }
            if same_named_scope && a.scope == b.scope {
                let at = &a.tokens[a.claim.clone()];
                let bt = &b.tokens[b.claim.clone()];
                if opposite_proposition(&a.words, &b.words, options.filter(|&choices| choice_values(at, bt, choices)))
                    .or_else(|| options.and_then(|options| method_disagreement(a.text, at, b.text, bt, options)))
                    .or_else(|| state_disagreement(a.text, at, b.text, bt))
                    .or_else(|| quantities_disagree(a.text, at, b.text, bt, count))
                    .is_some_and(matches)
                {
                    return true;
                }
            }
        }
    }
    false
}

pub(super) fn contradictory(a: &str, b: &str, left: &Words, right: &Words) -> bool {
    left.intersection(right).count() >= 2 && compare_assertions(&assertions(a), &assertions(b), None, None, true, |_, _, _| true)
}

fn choice(query: &[FtsToken]) -> Option<(String, String)> {
    let i = query.iter().position(|t| t.text == "or")?;
    let left = &query.get(i.checked_sub(1)?)?.text;
    let mut right_idx = i + 1;
    while query
        .get(right_idx)
        .is_some_and(|t| matches!(t.text.as_str(), "still" | "already" | "instead" | "now"))
    {
        right_idx += 1;
    }
    let right = &query.get(right_idx)?.text;
    let right = if query.get(i.checked_sub(2)?).is_some_and(|t| t.text == *right) {
        &query.get(right_idx + 1)?.text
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
    // In a bare agreement question, a count of the reports does not
    // qualify the subject of their assertions.
    if let Some((i, _)) = tokens
        .iter()
        .enumerate()
        .find(|(_, t)| matches!(t.text.as_str(), "agree" | "disagree" | "conflict"))
    {
        if matches!(&tokens[..i], [aux, prefix @ .., source]
            if matches!(aux.text.as_str(), "do" | "does" | "did")
                && matches!(source.text.as_str(), "reports" | "accounts" | "sources" | "statements")
                && prefix.iter().all(|t| matches!(t.text.as_str(), "the" | "these" | "those" | "both" | "two" | "2")))
            && tokens
                .get(i + 1)
                .is_some_and(|t| matches!(t.text.as_str(), "on" | "about" | "over"))
        {
            let subject = terms(&query[tokens[i + 1].end..]);
            anchors.retain(|w| subject.contains(w));
            return anchors;
        }
    }
    if tokens.first().is_some_and(|t| matches!(t.text.as_str(), "what" | "which")) {
        if let Some(i) = tokens.iter().position(|t| matches!(t.text.as_str(), "do" | "does" | "did")) {
            if (2..=5).contains(&i) {
                anchors.remove(&fts::stem(&tokens[i - 1].text));
            }
        }
    }
    // Strip discourse planning filler ("on the day we're planning for") and verb particles
    // ("put down", "set out") so they do not hide two genuinely competing alternatives.
    for w in tokens.windows(2) {
        if matches!(w[0].text.as_str(), "put" | "set" | "write" | "lay") && matches!(w[1].text.as_str(), "down" | "out" | "up") {
            anchors.remove(&fts::stem(&w[1].text));
        }
    }
    if tokens.windows(3).any(|w| w[0].text == "we" && w[1].text == "re" && w[2].text == "planning") {
        for word in ["we", "re", "plan", "day"] {
            anchors.remove(word);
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

fn generic_action(w: &str) -> bool {
    matches!(
        w,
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
            | "down"
            | "out"
            | "stock"
    )
}

// Distinguishing a season, a named product variant or a destination
// matters more than which reporting verb a particular source uses.
pub(super) fn same_qualifiers(topic: &Words, a: &Words, b: &Words) -> bool {
    topic.iter().all(|w| a.contains(w) == b.contains(w) || generic_action(w))
}

fn possessive(text: &str, tokens: &[FtsToken]) -> bool {
    tokens.windows(2).any(|p| {
        p[1].text == "s" && text[p[0].start..p[0].end].starts_with(char::is_uppercase) && text[p[0].end..p[1].start].contains(['\'', '’'])
    })
}

fn starts_with_name(tokens: &[FtsToken], name: &[String]) -> bool {
    tokens.len() >= name.len() && tokens.iter().take(name.len()).map(|t| &t.text).eq(name)
}

// An explicit actor can also be the author of a report about somebody
// else. Compare only the attributed clause and keep active/passive roles.
fn binds_actor(tokens: &[FtsToken], names: &[Vec<String>]) -> bool {
    names.iter().any(|name| {
        starts_with_name(tokens, name)
            || tokens
                .iter()
                .enumerate()
                .any(|(i, t)| t.text == "by" && starts_with_name(&tokens[i + 1..], name))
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
pub(super) fn claim_conflict<'a>(query: &str, topic: &Words, names: &[String], rows: &[&'a Memory]) -> Option<Decision> {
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
    let interval = rivals::question(query, &query_tokens);
    let names: Vec<_> = names
        .iter()
        .map(|name| fts::unicode61(name).into_iter().map(|t| t.text).collect::<Vec<_>>())
        .filter(|name| !name.is_empty())
        .collect();
    let asks_actor = query_tokens.iter().enumerate().any(|(i, t)| {
        matches!(t.text.as_str(), "do" | "does" | "did" | "have" | "has" | "had")
            && names.iter().any(|name| {
                starts_with_name(&query_tokens[i + 1..], name) && query_tokens.get(i + 1 + name.len()).is_some_and(|t| t.text != "s")
            })
    });
    let scoped_claims = |m: &'a Memory| {
        let mut clauses = assertions(&m.text);
        if asks_actor {
            clauses.retain(|c| binds_actor(&c.tokens[c.claim.clone()], &names));
        }
        clauses
    };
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
            Some((*m, named, words, OnceCell::new()))
        })
        .collect();
    for (i, (a, an, aw, assertions_a)) in facts.iter().enumerate() {
        for (b, bn, bw, assertions_b) in &facts[i + 1..] {
            if !independent(a, b) || aw.is_disjoint(bw) {
                continue;
            }
            let left = assertions_a.get_or_init(|| scoped_claims(a));
            let right = assertions_b.get_or_init(|| scoped_claims(b));
            let interval_conflict = interval.as_ref().is_some_and(|question| {
                left.iter().filter_map(|c| c.interval.as_ref()).any(|a| {
                    right
                        .iter()
                        .filter_map(|c| c.interval.as_ref())
                        .any(|b| rivals::disagree(question, a, b))
                })
            });
            let aligned = interval_conflict
                || compare_assertions(left, right, options, count.as_deref(), an == bn, |heads, left, right| {
                    addresses_question(&query_tokens, &required, left, right, heads, options)
                });
            // A report may give the event frame in its attribution
            // instead of the assertion. This fallback requires two
            // single-claim sources. Never splice unrelated clauses.
            if aligned
                || !names.is_empty()
                    && matches!(
                        (attributed::primary_claim(&a.text, left), attributed::primary_claim(&b.text, right)),
                        (Some((x, am)), Some((y, bm)))
                            if !(x.interval.is_some() && y.interval.is_some())
                                && attributed::disagree(query, &query_tokens, topic, options, (x, aw, *an, am), (y, bw, *bn, bm))
                    )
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
            || heads.contains(w)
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
        if query[i + 1].text == "much" && heads.contains("money") {
            return true;
        }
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

// The object class in a choice question may be absent from the answers.
// Align the verb only for a named actor making an affirmative choice.
// Picking an item up or picking it apart is a different action.
fn selection(tokens: &[FtsToken], names: &[String], question: bool) -> Option<String> {
    for (i, t) in tokens.iter().enumerate() {
        let next = tokens.get(i + 1).map(|t| t.text.as_str());
        let choice = if question {
            matches!(t.text.as_str(), "pick" | "choose" | "select")
        } else {
            matches!(t.text.as_str(), "picked" | "chose" | "selected") && next.is_some()
        };
        if !choice || matches!(next, Some("up" | "out" | "apart" | "on" | "to")) {
            continue;
        }
        if names.iter().any(|name| {
            let actor = fts::unicode61(name);
            let Some(start) = i.checked_sub(actor.len()) else {
                return false;
            };
            !actor.is_empty()
                && (!question || start > 0 && tokens[start - 1].text == "did")
                && tokens[start..i].iter().map(|t| &t.text).eq(actor.iter().map(|t| &t.text))
        }) {
            return Some(fts::stem(&t.text));
        }
    }
    None
}

/// Compare direct facts on one proposition. Exclude typed state and
/// multi-part requests. Specific property questions have a separate guard.
pub(super) fn competing(query: &str, topic: &Words, qualifiers: &Words, names: &[String], rows: &[&Memory]) -> Option<Decision> {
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
    let core: Words = qualifiers.iter().filter(|w| !generic_action(w)).cloned().collect();
    let basis = if core.len() >= 2 { &core } else { topic };
    let choice = matches!(wh, "what" | "which").then(|| selection(&tokens, names, true)).flatten();
    let mut rows: Vec<_> = [first, second]
        .into_iter()
        .chain(facts)
        .filter_map(|m| {
            let mut words = terms(&m.text);
            if let Some(verb) = &choice {
                let tokens = fts::unicode61(&m.text);
                if m.text.len() > crate::read::recall::pack::GIST_MAX || super::attribute::is_prospective_or_denied(&tokens) {
                    return None;
                }
                words.remove(&selection(&tokens, names, false)?);
                words.insert(verb.clone());
            }
            let aligned = topic.intersection(&words).count();
            let core_aligned = basis.intersection(&words).count();
            (aligned > 0).then_some((m.rid, words, aligned, core_aligned))
        })
        .collect();
    rows.sort_by_key(|r| std::cmp::Reverse(r.2));
    let [(rid, a, _, cn), (other, b, m, cm), ..] = rows.as_slice() else {
        return None;
    };
    if *m < 2 || *cm < 2 || cn.abs_diff(*cm) > 1 || rows.get(2).is_some_and(|r| r.2 >= *m) || a.is_subset(b) || b.is_subset(a) {
        return None;
    }
    let shared = basis.iter().filter(|x| a.contains(*x) && b.contains(*x)).count();
    if shared < 2 || shared + 1 < (*cn).max(*cm) {
        return None;
    }
    if !same_qualifiers(qualifiers, a, b) {
        return None;
    }
    if !matches!(wh, "what" | "which" | "when" | "where") || shared < 2 {
        return None;
    }
    if shared * 2 < basis.len() || a.difference(b).count() < 2 || b.difference(a).count() < 2 {
        return None;
    }
    Some(Decision::Alternatives([*rid, *other]))
}

#[cfg(test)]
mod tests;
