//! An ordered JSON value: AMP-JSON prints every field in declaration order, which a map-backed
//! `serde_json::Value` would not keep.

/// A JSON value whose objects keep their key order.
#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    /// A JSON number in its printed form.
    Number(String),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    /// One line, no spaces: the wire form (`rendered`, HTTP bodies).
    pub fn to_compact(&self) -> String {
        let mut s = String::new();
        self.write(&mut s, None, 0);
        s
    }

    /// Two-space indentation, for goldens and people.
    pub fn to_pretty(&self) -> String {
        let mut s = String::new();
        self.write(&mut s, Some(2), 0);
        s.push('\n');
        s
    }

    /// An unordered `serde_json::Value` (for matching).
    pub fn to_value(&self) -> serde_json::Value {
        serde_json::from_str(&self.to_compact()).expect("printed JSON parses")
    }

    /// The value of `key` in an object.
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(fields) => fields.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    fn write(&self, s: &mut String, indent: Option<usize>, depth: usize) {
        match self {
            Json::Null => s.push_str("null"),
            Json::Bool(b) => s.push_str(if *b { "true" } else { "false" }),
            Json::Number(n) => s.push_str(n),
            Json::String(v) => s.push_str(&quote(v)),
            Json::Array(items) => {
                if items.is_empty() {
                    s.push_str("[]");
                    return;
                }
                s.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        s.push(',');
                    }
                    newline(s, indent, depth + 1);
                    item.write(s, indent, depth + 1);
                }
                newline(s, indent, depth);
                s.push(']');
            }
            Json::Object(fields) => {
                if fields.is_empty() {
                    s.push_str("{}");
                    return;
                }
                s.push('{');
                for (i, (k, v)) in fields.iter().enumerate() {
                    if i > 0 {
                        s.push(',');
                    }
                    newline(s, indent, depth + 1);
                    s.push_str(&quote(k));
                    s.push(':');
                    if indent.is_some() {
                        s.push(' ');
                    }
                    v.write(s, indent, depth + 1);
                }
                newline(s, indent, depth);
                s.push('}');
            }
        }
    }
}

fn newline(s: &mut String, indent: Option<usize>, depth: usize) {
    if let Some(n) = indent {
        s.push('\n');
        for _ in 0..n * depth {
            s.push(' ');
        }
    }
}

fn quote(v: &str) -> String {
    serde_json::to_string(v).expect("strings serialize")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prints_in_order() {
        let j = Json::Object(vec![
            ("z".into(), Json::Number("1".into())),
            ("a".into(), Json::Array(vec![])),
            ("m".into(), Json::String("a\"b\n".into())),
        ]);
        assert_eq!(j.to_compact(), r#"{"z":1,"a":[],"m":"a\"b\n"}"#);
        assert_eq!(j.to_pretty(), "{\n  \"z\": 1,\n  \"a\": [],\n  \"m\": \"a\\\"b\\n\"\n}\n");
    }
}
