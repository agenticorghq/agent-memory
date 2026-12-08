//! What `setup --harness` writes: the hook entries of Claude Code's `settings.json` and Codex's
//! `notify` line in `config.toml`. Pure functions from the file's text (or its absence) to the
//! new text, so that the change can be shown first and tested without touching any file.

use serde_json::{json, Map, Value};

/// A planned edit of one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Planned {
    /// The file's new text.
    pub after: String,
    /// The lines shown to the person before anything is written.
    pub added: Vec<String>,
    /// Nothing to write: the hooks are already installed as asked.
    pub unchanged: bool,
}

/// Claude Code hooks installed: `(event, matcher)`.
const CLAUDE_EVENTS: &[(&str, Option<&str>)] = &[
    ("PostToolUse", Some("Bash")),
    ("PostToolUseFailure", Some("Bash")),
    ("Stop", None),
    ("SessionEnd", None),
];

/// Whether a hook command is one this program installed (any arguments).
fn is_ours(command: &str) -> bool {
    command.contains("capture --hook claude-code")
}

/// Adds (or updates) the capture hooks in a Claude Code settings file.
pub fn plan_claude_code(existing: Option<&str>, command: &str) -> Result<Planned, String> {
    let mut root: Value = match existing.map(str::trim) {
        None | Some("") => Value::Object(Map::new()),
        Some(text) => serde_json::from_str(text)
            .map_err(|e| format!("the settings file is not valid JSON ({e}); fix it first, nothing was changed"))?,
    };
    let obj = root
        .as_object_mut()
        .ok_or("the settings file is not a JSON object; nothing was changed")?;
    let hooks = obj.entry("hooks").or_insert_with(|| Value::Object(Map::new()));
    let hooks = hooks
        .as_object_mut()
        .ok_or("`hooks` in the settings file is not an object; nothing was changed")?;
    let mut added = Vec::new();
    for (event, matcher) in CLAUDE_EVENTS {
        let groups = hooks.entry(*event).or_insert_with(|| Value::Array(vec![]));
        let groups = groups
            .as_array_mut()
            .ok_or_else(|| format!("`hooks.{event}` is not a list; nothing was changed"))?;
        let mut found = false;
        let mut changed = false;
        for g in groups.iter_mut() {
            let Some(list) = g.get_mut("hooks").and_then(Value::as_array_mut) else {
                continue;
            };
            for h in list.iter_mut() {
                let Some(c) = h.get("command").and_then(Value::as_str) else {
                    continue;
                };
                if !is_ours(c) {
                    continue;
                }
                found = true;
                if c != command {
                    h["command"] = Value::String(command.to_string());
                    changed = true;
                }
            }
        }
        let shown = match matcher {
            Some(m) => format!("{event} (matcher {m}): {command}"),
            None => format!("{event}: {command}"),
        };
        if !found {
            let mut group = json!({ "hooks": [ { "type": "command", "command": command } ] });
            if let Some(m) = matcher {
                group["matcher"] = Value::String((*m).to_string());
            }
            groups.push(group);
            added.push(shown);
        } else if changed {
            added.push(format!("{shown}  (updated)"));
        }
    }
    let unchanged = added.is_empty();
    let after = serde_json::to_string_pretty(&root).map_err(|e| e.to_string())? + "\n";
    Ok(Planned { after, added, unchanged })
}

fn toml_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn is_table_header(line: &str) -> bool {
    line.trim_start().starts_with('[')
}

/// Sets the top-level `notify` of a Codex `config.toml` to the capture program. Another program
/// already set there is never replaced: Codex takes one, and it is the person's.
pub fn plan_codex(existing: Option<&str>, argv: &[String]) -> Result<Planned, String> {
    let text = existing.unwrap_or("");
    let value = format!("[{}]", argv.iter().map(|a| toml_string(a)).collect::<Vec<_>>().join(", "));
    let line = format!("notify = {value}");
    let lines: Vec<&str> = text.lines().collect();
    let top = lines.iter().position(|l| is_table_header(l)).unwrap_or(lines.len());
    if let Some(i) = lines[..top]
        .iter()
        .position(|l| l.trim_start().starts_with("notify") && l.contains('='))
    {
        let current = lines[i];
        let compact = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>();
        let rhs = current.split_once('=').map_or("", |x| x.1);
        if compact(rhs) == compact(&value) {
            return Ok(Planned {
                after: text.to_string(),
                added: vec![],
                unchanged: true,
            });
        }
        let single_line = rhs.trim_start().starts_with('[') && rhs.contains(']');
        if single_line && rhs.contains("capture") && rhs.contains("--hook") && rhs.contains("codex") {
            let mut out: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
            out[i] = line.clone();
            return Ok(Planned {
                after: out.join("\n") + "\n",
                added: vec![format!("{line}  (updated)")],
                unchanged: false,
            });
        }
        return Err(format!(
            "config.toml already sets `{}`: Codex runs one notify program, so it was left alone; point it at `agent-memory capture --hook codex` yourself, or remove the line and run setup again",
            current.trim()
        ));
    }
    let mut out: Vec<String> = lines[..top].iter().map(|l| l.to_string()).collect();
    if out.last().is_some_and(|l| !l.trim().is_empty()) {
        out.push(String::new());
    }
    out.push("# agent-memory: capture each completed turn".into());
    out.push(line.clone());
    if top < lines.len() {
        out.push(String::new());
        out.extend(lines[top..].iter().map(|l| l.to_string()));
    }
    Ok(Planned {
        after: out.join("\n") + "\n",
        added: vec![line],
        unchanged: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CMD: &str = "agent-memory capture --hook claude-code";

    #[test]
    fn claude_settings_get_the_four_hooks_and_keep_the_rest() {
        let p = plan_claude_code(
            Some(r#"{"model":"opus","hooks":{"PreToolUse":[{"matcher":"*","hooks":[{"type":"command","command":"lint"}]}]}}"#),
            CMD,
        )
        .unwrap();
        let v: Value = serde_json::from_str(&p.after).unwrap();
        assert_eq!(v["model"], "opus");
        assert_eq!(v["hooks"]["PreToolUse"][0]["hooks"][0]["command"], "lint");
        assert_eq!(v["hooks"]["PostToolUse"][0]["matcher"], "Bash");
        assert_eq!(v["hooks"]["PostToolUseFailure"][0]["hooks"][0]["command"], CMD);
        assert_eq!(v["hooks"]["Stop"][0]["hooks"][0]["type"], "command");
        assert!(v["hooks"]["Stop"][0].get("matcher").is_none());
        assert_eq!(v["hooks"]["SessionEnd"][0]["hooks"][0]["command"], CMD);
        assert!(v["hooks"]["SessionEnd"][0].get("matcher").is_none());
        assert_eq!(p.added.len(), 4);
        assert!(!p.unchanged);
    }

    #[test]
    fn running_setup_twice_changes_nothing_and_new_arguments_update_in_place() {
        let first = plan_claude_code(None, CMD).unwrap();
        let again = plan_claude_code(Some(&first.after), CMD).unwrap();
        assert!(again.unchanged && again.added.is_empty());
        assert_eq!(again.after, first.after);
        let with_agent = format!("{CMD} --agent billing");
        let updated = plan_claude_code(Some(&first.after), &with_agent).unwrap();
        assert_eq!(updated.added.len(), 4);
        let v: Value = serde_json::from_str(&updated.after).unwrap();
        assert_eq!(v["hooks"]["Stop"].as_array().unwrap().len(), 1, "updated, not duplicated");
        assert_eq!(v["hooks"]["Stop"][0]["hooks"][0]["command"], with_agent.as_str());
    }

    #[test]
    fn a_broken_settings_file_is_refused_untouched() {
        assert!(plan_claude_code(Some("{ not json"), CMD).unwrap_err().contains("not valid JSON"));
        assert!(plan_claude_code(Some("[1]"), CMD).is_err());
        assert!(plan_claude_code(Some(r#"{"hooks":{"Stop":{}}}"#), CMD).is_err());
    }

    fn argv() -> Vec<String> {
        ["agent-memory", "capture", "--hook", "codex"].map(String::from).to_vec()
    }

    #[test]
    fn codex_notify_goes_before_the_first_table() {
        let p = plan_codex(Some("model = \"gpt-5\"\n\n[profiles.fast]\nmodel = \"x\"\n"), &argv()).unwrap();
        assert_eq!(
            p.after,
            "model = \"gpt-5\"\n\n# agent-memory: capture each completed turn\nnotify = [\"agent-memory\", \"capture\", \"--hook\", \"codex\"]\n\n[profiles.fast]\nmodel = \"x\"\n"
        );
        let again = plan_codex(Some(&p.after), &argv()).unwrap();
        assert!(again.unchanged);
    }

    #[test]
    fn codex_creates_the_file_and_never_replaces_another_notify_program() {
        let p = plan_codex(None, &argv()).unwrap();
        assert!(p.after.contains("notify = [\"agent-memory\""));
        let err = plan_codex(Some("notify = [\"python3\", \"/home/me/notify.py\"]\n"), &argv()).unwrap_err();
        assert!(err.contains("already sets") && err.contains("notify.py"));
        // A notify inside a table is not the top-level key.
        assert!(plan_codex(Some("[tui]\nnotify = [\"x\"]\n"), &argv()).is_ok());
    }

    #[test]
    fn our_own_line_with_other_arguments_is_updated() {
        let old = "notify = [\"agent-memory\", \"capture\", \"--hook\", \"codex\"]\n";
        let mut a = argv();
        a.extend(["--agent".to_string(), "billing".to_string()]);
        let p = plan_codex(Some(old), &a).unwrap();
        assert!(p.after.contains("\"--agent\", \"billing\"") && !p.unchanged);
    }
}
