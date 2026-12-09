//! `remember --source <uri>#<anchor> [--source-hash <h>] [--source-version <v>]` (ingestion §9.1):
//! the CLI shorthand for the `source` anchor message.

use crate::tables::{find_field, Field, Kind};

/// `--source-hash` and `--source-version` name the fields of a `source` anchor.
pub fn alias(fields: &'static [Field], flag: &str) -> String {
    match flag.strip_prefix("source-") {
        Some(rest @ ("hash" | "version")) if anchor(fields, "source").is_some() => format!("source.{rest}"),
        _ => flag.to_string(),
    }
}

/// The `source` field when it is a source anchor (a message with a `uri`), not a plain filter.
pub fn anchor(fields: &'static [Field], flag: &str) -> Option<&'static Field> {
    if flag != "source" {
        return None;
    }
    let f = find_field(fields, "source")?;
    match f.kind {
        Kind::Msg(sub) if find_field(sub, "uri").is_some() => Some(f),
        _ => None,
    }
}

pub fn field(anchor: &'static Field, name: &str) -> &'static Field {
    match anchor.kind {
        Kind::Msg(sub) => find_field(sub, name).expect("a source anchor has uri and anchor"),
        _ => unreachable!("source_anchor checked the kind"),
    }
}

#[cfg(test)]
mod tests {
    use crate::request::parse;
    use crate::tables::by_cli;
    use agent_memory_proto::v1;
    use prost::Message;

    #[test]
    fn source_takes_uri_and_anchor_in_one_value() {
        let op = by_cli("remember").unwrap();
        let args: Vec<String> = [
            "remember",
            "Billing deploys need a canary",
            "--source",
            "https://wiki.example/handbook.md#deploy",
            "--source-hash",
            "b3:9f",
        ]
        .iter()
        .map(|x| x.to_string())
        .collect();
        let p = parse(Some(op), 1, &args).unwrap();
        let i = v1::RememberInput::decode(p.input.as_slice()).unwrap();
        let s = i.source.unwrap();
        assert_eq!(
            (s.uri.as_str(), s.anchor.as_deref(), s.hash.as_deref()),
            ("https://wiki.example/handbook.md", Some("#deploy"), Some("b3:9f"))
        );
        let args: Vec<String> = ["remember", "The handbook covers deploys", "--source", "repo:acme/README.md"]
            .iter()
            .map(|x| x.to_string())
            .collect();
        let i = v1::RememberInput::decode(parse(Some(op), 1, &args).unwrap().input.as_slice()).unwrap();
        assert_eq!(i.source.unwrap().anchor.as_deref(), Some("#"), "no anchor: the whole document");
        // On list, --source stays a plain filter.
        let list = by_cli("list").unwrap();
        let args: Vec<String> = ["list", "--source", "Handbook"].iter().map(|x| x.to_string()).collect();
        let l = v1::ListInput::decode(parse(Some(list), 1, &args).unwrap().input.as_slice()).unwrap();
        assert_eq!(l.source.as_deref(), Some("Handbook"));
    }
}
