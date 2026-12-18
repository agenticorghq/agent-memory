//! Test whether two statements about the same proposition express incompatible choices.

use super::{cardinal, fts, normalized, FtsToken, Words};

pub(super) fn attribution(word: &str) -> bool {
    matches!(
        word,
        "said"
            | "says"
            | "say"
            | "saying"
            | "stated"
            | "states"
            | "stating"
            | "recorded"
            | "records"
            | "reported"
            | "reports"
            | "listed"
            | "lists"
            | "indicated"
            | "indicates"
            | "shows"
            | "showed"
            | "confirms"
            | "confirmed"
            | "confirming"
            | "gives"
            | "gave"
            | "credits"
            | "credited"
            | "logged"
            | "logs"
            | "wrote"
            | "writes"
            | "puts"
    )
}

pub(super) fn document(word: &str) -> bool {
    matches!(
        word,
        "report"
            | "receipt"
            | "invoice"
            | "tally"
            | "count"
            | "manifest"
            | "sheet"
            | "note"
            | "card"
            | "log"
            | "record"
            | "statement"
            | "transcript"
            | "register"
            | "ledger"
            | "memo"
            | "minutes"
            | "checklist"
            | "form"
            | "slip"
            | "account"
            | "docket"
            | "printout"
            | "closeout"
            | "handover"
            | "certificate"
            | "voucher"
            | "roster"
            | "journal"
            | "logbook"
            | "summary"
    )
}

pub(super) fn opposite(a: &str, b: &str) -> bool {
    let lexical = [
        ("open", "close"),
        ("attend", "miss"),
        ("approv", "reject"),
        ("accept", "declin"),
        ("accept", "reject"),
        ("allow", "forbid"),
        ("pass", "fail"),
        ("present", "absent"),
        ("present", "miss"),
        ("instal", "absent"),
        ("instal", "miss"),
        ("fit", "absent"),
        ("fit", "miss"),
        ("intact", "snap"),
        ("intact", "broken"),
        ("intact", "torn"),
        ("intact", "damag"),
        ("intact", "split"),
        ("intact", "crack"),
        ("lock", "open"),
        ("lock", "unlock"),
        ("return", "outstand"),
        ("visibl", "invisibl"),
        ("includ", "omit"),
        ("oper", "inop"),
        ("function", "nonfunct"),
        ("enabl", "disabl"),
        ("avail", "unavail"),
        ("connect", "disconnect"),
        ("includ", "exclud"),
        ("work", "broken"),
        ("repair", "unrepair"),
    ];
    lexical.iter().any(|&(p, n)| (a, b) == (p, n) || (b, a) == (p, n))
        || super::super::lexicon::semantic::opposite(a, b)
        || a.strip_prefix("un").is_some_and(|tail| tail.len() > 2 && tail == b)
        || b.strip_prefix("un").is_some_and(|tail| tail.len() > 2 && tail == a)
}

pub(super) fn proposition(words: &[String]) -> Option<(Vec<&str>, Option<usize>)> {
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
            "without" | "neither" | "possibl" | "possibli" | "probabl" | "suppos" | "supposedli" | "plan" | "intend" | "might" | "may"
            | "could" | "would" | "should" | "if" | "whether" | "will" => return None,
            _ => plain.push(w.as_str()),
        }
    }
    Some((plain, negative))
}

pub(super) fn opposite_proposition(a: &[String], b: &[String], choices: Option<(&str, &str)>) -> Option<Words> {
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
    let mut differences = a.iter().zip(&b).filter(|(x, y)| x != y);
    let (&x, &y) = differences.next()?;
    if differences.next().is_some() || !opposite(x, y) && choices != Some((x, y)) && choices != Some((y, x)) {
        return None;
    }
    Some(Words::from([x.to_owned(), y.to_owned()]))
}

pub(super) fn choice_values(at: &[FtsToken], bt: &[FtsToken], (x, y): (&str, &str)) -> bool {
    let selected = |tokens: &[FtsToken], value: &str, other: &str| {
        let mut selections = tokens.iter().enumerate().filter(|(_, t)| fts::stem(&t.text) == value);
        selections.next().and_then(|(i, _)| i.checked_sub(1)).is_some_and(|i| {
            let prev = tokens[i].text.as_str();
            matches!(prev, "is" | "are" | "was" | "were" | "by" | "as") || prev.ends_with("ed")
        }) && selections.next().is_none()
            && !tokens.iter().any(|t| fts::stem(&t.text) == other)
    };
    (selected(at, x, y) && selected(bt, y, x)) || (selected(at, y, x) && selected(bt, x, y))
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

pub(super) fn method_disagreement(a: &str, at: &[FtsToken], b: &str, bt: &[FtsToken], options: (&str, &str)) -> Option<Words> {
    let (x, y) = options;
    let aligned = |x, y| match (method(a, at, x, y), method(b, bt, y, x)) {
        (Some(left), Some(right)) => left.len() >= 3 && left == right,
        _ => false,
    };
    (aligned(x, y) || aligned(y, x)).then(|| [x.to_owned(), y.to_owned()].into_iter().collect())
}
