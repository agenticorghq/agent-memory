//! Extraction of the IDL from interfaces §14, and of the catalogue of §7 (for I-14).

/// The `proto` blocks of interfaces §14, as `(file name, text)`, in document order. Each block
/// follows a `### 14.N <file>.proto` heading; the text is copied verbatim.
pub fn extract(doc: &str) -> Result<Vec<(String, String)>, String> {
    let section = section(doc, "## 14. ").ok_or("interfaces §14 not found")?;
    let mut out = Vec::new();
    let mut current: Option<String> = None;
    let mut block: Option<String> = None;
    for line in section.lines() {
        if let Some(text) = block.as_mut() {
            if line.trim_end() == "```" {
                let name = current.take().ok_or("a proto block without a heading")?;
                out.push((name, std::mem::take(text)));
                block = None;
            } else {
                text.push_str(line);
                text.push('\n');
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("### 14.") {
            let name = rest.split_whitespace().last().unwrap_or_default();
            if name.ends_with(".proto") {
                current = Some(name.to_string());
            }
        } else if line.trim_end() == "```proto" && current.is_some() {
            block = Some(String::new());
        }
    }
    if block.is_some() {
        return Err("unterminated proto block in §14".into());
    }
    if out.is_empty() {
        return Err("no proto blocks in §14".into());
    }
    Ok(out)
}

/// The CLI words of every operation listed in the tables of interfaces §7 (first column), with
/// alternatives (`rule add\|retract`) expanded. Rows of client commands composed of operations
/// are not tables and are not included.
pub fn catalogue_cli_words(doc: &str) -> Result<Vec<String>, String> {
    let section = section(doc, "## 7. ").ok_or("interfaces §7 not found")?;
    let mut words = Vec::new();
    for line in section.lines() {
        let Some(row) = line.strip_prefix("| ") else { continue };
        let first = row.split(" | ").next().unwrap_or_default();
        if first.starts_with("---") || !first.contains('`') {
            continue;
        }
        // Every backticked span of the first column is one CLI form.
        for (i, span) in first.split('`').enumerate() {
            if i % 2 == 1 {
                words.extend(expand_cli(span));
            }
        }
    }
    words.sort();
    words.dedup();
    Ok(words)
}

/// `rule add\|retract` → `rule add`, `rule retract`; `remember <text>` → `remember`;
/// `rule retract --key` → `rule retract`.
fn expand_cli(span: &str) -> Vec<String> {
    let mut stem: Vec<&str> = Vec::new();
    let mut last: Vec<String> = Vec::new();
    for word in span.split_whitespace() {
        if word.starts_with('<') || word.starts_with('-') || word.starts_with('[') {
            break;
        }
        if word.contains("\\|") || word.contains('|') {
            last = word.split(['\\', '|']).filter(|w| !w.is_empty()).map(str::to_string).collect();
            break;
        }
        stem.push(word);
    }
    let stem = stem.join(" ");
    if last.is_empty() {
        let w = stem.trim_end_matches("...").trim().to_string();
        return if w.is_empty() { vec![] } else { vec![w] };
    }
    last.into_iter()
        .map(|w| if stem.is_empty() { w } else { format!("{stem} {w}") })
        .collect()
}

/// The text of the section starting at the heading line that begins with `prefix`, up to the next
/// heading of the same level.
fn section<'a>(doc: &'a str, prefix: &str) -> Option<&'a str> {
    let start = doc.find(&format!("\n{prefix}"))? + 1;
    let level = prefix.split(' ').next().unwrap_or("##");
    let rest = &doc[start..];
    let body_start = rest.find('\n').map(|i| i + 1).unwrap_or(rest.len());
    let end = rest[body_start..]
        .find(&format!("\n{level} "))
        .map(|i| body_start + i + 1)
        .unwrap_or(rest.len());
    Some(&rest[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_alternatives() {
        assert_eq!(expand_cli("rule add\\|retract"), vec!["rule add", "rule retract"]);
        assert_eq!(expand_cli("remember <text>"), vec!["remember"]);
        assert_eq!(expand_cli("forget <ref>..."), vec!["forget"]);
        assert_eq!(expand_cli("rule retract --key"), vec!["rule retract"]);
        assert_eq!(
            expand_cli("note get\\|set\\|append\\|commit\\|clear"),
            vec!["note get", "note set", "note append", "note commit", "note clear"]
        );
    }

    #[test]
    fn extracts_blocks() {
        let doc = "x\n## 14. Full IDL\n### 14.1 a.proto\n\n```proto\nsyntax = \"proto3\";\n```\n## 15. End\n";
        let blocks = extract(doc).unwrap();
        assert_eq!(blocks, vec![("a.proto".to_string(), "syntax = \"proto3\";\n".to_string())]);
    }
}
