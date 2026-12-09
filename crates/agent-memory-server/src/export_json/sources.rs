//! C4a: a memory record's source anchor in the JSON export, written only when set so exports
//! without sources are unchanged.

use serde_json::Value;

use agent_memory_core::model::export::AnchorRec;
use agent_memory_core::model::source::SourceKind;

use super::{id, os, put, In, Obj, R};

pub(super) fn put_anchor(o: &mut Obj, a: &Option<AnchorRec>) {
    let Some(a) = a else { return };
    let mut s = Obj::new();
    put(&mut s, "id", id(&a.id));
    put(&mut s, "node", id(&a.node));
    put(&mut s, "uri", a.uri.as_str());
    put(&mut s, "kind", a.kind.word());
    put(&mut s, "version", os(&a.version));
    put(&mut s, "anchor", a.anchor.as_str());
    put(&mut s, "hash", os(&a.hash));
    put(o, "source", Value::Object(s));
}

pub(super) fn anchor(o: &In) -> R<Option<AnchorRec>> {
    let s = match o.0.get("source") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Object(s)) => In(s),
        Some(_) => return Err("\"source\" is not an object".into()),
    };
    let kind = s.str("kind")?;
    Ok(Some(AnchorRec {
        id: s.uuid("id")?,
        node: s.uuid("node")?,
        uri: s.str("uri")?,
        kind: SourceKind::from_word(&kind).ok_or_else(|| format!("unknown source kind {kind:?}"))?,
        version: s.opt_str("version")?,
        anchor: s.str("anchor")?,
        hash: s.opt_str("hash")?,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_memory_core::ports::Uuid;

    #[test]
    fn anchors_round_trip_and_are_absent_when_unset() {
        let a = AnchorRec {
            id: Uuid::parse("01890a5d-ac96-774b-bcce-b302099a8057").unwrap(),
            node: Uuid::parse("01890a5d-ac96-774b-bcce-b302099a8058").unwrap(),
            uri: "https://wiki.example/handbook.md".into(),
            kind: SourceKind::Web,
            version: Some("v3".into()),
            anchor: "#deploy".into(),
            hash: None,
        };
        let mut o = Obj::new();
        put_anchor(&mut o, &Some(a.clone()));
        assert_eq!(anchor(&In(&o)).unwrap(), Some(a));
        let mut empty = Obj::new();
        put_anchor(&mut empty, &None);
        assert!(empty.is_empty());
        assert_eq!(anchor(&In(&empty)).unwrap(), None);
    }
}
