//! C4a: a memory record's source anchor in the JSON export, written only when set so exports
//! without sources are unchanged.

use serde_json::Value;

use agent_memory_core::model::export::{AnchorRec, ExportRecord, SourceRec};
use agent_memory_core::model::source::{SourceAuthority, SourceChunk, SourceKind};

use super::{id, os, put, t, In, Obj, R};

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

const AUTHORITY: [(SourceAuthority, &str); 3] = [
    (SourceAuthority::None, "none"),
    (SourceAuthority::System, "system"),
    (SourceAuthority::Admin, "admin"),
];
const POLICY: [&str; 3] = ["ignore", "propose", "adopt"];
const STATE: [&str; 3] = ["current", "changed", "gone"];

/// C4a2: a `source` record (the source and its manifest).
pub(super) fn put_source(o: &mut Obj, s: &SourceRec) {
    put(o, "id", id(&s.id));
    put(o, "node", id(&s.node));
    put(o, "uri", s.uri.as_str());
    put(o, "kind", s.kind.word());
    put(o, "version", os(&s.version));
    put(o, "content_hash", s.content_hash.as_str());
    put(
        o,
        "authority",
        AUTHORITY.iter().find(|x| x.0 == s.authority).map_or("none", |x| x.1),
    );
    put(o, "rule_policy", POLICY.get(s.rule_policy as usize).copied().unwrap_or("ignore"));
    put(o, "asserted_by", os(&s.asserted_by));
    put(o, "state", STATE.get(s.state as usize).copied().unwrap_or("current"));
    put(o, "reads", s.reads);
    put(o, "first_read_at", t(s.first_read_at));
    put(o, "last_read_at", t(s.last_read_at));
    let chunks: Vec<Value> = s
        .chunks
        .iter()
        .map(|c| serde_json::json!({"anchor": c.anchor, "hash": c.hash, "seen_version": c.seen_version, "state": c.state}))
        .collect();
    put(o, "chunks", Value::Array(chunks));
}

fn index(words: &[&str], w: &str, what: &str) -> R<u8> {
    words
        .iter()
        .position(|x| *x == w)
        .map(|i| i as u8)
        .ok_or_else(|| format!("unknown {what} {w:?}"))
}

pub(super) fn source(o: &In) -> R<ExportRecord> {
    let kind = o.str("kind")?;
    let auth = o.str("authority")?;
    let mut chunks = Vec::new();
    for v in o.arr("chunks")? {
        let Value::Object(c) = v else {
            return Err("a chunk is not an object".into());
        };
        let c = In(c);
        chunks.push(SourceChunk {
            anchor: c.str("anchor")?,
            hash: c.str("hash")?,
            seen_version: c.opt_str("seen_version")?,
            state: c.u64("state")?.min(2) as u8,
        });
    }
    Ok(ExportRecord::Source(Box::new(SourceRec {
        id: o.uuid("id")?,
        node: o.uuid("node")?,
        uri: o.str("uri")?,
        kind: SourceKind::from_word(&kind).ok_or_else(|| format!("unknown source kind {kind:?}"))?,
        version: o.opt_str("version")?,
        content_hash: o.str("content_hash")?,
        authority: AUTHORITY
            .iter()
            .find(|x| x.1 == auth)
            .map(|x| x.0)
            .ok_or_else(|| format!("unknown authority {auth:?}"))?,
        rule_policy: index(&POLICY, &o.str("rule_policy")?, "rule policy")?,
        asserted_by: o.opt_str("asserted_by")?,
        state: index(&STATE, &o.str("state")?, "source state")?,
        reads: o.u64("reads")? as u32,
        first_read_at: o.time("first_read_at")?,
        last_read_at: o.time("last_read_at")?,
        chunks,
    })))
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
