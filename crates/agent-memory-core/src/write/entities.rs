//! `entity link` (interfaces §8.16, ingestion §11, P1b B5): creates or updates a person, agent or
//! other node with an external identity in one agent's store, so captured authors and `about`
//! identities resolve. Admin only. Identities are unique per store; two people with one name are
//! two nodes told apart by their identities (`disambig` is a hash of the first identity).
//!
//! The registry's `identity_index` is written before the store (it may over-approximate, never
//! miss a store that knows the identity: the fan-out of forgetting a person relies on it).

use agent_memory_proto::v1::{EntityLinkInput, EntityLinkOutput, EventKind, ResolvedBy};

use super::intake::valid_kind;
use crate::dispatch::idempotency::{self, Done};
use crate::dispatch::{check_len, decode_input, Ctx, Output};
use crate::error::ApiError;
use crate::model::enums::Trust;
use crate::model::{node_to_wire, parse_ref, short_ref, RefInput, RefKind};
use crate::ports::Uuid;
use crate::read::entities::{ambiguous, resolve, Resolved};
use crate::read::privacy::Privacy;
use crate::runtime::lanes::Priority;
use crate::sanitize::sanitize;
use crate::storage::*;
use crate::text::{is_identity, name_key};

/// The most aliases one call sets.
pub const MAX_ALIASES: usize = 16;

/// The `disambig` of a node created for an identity: 12 hex of its blake3.
pub fn disambig_of(identity: &str) -> String {
    blake3::hash(identity.as_bytes()).to_hex()[..12].to_string()
}

/// Who asserts an identity link, and at what trust (an admin's `entity link`: `admin`; a host's
/// capture: the connection's content trust).
#[derive(Debug, Clone, Copy)]
pub struct Asserter<'a> {
    pub by: &'a str,
    pub trust: Trust,
}

fn clean(s: &str) -> String {
    sanitize(s.trim())
}

/// A binding lives in its agent store and replaces any previous binding for this credential.
/// Hash the lookup key and its value in separate domains. UUID changes cannot inherit a binding.
fn binding_key(credential: &str) -> String {
    let hash = blake3::derive_key("agent-memory M3 user binding lookup", credential.as_bytes());
    format!("user_binding:{}", crate::ports::hex(&hash))
}

fn binding_value(credential: &str, id: &Uuid) -> String {
    let mut hash = blake3::Hasher::new_derive_key("agent-memory M3 credential-to-person binding");
    hash.update(&id.0);
    hash.update(credential.as_bytes());
    hash.finalize().to_hex().to_string()
}

pub(crate) fn matches_user_binding(txn: &dyn ReadTxn, credential: &str, id: &Uuid) -> Result<bool, StoreError> {
    Ok(txn.meta_value(&binding_key(credential))?.as_deref() == Some(&binding_value(credential, id)))
}

pub(crate) fn is_user_selector(selector: &str) -> bool {
    matches!(parse_ref(selector), Some(RefInput::Id(_) | RefInput::Short(RefKind::Node, _))) || is_identity(selector)
}

pub fn link(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: EntityLinkInput = decode_input(input)?;
    ctx.set_input(&input);
    if input.entity.is_none() && input.identity.is_none() {
        return Err(ApiError::invalid("entity", "give the entity, or the identity to link"));
    }
    if let Some(e) = &input.entity {
        check_len("entity", e.trim(), 1, 128)?;
    }
    let binding = input
        .bind_credential
        .as_deref()
        .map(|id| {
            // The server's bearer tokens start with amt_. The ID is the public dev_/tok_ identifier,
            // or the corresponding authenticated ID supplied by an embedding host.
            if id.is_empty()
                || id.len() > 128
                || id.starts_with("amt_")
                || !id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
            {
                return Err(ApiError::invalid("bind_credential", "give the authenticated credential ID"));
            }
            if input.entity.as_deref().is_some_and(|e| !is_user_selector(e.trim())) {
                return Err(ApiError::invalid(
                    "entity",
                    "a binding requires a node ref, UUID or external identity",
                ));
            }
            Ok((binding_key(id), id))
        })
        .transpose()?;
    let identity = input.identity.as_deref().map(str::trim).map(str::to_string);
    if let Some(i) = &identity {
        if !is_identity(i) || i.len() > 161 || i.split_once(':').is_some_and(|(_, id)| id.len() > 128) {
            return Err(ApiError::invalid(
                "identity",
                "an identity is <namespace>:<id> (namespace: lower case letters, digits, _ and -, up to 32; id up to 128, no spaces)",
            ));
        }
    }
    let name = input.name.as_deref().map(clean);
    if let Some(n) = &name {
        check_len("name", n, 1, 128)?;
    }
    let kind = input.kind.as_deref().map(str::trim).map(str::to_string);
    if let Some(k) = &kind {
        if !valid_kind(k) {
            return Err(ApiError::invalid("kind", "an entity kind (person, agent, team, repo, ...)"));
        }
    }
    if input.aliases.len() > MAX_ALIASES {
        return Err(ApiError::invalid("aliases", "at most 16 aliases"));
    }
    let mut aliases = Vec::new();
    for (i, a) in input.aliases.iter().enumerate() {
        let a = clean(a);
        check_len(&format!("aliases[{i}]"), &a, 1, 128)?;
        aliases.push(a);
    }
    let now = ctx.now;
    let credential = ctx.caller.credential.clone();
    let node_id = ctx.engine.ids.uuid_v7(now);
    let agent = ctx.agent()?.clone();
    let entity = input.entity.clone();
    if let Some(i) = &identity {
        if !ctx.meta.dry_run {
            ctx.engine.stores.backend().registry().apply(RegistryChange::Identities {
                agent: agent.clone(),
                identities: vec![i.clone()],
                known: true,
            })?;
        }
    }
    let ident = identity.clone();
    let binding = binding.map(|(key, id)| (key, id.to_string()));
    let result = idempotency::write(ctx, Priority::Ack, move |txn| {
        let found = match (&entity, &ident) {
            (Some(e), _) => match resolve(txn, e)? {
                Resolved::One(_, by) if binding.is_some() && !matches!(by, ResolvedBy::Ref | ResolvedBy::Identity) => {
                    return Err(ApiError::not_found("no entity matches this ref or identity").field("entity"));
                }
                Resolved::One(n, _) => Some(*n),
                Resolved::Ambiguous(ns) => return Err(ambiguous(txn, e, &ns, "entity", now)?),
                Resolved::NotFound => return Err(ApiError::not_found("no entity matches this name, ref or identity").field("entity")),
            },
            (None, Some(i)) => txn.node_by_identity(i)?,
            (None, None) => None,
        };
        if let Some(person) = &found {
            if Privacy::load(txn)?.hides_node(person.rid) {
                return Err(ApiError::not_found("no available entity").field("entity"));
            }
        }
        let created = found.is_none();
        let before = found.clone();
        let node = match found {
            Some(n) => update(
                txn,
                n,
                name.as_deref(),
                kind.as_deref(),
                &aliases,
                ident.as_deref(),
                Asserter {
                    by: &credential,
                    trust: Trust::Admin,
                },
                now,
            )?,
            None => create_with_adoption(
                txn,
                node_id,
                name.as_deref(),
                kind.as_deref(),
                &aliases,
                ident.as_deref(),
                Asserter {
                    by: &credential,
                    trust: Trust::Admin,
                },
                now,
                binding.is_none(),
            )?,
        };
        if let Some((key, credential)) = &binding {
            let privacy = Privacy::load(txn)?;
            if node.kind != "person" || node.is_self || privacy.hides_node(node.rid) || privacy.hides_text(&node.name) {
                return Err(ApiError::invalid("bind_credential", "a binding requires an available person"));
            }
            txn.set_meta_value(key, &binding_value(credential, &node.id))?;
        }
        // A new node is `entity_created`; a link or rename of an existing one `entity_updated`.
        if created && node.id == node_id {
            txn.append_events(&[NewEvent {
                at: now,
                kind: EventKind::EntityCreated as i32,
                subject: format!("n:{}", node.id.hyphenated()),
                session: None,
                data: vec![("via".into(), "entity_link".into())],
            }])?;
        } else {
            updated_event(txn, before.as_ref(), &node, "entity_link", now)?;
        }
        let out = EntityLinkOutput {
            node: Some(node_to_wire(&node)),
        };
        Ok(Done {
            data: prost::Message::encode_to_vec(&out),
            affected: vec![node.id.hyphenated()],
        })
    });
    let (applied, revision) = result?;
    let mut out = applied.output(revision);
    let o = <EntityLinkOutput as prost::Message>::decode(out.data.as_slice()).unwrap_or_default();
    out.text = Some(format!("ok {}\n", o.node.map(|n| n.r#ref).unwrap_or_default()));
    Ok(out)
}

/// Writes `entity_updated` when a node's name, kind, identities or aliases changed (`before`
/// `None`: an existing node adopted the identity of a capture, which is what changed).
pub fn updated_event(txn: &mut dyn WriteTxn, before: Option<&Node>, after: &Node, via: &str, now: Millis) -> Result<(), ApiError> {
    let changed: Vec<&str> = match before {
        None => vec!["identity"],
        Some(b) => [
            ("name", b.name != after.name),
            ("kind", b.kind != after.kind),
            ("identity", b.identities != after.identities),
            ("aliases", b.aliases != after.aliases),
        ]
        .into_iter()
        .filter(|x| x.1)
        .map(|x| x.0)
        .collect(),
    };
    if changed.is_empty() {
        return Ok(());
    }
    txn.append_events(&[NewEvent {
        at: now,
        kind: EventKind::EntityUpdated as i32,
        subject: format!("n:{}", after.id.hyphenated()),
        session: None,
        data: vec![("via".into(), via.into()), ("changed".into(), changed.join(" "))],
    }])?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub fn create(
    txn: &mut dyn WriteTxn,
    id: crate::ports::Uuid,
    name: Option<&str>,
    kind: Option<&str>,
    aliases: &[String],
    identity: Option<&str>,
    by: Asserter<'_>,
    now: Millis,
) -> Result<Node, ApiError> {
    create_with_adoption(txn, id, name, kind, aliases, identity, by, now, true)
}

#[allow(clippy::too_many_arguments)]
fn create_with_adoption(
    txn: &mut dyn WriteTxn,
    id: Uuid,
    name: Option<&str>,
    kind: Option<&str>,
    aliases: &[String],
    identity: Option<&str>,
    by: Asserter<'_>,
    now: Millis,
    adopt_unlinked: bool,
) -> Result<Node, ApiError> {
    let name = name.ok_or_else(|| ApiError::invalid("name", "a new entity needs a name"))?;
    let kind = kind.unwrap_or("person");
    let key = name_key(name);
    // A node of this name that nothing yet identifies (made by the link stage from a mention) is
    // adopted when its kind fits; otherwise the identity makes a node of its own.
    if let Some(i) = identity.filter(|_| adopt_unlinked) {
        let mut free: Vec<Node> = txn
            .nodes_by_key(std::slice::from_ref(&key))?
            .into_iter()
            .filter(|n| n.name_key == key && n.identities.is_empty() && !n.is_self && (n.kind == "concept" || n.kind == kind))
            .collect();
        free.sort_by_key(|n| n.rid);
        if free.len() == 1 {
            return update(txn, free.remove(0), None, Some(kind), aliases, Some(i), by, now);
        }
    }
    let disambig = match identity {
        Some(i) if !adopt_unlinked || !txn.nodes_by_key(std::slice::from_ref(&key))?.is_empty() => disambig_of(i),
        _ => String::new(),
    };
    let node = Node {
        rid: NodeRid(0),
        id,
        r#ref: short_ref(RefKind::Node, &id),
        name: name.to_string(),
        name_key: key,
        disambig,
        kind: kind.to_string(),
        is_self: false,
        aliases: vec![],
        identities: vec![],
        summary: None,
        trust: by.trust,
        created_at: now,
        updated_at: now,
    };
    let rid = txn.put_nodes(std::slice::from_ref(&node))?[0];
    let mut made = txn.nodes(&[rid])?.remove(0);
    if made.id != id {
        if !adopt_unlinked {
            return Err(ApiError::conflict("the external identity cannot be linked to a distinct node").field("identity"));
        }
        // The (name, disambig) pair already named a node: it is the one to update.
        return update(txn, made, None, Some(kind), aliases, identity, by, now);
    }
    attach(txn, &mut made, aliases, identity, by, now)?;
    Ok(txn.nodes(&[rid])?.remove(0))
}

#[allow(clippy::too_many_arguments)]
fn update(
    txn: &mut dyn WriteTxn,
    node: Node,
    name: Option<&str>,
    kind: Option<&str>,
    aliases: &[String],
    identity: Option<&str>,
    by: Asserter<'_>,
    now: Millis,
) -> Result<Node, ApiError> {
    if let Some(k) = kind {
        if node.kind != k {
            if node.kind == "concept" {
                txn.set_node_kind(node.rid, k, now)?;
            } else {
                return Err(ApiError::conflict(format!("the entity is a {}, not a {k}", node.kind)).field("kind"));
            }
        }
    }
    let mut extra: Vec<String> = aliases.to_vec();
    if let Some(n) = name {
        let key = name_key(n);
        if key != node.name_key {
            // The old display name stays findable as an alias.
            if txn
                .nodes_by_key(std::slice::from_ref(&key))?
                .iter()
                .any(|o| o.rid != node.rid && o.disambig == node.disambig && o.name_key == key)
            {
                return Err(ApiError::conflict("another entity already has this name").field("name"));
            }
            extra.push(node.name.clone());
            txn.set_node_name(node.rid, n, &key, now)?;
        } else if n != node.name {
            txn.set_node_name(node.rid, n, &key, now)?;
        }
    }
    let mut n = txn.nodes(&[node.rid])?.remove(0);
    attach(txn, &mut n, &extra, identity, by, now)?;
    Ok(txn.nodes(&[node.rid])?.remove(0))
}

/// Aliases and the identity of a node; an identity another entity holds is a `conflict`.
fn attach(
    txn: &mut dyn WriteTxn,
    node: &mut Node,
    aliases: &[String],
    identity: Option<&str>,
    by: Asserter<'_>,
    now: Millis,
) -> Result<(), ApiError> {
    if let Some(i) = identity {
        if let Some(h) = txn.node_by_identity(i)? {
            if h.rid != node.rid {
                return Err(ApiError::conflict("another entity holds this identity").field("identity"));
            }
        } else {
            txn.put_identities(&[IdentityLink {
                node: node.rid,
                identity: i.to_string(),
                asserted_by: by.by.to_string(),
                trust: by.trust,
                at: now,
            }])?;
        }
    }
    let new: Vec<AliasWrite> = aliases
        .iter()
        .map(|a| AliasWrite {
            node: node.rid,
            alias: a.clone(),
        })
        .collect();
    if !new.is_empty() {
        txn.put_aliases(&new)?;
    }
    Ok(())
}
