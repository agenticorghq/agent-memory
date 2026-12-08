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
use crate::ports::Uuid;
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

/// In the lane: the node of the author, created when `may_create` and nothing holds the identity.
pub fn ensure(txn: &mut dyn WriteTxn, a: &AuthorRef, may_create: bool, by: Asserter<'_>, now: Millis) -> Result<Option<NodeRid>, ApiError> {
    match &a.identity {
        Some(i) => {
            if let Some(n) = txn.node_by_identity(i)? {
                return Ok(Some(n.rid));
            }
            if !may_create {
                return Ok(None);
            }
            let node = create(txn, a.new_id, Some(&a.name), Some(a.kind), &[], Some(i), by, now)?;
            if node.id == a.new_id {
                txn.append_events(&[NewEvent {
                    at: now,
                    kind: agent_memory_proto::v1::EventKind::EntityCreated as i32,
                    subject: format!("n:{}", node.id.hyphenated()),
                    session: None,
                    data: vec![("via".into(), "capture".into())],
                }])?;
            } else {
                // An existing node of that name adopted the identity.
                super::entities::updated_event(txn, None, &node, "capture", now)?;
            }
            Ok(Some(node.rid))
        }
        None => {
            let key = name_key(&a.name);
            let mut same: Vec<Node> = txn
                .nodes_by_key(std::slice::from_ref(&key))?
                .into_iter()
                .filter(|n| n.name_key == key && n.kind == a.kind && !n.is_self)
                .collect();
            Ok(if same.len() == 1 { Some(same.remove(0).rid) } else { None })
        }
    }
}
