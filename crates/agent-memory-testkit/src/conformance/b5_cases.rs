//! Conformance cases of P1b B5: the registry's `rule_index` and `identity_index`, and the entity
//! links of a store (aliases, identities, display names).

use agent_memory_core::storage::*;

use super::*;

pub(super) fn registry_indexes_rules_and_identities(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt_a")?;
    let b = &f.inst.backend;
    s(b.create(&NewStore {
        store_id: "st-agt_b".into(),
        agent: "agt_b".into(),
        display_name: "b".into(),
        settings: vec![],
        created_at: 0,
    }))?;
    let reg = b.registry();
    ensure!(s(reg.stores_with_rule("k1"))?.is_empty(), "no rule holders yet");
    for a in ["agt_b", "agt_a", "agt_b"] {
        s(reg.apply(RegistryChange::RuleKey {
            agent: a.into(),
            key: "k1".into(),
            held: true,
        }))?;
    }
    ensure!(s(reg.stores_with_rule("k1"))? == ["agt_a", "agt_b"], "holders by agent, once each");
    s(reg.apply(RegistryChange::RuleKey {
        agent: "agt_a".into(),
        key: "k1".into(),
        held: false,
    }))?;
    s(reg.apply(RegistryChange::RuleKey {
        agent: "agt_a".into(),
        key: "k1".into(),
        held: false,
    }))?;
    ensure!(s(reg.stores_with_rule("k1"))? == ["agt_b"], "released, twice without harm");
    for a in ["agt_a", "agt_b"] {
        s(reg.apply(RegistryChange::Identities {
            agent: a.into(),
            identities: vec!["acme:member/1".into(), "github:ana".into()],
            known: true,
        }))?;
    }
    ensure!(s(reg.stores_knowing("acme:member/1"))? == ["agt_a", "agt_b"], "stores knowing");
    ensure!(s(reg.stores_knowing("acme:member/2"))?.is_empty(), "unknown identity");
    s(reg.apply(RegistryChange::Identities {
        agent: "agt_b".into(),
        identities: vec!["acme:member/1".into()],
        known: false,
    }))?;
    ensure!(
        s(reg.stores_knowing("acme:member/1"))? == ["agt_a"],
        "one store forgets the identity"
    );
    ensure!(s(reg.stores_knowing("github:ana"))? == ["agt_a", "agt_b"], "others stay");
    // A purged store leaves no index rows behind.
    let id_b = s(reg.store_by_agent(&"agt_b".to_string()))?.map(|r| r.id).unwrap_or_default();
    s(b.archive(&id_b, ArchiveMode::Purge))?;
    ensure!(
        s(reg.stores_with_rule("k1"))?.is_empty() && s(reg.stores_knowing("github:ana"))? == ["agt_a"],
        "purge clears the indexes"
    );
    Ok(())
}

pub(super) fn entity_links_aliases_identities_names(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt")?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let sam = node(&f.ids, "Sam Lee", "person");
    let mut other = node(&f.ids, "Sam Lee", "person");
    other.disambig = "h:2".into();
    let rids = s(w.put_nodes(&[sam, other]))?;
    let link = |node: NodeRid, id: &str| IdentityLink {
        node,
        identity: id.into(),
        asserted_by: "adm".into(),
        trust: Trust::Admin,
        at: 5,
    };
    s(w.put_identities(&[link(rids[0], "acme:member/1"), link(rids[1], "acme:member/2")]))?;
    s(w.put_identities(&[link(rids[0], "acme:member/1")]))?;
    let clash = w.put_identities(&[link(rids[1], "acme:member/1")]);
    ensure!(
        clash.as_ref().err().map(|e| e.kind) == Some(StoreErrorKind::Conflict),
        "an identity belongs to one node: {clash:?}"
    );
    let sp = s(w.savepoint())?;
    s(w.put_aliases(&[
        AliasWrite {
            node: rids[0],
            alias: "Sam".into(),
        },
        AliasWrite {
            node: rids[0],
            alias: "sam".into(),
        },
        AliasWrite {
            node: rids[0],
            alias: "Sam Lee".into(),
        },
    ]))?;
    ensure!(
        s(w.nodes_by_key(&["sam".into()]))?.len() == 1,
        "an alias resolves, written once, own name skipped"
    );
    s(w.rollback_to(sp))?;
    ensure!(s(w.nodes_by_key(&["sam".into()]))?.is_empty(), "rollback removes the alias");
    s(w.put_aliases(&[AliasWrite {
        node: rids[0],
        alias: "Sam".into(),
    }]))?;
    let missing = w.put_aliases(&[AliasWrite {
        node: NodeRid(9999),
        alias: "x".into(),
    }]);
    ensure!(
        missing.err().map(|e| e.kind) == Some(StoreErrorKind::NotFound),
        "an alias of an unknown node"
    );
    s(w.set_node_name(rids[0], "Samuel Lee", "samuel_lee", 7))?;
    s(w.commit())?;
    let r = s(f.store.read())?;
    let n = s(r.node_by_identity("acme:member/1"))?.ok_or("identity 1")?;
    ensure!(
        n.rid == rids[0] && n.name == "Samuel Lee" && n.name_key == "samuel_lee" && n.aliases == ["Sam"] && n.updated_at == 7,
        "node after the links: {n:?}"
    );
    ensure!(
        s(r.node_by_identity("acme:member/2"))?.map(|x| x.rid) == Some(rids[1]),
        "the namesake keeps its identity"
    );
    ensure!(
        s(r.nodes_by_key(&["samuel_lee".into()]))?.len() == 1,
        "renamed node is found by its new key"
    );
    ensure!(
        s(r.nodes_by_key(&["sam_lee".into()]))?.len() == 1,
        "the namesake still has the old key"
    );
    ensure!(s(r.nodes_by_key(&["sam".into()]))?.len() == 1, "alias found");
    Ok(())
}
