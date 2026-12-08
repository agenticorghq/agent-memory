//! Entity links in SQLite (P1b B5): aliases, external identities and display names of nodes
//! (`node_aliases`, `node_identities`, `nodes`), and the registry's `rule_index` and
//! `identity_index`.

use agent_memory_core::storage::*;
use agent_memory_core::text::name_key;
use rusqlite::{params, Connection, OptionalExtension};

use crate::rows::err;

/// Rewrites a node's trigram names (its name and every alias).
fn refresh_names(c: &Connection, rid: i64) -> Result<(), StoreError> {
    let name: String = c
        .query_row("SELECT name FROM nodes WHERE rid = ?", [rid], |r| r.get(0))
        .map_err(|e| err("node names", e))?;
    let mut st = c
        .prepare_cached("SELECT alias FROM node_aliases WHERE node_rid = ? ORDER BY alias")
        .map_err(|e| err("node names", e))?;
    let aliases = st
        .query_map([rid], |r| r.get::<_, String>(0))
        .and_then(|it| it.collect::<Result<Vec<_>, _>>())
        .map_err(|e| err("node names", e))?;
    let names = std::iter::once(name).chain(aliases).collect::<Vec<_>>().join(" ");
    c.execute("DELETE FROM node_names WHERE rowid = ?", [rid])
        .map_err(|e| err("node names", e))?;
    c.execute("INSERT INTO node_names(rowid, names) VALUES (?, ?)", params![rid, names])
        .map_err(|e| err("node names", e))?;
    Ok(())
}

fn node_exists(c: &Connection, rid: i64) -> Result<(), StoreError> {
    let found: Option<i64> = c
        .query_row("SELECT rid FROM nodes WHERE rid = ?", [rid], |r| r.get(0))
        .optional()
        .map_err(|e| err("node", e))?;
    found
        .map(|_| ())
        .ok_or_else(|| StoreError::new(StoreErrorKind::NotFound, "unknown node"))
}

pub fn put_aliases(c: &Connection, a: &[AliasWrite]) -> Result<(), StoreError> {
    for w in a {
        let rid = w.node.0 as i64;
        node_exists(c, rid)?;
        let key = name_key(&w.alias);
        let own: i64 = c
            .query_row(
                "SELECT count(*) FROM nodes WHERE rid = ? AND name_key = ?",
                params![rid, key],
                |r| r.get(0),
            )
            .map_err(|e| err("put_aliases", e))?;
        if own > 0 {
            continue;
        }
        let n = c
            .execute(
                "INSERT OR IGNORE INTO node_aliases(alias_key, node_rid, alias) VALUES (?, ?, ?)",
                params![key, rid, w.alias],
            )
            .map_err(|e| err("put_aliases", e))?;
        if n > 0 {
            refresh_names(c, rid)?;
        }
    }
    Ok(())
}

pub fn put_identities(c: &Connection, i: &[IdentityLink]) -> Result<(), StoreError> {
    for w in i {
        let rid = w.node.0 as i64;
        node_exists(c, rid)?;
        let Some((ns, ext)) = w.identity.split_once(':') else {
            return Err(StoreError::new(StoreErrorKind::Invalid, "an identity is namespace:id"));
        };
        let holder: Option<i64> = c
            .query_row(
                "SELECT node_rid FROM node_identities WHERE namespace = ? AND external_id = ?",
                params![ns, ext],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| err("put_identities", e))?;
        match holder {
            Some(h) if h == rid => {}
            Some(_) => return Err(StoreError::new(StoreErrorKind::Conflict, "another entity holds this identity")),
            None => {
                c.execute(
                    "INSERT INTO node_identities(namespace, external_id, node_rid, asserted_by, trust, created_at)
                     VALUES (?, ?, ?, ?, ?, ?)",
                    params![ns, ext, rid, w.asserted_by, w.trust.as_int(), w.at],
                )
                .map_err(|e| err("put_identities", e))?;
            }
        }
    }
    Ok(())
}

pub fn set_node_name(c: &Connection, node: NodeRid, name: &str, key: &str, at: Millis) -> Result<(), StoreError> {
    let rid = node.0 as i64;
    let n = c
        .execute(
            "UPDATE nodes SET name = ?, name_key = ?, updated_at = ? WHERE rid = ?",
            params![name, key, at, rid],
        )
        .map_err(|e| err("set_node_name", e))?;
    if n == 0 {
        return Err(StoreError::new(StoreErrorKind::NotFound, "unknown node"));
    }
    refresh_names(c, rid)
}

/// The registry's `rule_index`.
pub fn rule_key(c: &Connection, agent: &str, key: &str, held: bool) -> Result<(), StoreError> {
    let sql = if held {
        "INSERT OR IGNORE INTO rule_index(rule_key, store) SELECT ?1, rid FROM stores WHERE agent_id = ?2"
    } else {
        "DELETE FROM rule_index WHERE rule_key = ?1 AND store = (SELECT rid FROM stores WHERE agent_id = ?2)"
    };
    c.execute(sql, params![key, agent]).map_err(|e| err("rule_index", e))?;
    Ok(())
}

/// The registry's `identity_index`.
pub fn identities(c: &Connection, agent: &str, ids: &[String], known: bool) -> Result<(), StoreError> {
    for i in ids {
        let Some((ns, ext)) = i.split_once(':') else { continue };
        let sql = if known {
            "INSERT OR IGNORE INTO identity_index(namespace, external_id, store)
             SELECT ?1, ?2, rid FROM stores WHERE agent_id = ?3"
        } else {
            "DELETE FROM identity_index WHERE namespace = ?1 AND external_id = ?2
             AND store = (SELECT rid FROM stores WHERE agent_id = ?3)"
        };
        c.execute(sql, params![ns, ext, agent]).map_err(|e| err("identity_index", e))?;
    }
    Ok(())
}

pub fn stores_with_rule(c: &Connection, key: &str) -> Result<Vec<AgentId>, StoreError> {
    let mut st = c
        .prepare_cached("SELECT s.agent_id FROM rule_index i JOIN stores s ON s.rid = i.store WHERE i.rule_key = ? ORDER BY s.agent_id")
        .map_err(|e| err("rule_index", e))?;
    let out = st
        .query_map([key], |r| r.get::<_, String>(0))
        .and_then(|it| it.collect::<Result<Vec<_>, _>>())
        .map_err(|e| err("rule_index", e))?;
    Ok(out)
}

pub fn stores_knowing(c: &Connection, identity: &str) -> Result<Vec<AgentId>, StoreError> {
    let Some((ns, ext)) = identity.split_once(':') else {
        return Ok(Vec::new());
    };
    let mut st = c
        .prepare_cached(
            "SELECT s.agent_id FROM identity_index i JOIN stores s ON s.rid = i.store
             WHERE i.namespace = ? AND i.external_id = ? ORDER BY s.agent_id",
        )
        .map_err(|e| err("identity_index", e))?;
    let out = st
        .query_map(params![ns, ext], |r| r.get::<_, String>(0))
        .and_then(|it| it.collect::<Result<Vec<_>, _>>())
        .map_err(|e| err("identity_index", e))?;
    Ok(out)
}
