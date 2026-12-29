//! Histories from a file: dated writes, captured messages, questions and expected results, laid out by `tools/blind-set/layout.py`
//! and `groups.py`.
//! Labels stay on the gold side, as for the built-in splits.
use super::types::{Gold, History, Kind, Step};
use serde_json::Value;

/// With `--split audit`, the path of a file of histories to replay instead of the built-in ones.
pub(super) const PATH: &str = "AGENT_MEMORY_PERSONA_SET";

/// The history number `persona` of the file. A bad file stops the run, so that it cannot be scored in part.
pub(super) fn load(path: &str, persona: usize, size: usize) -> (History, Vec<Gold>) {
    assert_eq!(size, 0, "{PATH}: histories from a file have no background archive");
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{PATH}: {path}: {e}"));
    parse(&text, persona).unwrap_or_else(|e| panic!("{PATH}: {path}: {e}"))
}

fn parse(text: &str, persona: usize) -> Result<(History, Vec<Gold>), String> {
    let set: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let histories = set.as_array().ok_or("expected a list of histories")?;
    let history = histories
        .get(persona)
        .ok_or_else(|| format!("history {persona} of {0}: use --personas {0}", histories.len()))?;
    let steps = list(history, "steps")?.iter().map(step).collect::<Result<_, _>>()?;
    let gold = list(history, "gold")?.iter().map(annotation).collect::<Result<_, _>>()?;
    Ok((History { preload: 0, steps }, gold))
}

fn step(value: &Value) -> Result<Step, String> {
    let (method, probe) = match string(value, "method")?.as_str() {
        "Remember" => ("Remember", false),
        "Capture" => ("Capture", false),
        "Recall" => ("Recall", true),
        other => return Err(format!("unknown method {other}")),
    };
    Ok(Step {
        at_ms: value["at_ms"].as_i64().ok_or("at_ms: expected a whole number")?,
        session: string(value, "session")?,
        id: string(value, "id")?,
        method,
        input: value["input"].clone(),
        probe,
    })
}

fn annotation(value: &Value) -> Result<Gold, String> {
    let kind = match string(value, "kind")?.as_str() {
        "answerable" => Kind::Answerable,
        "absent" => Kind::Absent,
        "ambiguous" => Kind::Ambiguous,
        "conflict" => Kind::Conflict,
        other => return Err(format!("unknown kind {other}")),
    };
    Ok(Gold {
        id: string(value, "id")?,
        // Reports hold static names; a file has a few hundred short ones.
        category: Box::leak(string(value, "category")?.into_boxed_str()),
        kind,
        groups: list(value, "groups")?.iter().map(strings).collect::<Result<_, _>>()?,
        forbidden: strings(&value["forbidden"])?,
        required_text: strings(&value["required_text"])?,
        forbidden_text: strings(&value["forbidden_text"])?,
        ..Gold::default()
    })
}

fn list<'a>(value: &'a Value, key: &str) -> Result<&'a Vec<Value>, String> {
    value[key].as_array().ok_or_else(|| format!("{key}: expected a list"))
}

fn string(value: &Value, key: &str) -> Result<String, String> {
    value[key]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("{key}: expected a text"))
}

fn strings(value: &Value) -> Result<Vec<String>, String> {
    let items = value.as_array().ok_or("expected a list of texts")?;
    items
        .iter()
        .map(|v| v.as_str().map(str::to_owned).ok_or_else(|| "expected a text".into()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SET: &str = r#"[{
        "steps": [
            {"at_ms": 1, "session": "s", "id": "note", "method": "Remember", "input": {"text": "Ana Gil keeps bees."}},
            {"at_ms": 1, "session": "s", "id": "said", "method": "Capture", "input": {"events": []}},
            {"at_ms": 2, "session": "s", "id": "bees", "method": "Recall", "input": {"query": "What does Ana Gil keep?"}}
        ],
        "gold": [{"id": "bees", "category": "own_language", "kind": "answerable", "groups": [["note"]],
                  "forbidden": [], "required_text": [], "forbidden_text": []}]
    }]"#;

    #[test]
    fn a_file_gives_the_same_shapes_as_the_built_in_splits() {
        let (history, gold) = parse(SET, 0).unwrap();
        assert_eq!(
            history.steps.iter().map(|s| (s.method, s.probe)).collect::<Vec<_>>(),
            [("Remember", false), ("Capture", false), ("Recall", true)]
        );
        assert_eq!((gold[0].category, gold[0].kind), ("own_language", Kind::Answerable));
        assert_eq!(gold[0].groups, [["note"]]);
    }

    #[test]
    fn a_wrong_file_is_refused() {
        assert!(parse(SET, 1).unwrap_err().contains("--personas 1"));
        for (from, to) in [
            ("Recall", "Forget"),
            ("answerable", "maybe"),
            ("\"kind\"", "\"sort\""),
            ("\"at_ms\": 1", "\"at\": 1"),
            ("\"forbidden\"", "\"banned\""),
        ] {
            assert!(parse(&SET.replace(from, to), 0).is_err(), "{from} -> {to}");
        }
    }
}
