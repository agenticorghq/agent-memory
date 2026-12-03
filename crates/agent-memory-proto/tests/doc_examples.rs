//! I-14: every example of interfaces §3.2 and §8 decodes. Requests (`→`) decode as the
//! operation's `XRequest`, responses (`←`, without the synthesized `ok`) as its `XResponse`.
#![cfg(feature = "json")]
#![forbid(unsafe_code)]

use agent_memory_proto::catalogue::by_cli;
use agent_memory_proto::json;

fn examples(doc: &str) -> Vec<(String, char, String)> {
    let mut out = Vec::new();
    let mut op = String::new();
    let mut in_block = false;
    let mut chunk: Option<(char, String)> = None;
    for line in doc.lines() {
        if line.starts_with("### 3.2 Response") {
            op = "remember".into();
        } else if let Some(rest) = line.strip_prefix("### 8.") {
            op = rest.split('`').nth(1).unwrap_or_default().to_string();
        } else if line.starts_with("## 9.") {
            break;
        }
        if line.trim() == "```json" {
            in_block = true;
            continue;
        }
        if in_block && line.trim() == "```" {
            in_block = false;
            if let Some((dir, text)) = chunk.take() {
                out.push((op.clone(), dir, text));
            }
            continue;
        }
        if !in_block || op.is_empty() {
            continue;
        }
        let t = line.trim_start();
        let arrow = t.chars().next().filter(|c| *c == '→' || *c == '←');
        match arrow {
            Some(a) => {
                if let Some((dir, text)) = chunk.take() {
                    out.push((op.clone(), dir, text));
                }
                chunk = Some((a, t[a.len_utf8()..].to_string()));
            }
            None => match chunk.as_mut() {
                Some((_, text)) => {
                    text.push('\n');
                    text.push_str(line);
                }
                // A bare response (§3.2).
                None => chunk = Some(('←', line.to_string())),
            },
        }
    }
    out
}

#[test]
fn every_example_decodes() {
    let doc = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/agent-memory-interfaces.md")).unwrap();
    let all = examples(&doc);
    assert!(all.len() >= 12, "found {} examples", all.len());
    let mut failures = Vec::new();
    for (op, dir, text) in &all {
        let spec = by_cli(op).unwrap_or_else(|| panic!("unknown operation {op}"));
        let mut v: serde_json::Value = match serde_json::from_str(text) {
            Ok(v) => v,
            Err(e) => {
                failures.push(format!("{op} {dir}: not JSON: {e}"));
                continue;
            }
        };
        let name = if *dir == '→' { spec.request } else { spec.response };
        if let Some(o) = v.as_object_mut() {
            o.remove("ok");
        }
        if let Err(e) = json::decode(name, &v) {
            failures.push(format!("{op} {dir}: {e}"));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}
