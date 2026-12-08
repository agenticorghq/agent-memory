//! The prefilter of the residual pass of forgetting a person: a case-insensitive substring test
//! in which runs of whitespace, `-` and `_` are one separator, as in mention spans (storage §3.5),
//! so a stored text is a candidate whenever `find_spans` could match a form in it.

/// Lower case, with every run of whitespace, `-` and `_` folded to one space.
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut sep = false;
    for c in s.chars() {
        if c.is_whitespace() || c == '-' || c == '_' {
            sep = true;
            continue;
        }
        if sep && !out.is_empty() {
            out.push(' ');
        }
        sep = false;
        out.extend(c.to_lowercase());
    }
    out
}

/// Whether `text` holds any of the folded `forms` (each already passed through [`fold`]).
pub fn contains_any(text: &str, forms: &[String]) -> bool {
    let t = fold(text);
    forms.iter().any(|f| !f.is_empty() && t.contains(f.as_str()))
}
