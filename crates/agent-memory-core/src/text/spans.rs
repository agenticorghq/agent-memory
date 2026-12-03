//! Mention spans (storage §3.5): where a node's name or alias occurs in a text, as byte offsets.
//! A name matches case-insensitively, with runs of whitespace, `-` and `_` between its words
//! equivalent (as in name keys), and only at word boundaries.

fn is_sep(c: char) -> bool {
    c.is_whitespace() || c == '-' || c == '_'
}

fn words(name: &str) -> Vec<Vec<char>> {
    name.split(is_sep)
        .filter(|w| !w.is_empty())
        .map(|w| w.chars().flat_map(char::to_lowercase).collect())
        .collect()
}

/// Tries to match `pattern` at byte `start`; returns the end byte of the match.
fn match_at(chars: &[(usize, char)], i: usize, pattern: &[Vec<char>]) -> Option<usize> {
    let mut j = i;
    for (w, word) in pattern.iter().enumerate() {
        if w > 0 {
            let before = j;
            while j < chars.len() && is_sep(chars[j].1) {
                j += 1;
            }
            if j == before {
                return None;
            }
        }
        for want in word {
            let (_, c) = *chars.get(j)?;
            let mut lower = c.to_lowercase();
            if lower.next() != Some(*want) || lower.next().is_some() {
                return None;
            }
            j += 1;
        }
    }
    Some(j)
}

/// Every non-overlapping occurrence of any of `names` in `text`: `(start, len)` in bytes, ordered.
pub fn find_spans(text: &str, names: &[&str]) -> Vec<(u32, u32)> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let patterns: Vec<Vec<Vec<char>>> = names.iter().map(|n| words(n)).filter(|p| !p.is_empty()).collect();
    let byte_at = |j: usize| chars.get(j).map_or(text.len(), |c| c.0);
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let boundary = i == 0 || !chars[i - 1].1.is_alphanumeric();
        let mut best: Option<usize> = None;
        if boundary {
            for p in &patterns {
                if let Some(end) = match_at(&chars, i, p) {
                    let ends_word = chars.get(end).is_none_or(|c| !c.1.is_alphanumeric());
                    if ends_word && best.is_none_or(|b| end > b) {
                        best = Some(end);
                    }
                }
            }
        }
        match best {
            Some(end) => {
                let (s, e) = (chars[i].0, byte_at(end));
                out.push((s as u32, (e - s) as u32));
                i = end;
            }
            None => i += 1,
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans() {
        let t = "Auth_Service talks to auth service; AUTH-SERVICE2 is not it. Auth Service.";
        let s = find_spans(t, &["Auth_Service"]);
        let got: Vec<&str> = s.iter().map(|(a, l)| &t[*a as usize..(*a + *l) as usize]).collect();
        assert_eq!(got, vec!["Auth_Service", "auth service", "Auth Service"]);
        assert_eq!(find_spans("Ana Ruiz and Ana", &["Ana Ruiz", "Ana"]), vec![(0, 8), (13, 3)]);
        assert!(find_spans("Ünïcode Ünïcode", &["ünïcode"]).len() == 2);
        assert!(find_spans("text", &[""]).is_empty());
    }
}
