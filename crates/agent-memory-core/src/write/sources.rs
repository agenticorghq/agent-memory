//! C4a: the conscious reading path (ingestion §9.1). `remember --source <uri>#<anchor>` registers the
//! source (authority `none`) with its `document` or `file` node and anchors the memory to the chunk.

use agent_memory_proto::v1 as wire;

use crate::error::ApiError;
use crate::model::memory::{MemRid, Millis, NodeRid, SourceRid};
use crate::model::source::{self, MemSource, Source, SourceAuthority, SourceKind};
use crate::model::{short_ref, RefKind};
use crate::ports::Uuid;
use crate::storage::{MentionWrite, ReadTxn, WriteTxn};
use crate::write::entities::Asserter;

/// The longest chunk hash and version (storage §7.4).
const HASH_MAX: usize = 128;
const VERSION_MAX: usize = 128;

/// A checked anchor with the ids a new source and its node would take.
#[derive(Debug, Clone)]
pub struct Anchor {
    pub uri: String,
    pub anchor: String,
    pub hash: Option<String>,
    pub version: Option<String>,
    pub source_id: Uuid,
    pub node_id: Uuid,
}

fn short(field: &str, v: &str, max: usize) -> Result<(), ApiError> {
    if v.is_empty() || v.len() > max || v.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(ApiError::invalid(field, format!("1 to {max} bytes, no spaces")));
    }
    Ok(())
}

/// Checks a wire anchor; `field` names it in errors (`source`, `replacement.source`).
pub fn check(a: &wire::SourceAnchor, field: &str, source_id: Uuid, node_id: Uuid) -> Result<Anchor, ApiError> {
    let uri = a.uri.trim();
    if !source::valid_uri(uri) {
        return Err(ApiError::invalid(
            format!("{field}.uri"),
            "a URI of 1 to 1,024 bytes without spaces",
        ));
    }
    let anchor = normalize_anchor(a.anchor.as_deref());
    let anchor = anchor.as_str();
    if !source::valid_anchor(anchor) {
        return Err(ApiError::invalid(format!("{field}.anchor"), "an anchor of 1 to 256 bytes"));
    }
    if let Some(h) = &a.hash {
        short(&format!("{field}.hash"), h, HASH_MAX)?;
    }
    if let Some(v) = &a.version {
        short(&format!("{field}.version"), v, VERSION_MAX)?;
    }
    Ok(Anchor {
        uri: uri.to_string(),
        anchor: anchor.to_string(),
        hash: a.hash.clone(),
        version: a.version.clone(),
        source_id,
        node_id,
    })
}

/// An anchor as stored: trimmed, `#` in front (`deploy` and `#deploy` are one anchor), `#` when
/// none is given (the whole document).
pub fn normalize_anchor(a: Option<&str>) -> String {
    match a.map(str::trim).filter(|s| !s.is_empty()) {
        None => source::WHOLE.to_string(),
        Some(s) if s.starts_with('#') => s.to_string(),
        Some(s) => format!("#{s}"),
    }
}

/// The entity of a new source: a `document` or `file` node of its own, never one that merely
/// shares the name (a project `billing` is not the file `repo:acme/billing.rs`). A taken name gets
/// a disambiguator from the URI.
pub(crate) fn source_node(
    txn: &mut dyn WriteTxn,
    uri: &str,
    name: String,
    node_id: Uuid,
    kind: SourceKind,
    trust: crate::model::enums::Trust,
    now: Millis,
) -> Result<NodeRid, ApiError> {
    let key = crate::text::name_key(&name);
    let taken = !txn.nodes_by_key(std::slice::from_ref(&key))?.is_empty();
    let disambig = if taken {
        format!("src:{}", &blake3::hash(uri.as_bytes()).to_hex()[..12])
    } else {
        String::new()
    };
    let node = crate::model::memory::Node {
        rid: NodeRid(0),
        id: node_id,
        r#ref: short_ref(RefKind::Node, &node_id),
        name,
        name_key: key,
        disambig,
        kind: kind.node_kind().to_string(),
        is_self: false,
        aliases: vec![],
        identities: vec![],
        summary: None,
        trust,
        created_at: now,
        updated_at: now,
    };
    Ok(txn.put_nodes(std::slice::from_ref(&node))?[0])
}

/// Finds or registers the source of `a` and counts the read; returns the memory's anchor and the
/// source's node. A source registered here has authority `none` and rule policy `ignore`.
pub fn register(txn: &mut dyn WriteTxn, a: &Anchor, by: Asserter<'_>, now: Millis) -> Result<(MemSource, NodeRid), ApiError> {
    let found = txn.source_by_uri(&a.uri)?;
    let mut s = match found {
        Some(s) => s,
        None => {
            let kind = SourceKind::of_uri(&a.uri);
            let node = source_node(txn, &a.uri, source::node_name(&a.uri), a.node_id, kind, by.trust, now)?;
            Source {
                rid: SourceRid(0),
                id: a.source_id,
                r#ref: short_ref(RefKind::Source, &a.source_id),
                node,
                uri: a.uri.clone(),
                kind,
                version: None,
                content_hash: String::new(),
                authority: SourceAuthority::None,
                rule_policy: 0,
                asserted_by: None,
                state: 0,
                reads: 0,
                first_read_at: now,
                last_read_at: now,
            }
        }
    };
    if a.version.is_some() {
        s.version = a.version.clone();
    }
    s.reads = s.reads.saturating_add(1);
    s.last_read_at = now;
    let rid = txn.put_source(&s)?;
    Ok((
        MemSource {
            source: rid,
            uri: s.uri,
            anchor: a.anchor.clone(),
            hash: a.hash.clone(),
        },
        s.node,
    ))
}

/// The `source` mention that ties a memory to its document's node.
pub fn mention(node: NodeRid, memory: MemRid, now: Millis) -> MentionWrite {
    MentionWrite {
        node,
        memory,
        role: wire::MentionRole::Source as i32,
        at: now,
    }
}

/// The source a `--source` filter names: a ref (`s-…`), a URI, or its node's name.
pub fn resolve(txn: &dyn ReadTxn, r: &str, field: &str) -> Result<Source, ApiError> {
    let r = r.trim();
    if let Some(s) = txn.source_by_uri(r)? {
        return Ok(s);
    }
    let mut found = match crate::model::parse_ref(r) {
        Some(crate::model::RefInput::Short(RefKind::Source, s)) => txn.source_by_ref(&s)?,
        _ => vec![],
    };
    if found.is_empty() {
        // By the name of the source's node (`Engineering_Handbook`).
        let key = crate::text::name_key(r);
        let nodes = txn.nodes_by_key(std::slice::from_ref(&key))?;
        for n in nodes
            .iter()
            .filter(|n| n.name_key == key && (n.kind == "document" || n.kind == "file"))
        {
            found.extend(txn.sources_of_node(n.rid)?);
        }
    }
    match found.len() {
        0 => Err(ApiError::not_found("no source with this URI, ref or name").field(field)),
        1 => Ok(found.remove(0)),
        n => Err(ApiError::new(wire::ErrorCode::Ambiguous, format!("{n} sources match")).field(field)),
    }
}

/// Import (C4a): the anchor of an imported memory; a source the store lacks is recreated from the
/// record (authority `none`, as a conscious read registers it).
pub fn import_anchor(
    txn: &mut dyn WriteTxn,
    a: &crate::model::export::AnchorRec,
    at: Millis,
    what: &str,
) -> Result<MemSource, crate::storage::StoreError> {
    let bad_opt = |v: &Option<String>| {
        v.as_ref()
            .is_some_and(|h| h.is_empty() || h.len() > HASH_MAX || h.chars().any(|c| c.is_whitespace() || c.is_control()))
    };
    if !source::valid_uri(&a.uri) || !source::valid_anchor(&a.anchor) || bad_opt(&a.hash) || bad_opt(&a.version) {
        return Err(crate::storage::StoreError::new(
            crate::storage::StoreErrorKind::Integrity,
            format!("{what} has an invalid source anchor"),
        ));
    }
    let s = match txn.source_by_uri(&a.uri)? {
        Some(s) => s,
        None => {
            let node = crate::write::import::node_rid(&*txn, &a.node, what)?;
            let s = Source {
                rid: SourceRid(0),
                id: a.id,
                r#ref: short_ref(RefKind::Source, &a.id),
                node,
                uri: a.uri.clone(),
                kind: a.kind,
                version: a.version.clone(),
                content_hash: String::new(),
                authority: SourceAuthority::None,
                rule_policy: 0,
                asserted_by: None,
                state: 0,
                reads: 1,
                first_read_at: at,
                last_read_at: at,
            };
            let rid = txn.put_source(&s)?;
            Source { rid, ..s }
        }
    };
    Ok(MemSource {
        source: s.rid,
        uri: s.uri,
        anchor: a.anchor.clone(),
        hash: a.hash.clone(),
    })
}

/// Import (C4a2): a source record. One the store holds (by URI) is kept unless the policy
/// overwrites; its manifest is written either way only when the record is applied.
pub fn import_source(
    txn: &mut dyn WriteTxn,
    r: &crate::model::export::SourceRec,
    policy: crate::storage::ConflictPolicy,
) -> Result<crate::storage::ImportEffect, crate::storage::StoreError> {
    use crate::storage::{ImportEffect, StoreError, StoreErrorKind};
    let what = format!("source {}", r.id.hyphenated());
    let bad = r.chunks.iter().any(|c| !source::valid_anchor(&c.anchor) || c.hash.is_empty());
    if !source::valid_uri(&r.uri) || bad || r.chunks.iter().filter(|c| c.state != 2).count() > crate::write::source_read::CHUNKS_MAX {
        return Err(StoreError::new(StoreErrorKind::Integrity, format!("{what} is not a valid source")));
    }
    let effect = match txn.source_by_uri(&r.uri)? {
        Some(_) => crate::write::import::existing(policy, "source", &r.id.hyphenated())?,
        None => ImportEffect::Applied,
    };
    if effect == ImportEffect::Skipped {
        return Ok(effect);
    }
    let node = crate::write::import::node_rid(&*txn, &r.node, &what)?;
    let s = Source {
        rid: SourceRid(0),
        id: r.id,
        r#ref: short_ref(RefKind::Source, &r.id),
        node,
        uri: r.uri.clone(),
        kind: r.kind,
        version: r.version.clone(),
        content_hash: r.content_hash.clone(),
        authority: r.authority,
        rule_policy: r.rule_policy,
        asserted_by: r.asserted_by.clone(),
        state: r.state,
        reads: r.reads,
        first_read_at: r.first_read_at,
        last_read_at: r.last_read_at,
    };
    let rid = txn.put_source(&s)?;
    txn.put_source_chunks(rid, &r.chunks)?;
    Ok(effect)
}
