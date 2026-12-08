//! The wire forms of the identity layer.

use agent_memory_proto::v1 as wire;

use crate::model::identity::*;
use crate::storage::*;

/// A core memory as the API returns it: cross-references as refs, its statement as `text`.
pub fn core_to_wire(txn: &dyn ReadTxn, c: &CoreMemory) -> Result<wire::CoreMemory, StoreError> {
    let memory = txn.memories(&[c.memory])?.into_iter().next();
    let counterpart = match c.counterpart {
        Some(n) => txn.nodes(&[n])?.into_iter().next().map(|n| n.r#ref),
        None => None,
    };
    Ok(wire::CoreMemory {
        id: c.id.hyphenated(),
        r#ref: c.r#ref.clone(),
        memory: memory.as_ref().map(|m| m.r#ref.clone()).unwrap_or_default(),
        facet: c.facet.to_wire(),
        counterpart,
        status: c.status.to_wire(),
        strength: c.strength,
        text: memory.map(|m| m.text).unwrap_or_default(),
        last_change: c.last_change,
    })
}

/// A lineage row as the API returns it: the memory's ref and kind when it still exists.
pub fn lineage_to_wire(txn: &dyn ReadTxn, l: &LineageRow) -> Result<wire::LineageEntry, StoreError> {
    let memory = match txn.by_id(&l.memory_id)? {
        Some(rid) => txn.memories(&[rid])?.into_iter().next(),
        None => None,
    };
    let mut flags = Vec::new();
    match &memory {
        None => flags.push("purged".to_string()),
        Some(m) if m.status == crate::model::enums::Status::Retired => flags.push("retracted".to_string()),
        _ => {}
    }
    Ok(wire::LineageEntry {
        memory: l.memory_id.hyphenated(),
        r#ref: memory.as_ref().map(|m| m.r#ref.clone()).unwrap_or_default(),
        role: l.role.word().to_string(),
        weight: l.weight,
        raw: l.raw,
        trust: l.trust.to_wire(),
        kind: memory.as_ref().map(|m| m.kind().word().to_string()).unwrap_or_default(),
        trigger: l.trigger,
        flags,
    })
}
