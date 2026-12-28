//! The memory model: records, enumerations (storage ints ↔ wire words), refs, and the wire form
//! of stored objects.

pub mod activation;
pub mod enums;
pub mod episode;
pub mod export;
pub mod export_p1b;
pub mod feedback;
pub mod forget;
pub mod graph;
pub mod identity;
pub mod jobs;
pub mod lexical;
pub mod memory;
pub mod notes;
pub mod predicates;
pub mod query;
pub mod registry;
pub mod source;
pub mod thread;
pub mod utility;
pub mod vectors;

use agent_memory_proto::time::ms_timestamp;
use agent_memory_proto::v1 as wire;

use crate::ports::Uuid;
use crate::storage::{Memory, Node, ReadTxn, StoreError};

/// What a short ref names (architecture §2 "Ref").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefKind {
    Memory,
    Node,
    Source,
    Episode,
    Core,
    Watchpoint,
}

/// `m-` + the last 10 hex digits of the UUIDv7.
pub fn short_ref(kind: RefKind, id: &Uuid) -> String {
    let p = match kind {
        RefKind::Memory => "m",
        RefKind::Node => "n",
        RefKind::Source => "s",
        RefKind::Episode => "e",
        RefKind::Core => "c",
        RefKind::Watchpoint => "w",
    };
    format!("{p}-{}", id.tail10())
}

/// A parsed reference from an input: a short ref of some kind, or a full id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefInput {
    Short(RefKind, String),
    Id(Uuid),
}

/// Inputs accept a ref or an id wherever they take one (interfaces §3.3 rule 7).
pub fn parse_ref(s: &str) -> Option<RefInput> {
    if let Some(id) = Uuid::parse(s) {
        return Some(RefInput::Id(id));
    }
    let (p, tail) = s.split_once('-')?;
    let kind = match p {
        "m" => RefKind::Memory,
        "n" => RefKind::Node,
        "s" => RefKind::Source,
        "e" => RefKind::Episode,
        "c" => RefKind::Core,
        "w" => RefKind::Watchpoint,
        _ => return None,
    };
    let ok = tail.len() == 10 && tail.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    ok.then(|| RefInput::Short(kind, s.to_string()))
}

/// The AMP-JSON word of a wire `Emotion` number ("" for none).
pub fn emotion_word(n: i32) -> &'static str {
    match wire::Emotion::try_from(n) {
        Ok(wire::Emotion::Neutral) => "neutral",
        Ok(wire::Emotion::Joy) => "joy",
        Ok(wire::Emotion::Sadness) => "sadness",
        Ok(wire::Emotion::Fear) => "fear",
        Ok(wire::Emotion::Anger) => "anger",
        Ok(wire::Emotion::Disgust) => "disgust",
        Ok(wire::Emotion::Surprise) => "surprise",
        _ => "",
    }
}

/// The wire form of a node.
pub fn node_to_wire(n: &Node) -> wire::Node {
    wire::Node {
        id: n.id.hyphenated(),
        r#ref: n.r#ref.clone(),
        name: n.name.clone(),
        kind: n.kind.clone(),
        aliases: n.aliases.clone(),
        identities: n.identities.clone(),
        is_self: n.is_self,
        summary: n.summary.clone(),
    }
}

/// The wire form of a memory: cross-references as refs (rule 7); `detail` when asked for.
pub fn memory_to_wire(m: &Memory, txn: &dyn ReadTxn, detail: Option<String>) -> Result<wire::Memory, StoreError> {
    let supersedes = match m.supersedes {
        Some(rid) => txn.memories(&[rid])?.first().map(|o| o.r#ref.clone()),
        None => None,
    };
    let mentions = txn.mentions_in(&[m.rid])?;
    let nodes = txn.nodes(&mentions.iter().map(|x| x.node).collect::<Vec<_>>())?;
    let mentions = mentions
        .iter()
        .filter_map(|x| {
            nodes.iter().find(|n| n.rid == x.node).map(|n| wire::Mention {
                node: n.r#ref.clone(),
                role: x.role,
                name: (!n.name.is_empty()).then(|| n.name.clone()),
            })
        })
        .collect();
    let (authority, stored) = (m.authority, m.stored_kind);
    Ok(wire::Memory {
        id: m.id.hyphenated(),
        r#ref: m.r#ref.clone(),
        kind: m.kind().to_wire(),
        class: enums::class_of(authority, stored) as i32,
        authority: authority.to_wire(),
        trust: m.trust.to_wire(),
        status: m.status.to_wire(),
        retired_reason: m.retired_reason.map(|r| r.to_wire()),
        stage: m.stage.to_wire(),
        tier: m.tier.to_wire(),
        sensitivity: m.sensitivity.to_wire(),
        text: m.text.clone(),
        detail,
        triple: m.triple.as_ref().map(|t| wire::Triple {
            subject: t.subject.clone(),
            predicate: t.predicate.clone(),
            object: t.object.clone(),
        }),
        confidence: m.confidence,
        valid_from: Some(ms_timestamp(m.valid_from)),
        valid_to: m.valid_to.map(ms_timestamp),
        recorded_at: Some(ms_timestamp(m.recorded_at)),
        retired_at: m.retired_at.map(ms_timestamp),
        appraisal: Some(wire::Appraisal {
            salience: m.appraisal.salience,
            valence: m.appraisal.valence,
            surprise: m.appraisal.surprise,
            emotion: m.appraisal.emotion,
            emotion2: m.appraisal.emotion2,
            signals: vec![],
        }),
        activation: 0.0,
        source: m.source.as_ref().map(|s| wire::SourceAnchor {
            uri: s.uri.clone(),
            anchor: Some(s.anchor.clone()),
            hash: s.hash.clone(),
            version: None,
        }),
        stale: m.stale,
        supersedes,
        session: m.session.clone(),
        evidence: vec![],
        trajectory: m.trajectory.clone(),
        mentions,
        tags: m.tags.clone(),
        stack: m.stack.clone(),
        epoch: m.epoch,
        created_by: m.created_by.clone(),
        rule_key: m.rule_key.clone(),
        polarity: m.polarity.map(|p| p.to_wire()),
        rule_scope: m.rule_scope.map(|s| s.to_wire()),
        score: None,
        feedback: None,
    })
}

/// A rule's target and `applies_to` names, from its mention edges (target: `object`,
/// `applies_to`: `subject`; storage §3.1, round 13), written by `rule add` in its transaction.
pub fn rule_ends(txn: &dyn ReadTxn, m: &Memory) -> Result<(String, Option<String>), StoreError> {
    let mentions = txn.mentions_in(&[m.rid])?;
    let nodes = txn.nodes(&mentions.iter().map(|x| x.node).collect::<Vec<_>>())?;
    let name = |role: wire::MentionRole| {
        mentions
            .iter()
            .find(|x| x.role == role as i32)
            .and_then(|x| nodes.iter().find(|n| n.rid == x.node))
            .map(|n| n.name.clone())
    };
    Ok((
        name(wire::MentionRole::Object).unwrap_or_default(),
        name(wire::MentionRole::Subject),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refs_and_ids() {
        let id = Uuid::parse("0193b2d4-11aa-7000-8000-5d1e0f2a3b4c").unwrap();
        assert_eq!(short_ref(RefKind::Memory, &id), "m-1e0f2a3b4c");
        assert_eq!(
            parse_ref("m-1e0f2a3b4c"),
            Some(RefInput::Short(RefKind::Memory, "m-1e0f2a3b4c".into()))
        );
        assert_eq!(parse_ref("0193b2d4-11aa-7000-8000-5d1e0f2a3b4c"), Some(RefInput::Id(id)));
        assert_eq!(parse_ref("m-XYZ"), None);
        assert_eq!(parse_ref("Billing_Service"), None);
    }
}
