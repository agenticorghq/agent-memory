//! The authors of captured content (round 22): who said a message of a captured episode, who gave
//! a feedback. An author with an external identity (`<namespace>:<id>`) resolves to the node that
//! holds it; when no node does and the connection is an admin's (a host that verifies its
//! authors), a person or agent node is created and linked through B5's `put_identities`, the
//! registry's `identity_index` written first (it may over-approximate, never miss: forgetting a
//! person fans out by it). An agent connection, a harness hook, never creates nodes or
//! identities: its authors resolve only to nodes that already exist. An author without an identity
//! resolves only to the one node of that exact name and kind.

use agent_memory_proto::v1::Author;

use super::entities::{create, Asserter};
use crate::dispatch::{check_len, Ctx};
use crate::error::ApiError;
use crate::model::enums::Trust;
use crate::ports::Uuid;
use crate::redact::redact;
use crate::sanitize::for_render;
use crate::storage::*;
use crate::text::{is_identity, name_key};

/// A validated author, with the id a node created for it would take (minted outside the lane).
#[derive(Debug, Clone)]
pub struct AuthorRef {
    pub name: String,
    pub identity: Option<String>,
    pub kind: &'static str,
    pub new_id: Uuid,
}

impl AuthorRef {
    /// Validates `a` (`field` names it in errors). An author names itself by name or identity.
    pub fn new(ctx: &Ctx, a: &Author, field: &str) -> Result<AuthorRef, ApiError> {
        let identity = a.identity.as_deref().map(str::trim).filter(|i| !i.is_empty());
        if let Some(i) = identity {
            if !is_identity(i) || i.len() > 161 {
                return Err(ApiError::invalid(
                    format!("{field}.identity"),
                    "an identity is <namespace>:<id> (namespace: lower case letters, digits, _ and -; id without spaces)",
                ));
            }
        }
        let kind = match a.kind.as_str() {
            "" | "person" => "person",
            "agent" => "agent",
            _ => return Err(ApiError::invalid(format!("{field}.kind"), "person or agent")),
        };
        let name = a.name.trim();
        let name = if name.is_empty() {
            identity.and_then(|i| i.split_once(':').map(|x| x.1)).unwrap_or_default()
        } else {
            name
        };
        check_len(&format!("{field}.name"), name, 1, 128)?;
        Ok(AuthorRef {
            name: name.to_string(),
            identity: identity.map(str::to_string),
            kind,
            new_id: ctx.engine.ids.uuid_v7(ctx.now),
        })
    }
}

/// Before the lane: the registry learns the identities an admin connection may create.
pub fn announce(ctx: &Ctx, authors: &[&AuthorRef]) -> Result<(), ApiError> {
    if !ctx.is_admin() || ctx.meta.dry_run {
        return Ok(());
    }
    let identities: Vec<String> = authors.iter().filter_map(|a| a.identity.clone()).collect();
    if identities.is_empty() {
        return Ok(());
    }
    let agent = ctx.agent()?.clone();
    ctx.engine.stores.backend().registry().apply(RegistryChange::Identities {
        agent,
        identities,
        known: true,
    })?;
    Ok(())
}

/// The node of the author, if the memory has one.
pub fn known(txn: &dyn ReadTxn, a: &AuthorRef) -> Result<Option<NodeRid>, ApiError> {
    if let Some(i) = &a.identity {
        return Ok(txn.node_by_identity(i)?.map(|n| n.rid));
    }
    let key = name_key(&a.name);
    let mut same = txn.nodes_by_key(std::slice::from_ref(&key))?;
    same.retain(|n| n.name_key == key && n.kind == a.kind && !n.is_self);
    Ok(if same.len() == 1 { Some(same.remove(0).rid) } else { None })
}

/// In the lane: the node of the author, created when `may_create` and nothing holds the identity.
pub fn ensure(txn: &mut dyn WriteTxn, a: &AuthorRef, may_create: bool, by: Asserter<'_>, now: Millis) -> Result<Option<NodeRid>, ApiError> {
    let known = known(txn, a)?;
    match &a.identity {
        Some(i) if known.is_none() && may_create => {
            let node = create(txn, a.new_id, Some(&a.name), Some(a.kind), &[], Some(i), by, now)?;
            if node.id == a.new_id {
                created_event(txn, &node, now)?;
            } else {
                // An existing node of that name adopted the identity.
                super::entities::updated_event(txn, None, &node, "capture", now)?;
            }
            Ok(Some(node.rid))
        }
        _ => Ok(known),
    }
}

/// The most characters a store takes in the name of a node.
const MAX_NAME: usize = 128;

/// What hosts write where a name belongs when they know none.
const NO_NAMES: [&str; 9] = [
    "user",
    "human",
    "person",
    "assistant",
    "agent",
    "system",
    "me",
    "unknown",
    "anonymous",
];

/// What a host calls somebody, if it names a person. Not a word such as "user", an identity, or a name that would be
/// stored with a part blacked out (an address, a phone number): several people would share it.
pub fn person_name(name: &str) -> Option<String> {
    let clean = for_render(name);
    let key = name_key(&clean);
    let usable = (2..=MAX_NAME).contains(&key.chars().count())
        && clean.chars().count() <= MAX_NAME
        && !NO_NAMES.contains(&key.as_str())
        && !is_identity(&clean)
        && redact(&clean).text == clean;
    usable.then_some(clean)
}

/// The name that came with a message of somebody the memory may not know.
pub fn told_name(m: &EpisodeMessage) -> Option<String> {
    m.name.as_deref().filter(|_| m.role == "user").and_then(person_name)
}

/// The person who goes by `name`, created if the memory has nobody and nothing of that name. `None` when the name
/// belongs to several, to something that is no person, or to somebody with an identity: capture would
/// have known them by their name, so this may be another person.
pub fn by_name(txn: &mut dyn WriteTxn, name: &str, new_id: Uuid, now: Millis) -> Result<Option<Node>, ApiError> {
    let Some(name) = person_name(name) else {
        return Ok(None);
    };
    let key = name_key(&name);
    let mut same = txn.nodes_by_key(std::slice::from_ref(&key))?;
    if same.len() > 1 {
        return Ok(None);
    }
    let Some(mut node) = same.pop() else {
        let by = Asserter {
            by: crate::pipeline::distill::ACTOR,
            trust: Trust::Agent,
        };
        let node = create(txn, new_id, Some(&name), Some("person"), &[], None, by, now)?;
        created_event(txn, &node, now)?;
        return Ok(Some(node));
    };
    match node.kind.as_str() {
        _ if node.is_self || !node.identities.is_empty() => return Ok(None),
        "person" | "agent" => {}
        // Until now it was only a name in some memory.
        "concept" => {
            txn.set_node_kind(node.rid, "person", now)?;
            node.kind = "person".into();
        }
        _ => return Ok(None),
    }
    Ok(Some(node))
}

fn created_event(txn: &mut dyn WriteTxn, node: &Node, now: Millis) -> Result<(), ApiError> {
    txn.append_events(&[NewEvent {
        at: now,
        kind: agent_memory_proto::v1::EventKind::EntityCreated as i32,
        subject: format!("n:{}", node.id.hyphenated()),
        session: None,
        data: vec![("via".into(), "capture".into())],
    }])?;
    Ok(())
}
