//! The few JSON shapes the store writes (storage §7.4: `about`, `entity_kinds`, `affected`,
//! `data`, `tags`): arrays of strings and objects of strings, with a strict reader for what it
//! wrote. No serde in the store's closure.

fn escape(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// `["a","b"]`.
pub fn array(items: &[String]) -> String {
    let mut out = String::from("[");
    for (i, s) in items.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        escape(s, &mut out);
    }
    out.push(']');
    out
}

/// `{"k":"v"}`, in the given order.
pub fn object(pairs: &[(String, String)]) -> String {
    let mut out = String::from("{");
    for (i, (k, v)) in pairs.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        escape(k, &mut out);
        out.push(':');
        escape(v, &mut out);
    }
    out.push('}');
    out
}

struct Reader<'a> {
    s: &'a [u8],
    i: usize,
}

impl Reader<'_> {
    fn ws(&mut self) {
        while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }

    fn eat(&mut self, c: u8) -> Option<()> {
        self.ws();
        (self.s.get(self.i) == Some(&c)).then(|| self.i += 1)
    }

    fn string(&mut self) -> Option<String> {
        self.eat(b'"')?;
        let mut out = Vec::new();
        loop {
            let c = *self.s.get(self.i)?;
            self.i += 1;
            match c {
                b'"' => return String::from_utf8(out).ok(),
                b'\\' => {
                    let e = *self.s.get(self.i)?;
                    self.i += 1;
                    match e {
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'u' => {
                            let hex = std::str::from_utf8(self.s.get(self.i..self.i + 4)?).ok()?;
                            self.i += 4;
                            let ch = char::from_u32(u32::from_str_radix(hex, 16).ok()?)?;
                            out.extend_from_slice(ch.to_string().as_bytes());
                        }
                        other => out.push(other),
                    }
                }
                c => out.push(c),
            }
        }
    }

    fn list<T>(&mut self, open: u8, close: u8, mut item: impl FnMut(&mut Self) -> Option<T>) -> Option<Vec<T>> {
        self.eat(open)?;
        let mut out = Vec::new();
        if self.eat(close).is_some() {
            return Some(out);
        }
        loop {
            out.push(item(self)?);
            if self.eat(close).is_some() {
                return Some(out);
            }
            self.eat(b',')?;
        }
    }
}

/// Reads what [`array`] wrote; `None` on anything else.
pub fn parse_array(s: &str) -> Option<Vec<String>> {
    Reader { s: s.as_bytes(), i: 0 }.list(b'[', b']', Reader::string)
}

/// Reads what [`object`] wrote, in order.
pub fn parse_object(s: &str) -> Option<Vec<(String, String)>> {
    Reader { s: s.as_bytes(), i: 0 }.list(b'{', b'}', |r| {
        let k = r.string()?;
        r.eat(b':')?;
        Some((k, r.string()?))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        let a = vec!["a\"b".to_string(), "é\n\u{1}".into(), String::new()];
        assert_eq!(parse_array(&array(&a)), Some(a));
        let o = vec![("Ana Ruiz".to_string(), "person".to_string()), ("k\\".into(), "v".into())];
        assert_eq!(parse_object(&object(&o)), Some(o));
        assert_eq!(parse_array("[]"), Some(vec![]));
        assert_eq!(parse_object("{}"), Some(vec![]));
        assert_eq!(parse_array("[1]"), None);
    }
}
