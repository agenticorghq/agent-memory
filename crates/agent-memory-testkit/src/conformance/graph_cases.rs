//! Conformance cases of the graph, entities, link hints and spans, vectors and deletion.

use super::*;
use crate::backends::BackendKind;

/// Two nodes and claims between them, for the graph and entity cases.
pub(super) fn claims(f: &Fixture, w: &mut Box<dyn WriteTxn + '_>) -> Result<(Vec<NodeRid>, Vec<MemRid>), String> {
    let n = s(w.put_nodes(&[
        node(&f.ids, "Auth_Service", "service"),
        node(&f.ids, "RS256", "concept"),
        node(&f.ids, "HS512", "concept"),
    ]))?;
    let mut out = Vec::new();
    for (i, (obj, day)) in [(n[1], 0), (n[2], 2)].into_iter().enumerate() {
        let mut m = mem(&f.ids, &format!("Auth_Service uses algorithm {i}"), Kind::Fact, day * DAY);
        m.memory.triple = Some(RawTriple {
            subject: "auth_service".into(),
            predicate: "USES_ALGORITHM".into(),
            object: "x".into(),
        });
        let rid = s(w.insert_memories(&[m]))?[0];
        s(w.update_memories(&[MemoryChange {
            rid,
            claim: Some(Some(Claim {
                subject: n[0],
                predicate: "USES_ALGORITHM".into(),
                object: obj,
            })),
            stage: Some(Stage::Linked),
            ..Default::default()
        }]))?;
        out.push(rid);
    }
    let mut dep = mem(&f.ids, "Auth_Service depends on HS512", Kind::Fact, DAY);
    dep.memory.triple = Some(RawTriple {
        subject: "Auth_Service".into(),
        predicate: "DEPENDS_ON".into(),
        object: "HS512".into(),
    });
    let d = s(w.insert_memories(&[dep]))?[0];
    s(w.update_memories(&[MemoryChange {
        rid: d,
        claim: Some(Some(Claim {
            subject: n[0],
            predicate: "DEPENDS_ON".into(),
            object: n[2],
        })),
        ..Default::default()
    }]))?;
    out.push(d);
    Ok((n, out))
}

pub(super) fn graph_edges_and_links(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt")?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let (n, m) = claims(&f, &mut w)?;
    s(w.update_memories(&[MemoryChange {
        rid: m[0],
        valid_to: Some(Some(2 * DAY)),
        ..Default::default()
    }]))?;
    s(w.put_links(&[
        Link {
            from: m[1],
            kind: LinkType::Supersedes,
            to: m[0],
            weight: 1.0,
            created_at: 5,
        },
        Link {
            from: m[2],
            kind: LinkType::Related,
            to: m[0],
            weight: 0.9,
            created_at: 6,
        },
    ]))?;
    let bad = w.put_links(&[Link {
        from: m[0],
        kind: LinkType::Related,
        to: MemRid(9999),
        weight: 1.0,
        created_at: 0,
    }]);
    ensure!(
        bad.as_ref().is_err_and(|e| e.kind == StoreErrorKind::NotFound),
        "link to a missing memory: {bad:?}"
    );
    s(w.commit())?;
    let r = s(f.store.read())?;
    let any = MemoryFilter {
        at: TimeSel::Any,
        ..MemoryFilter::current(0)
    };
    let out = s(r.edges(&any, &[n[0]], None, Direction::Out, None))?;
    let got: Vec<(String, MemRid)> = out.iter().map(|e| (e.predicate.clone(), e.memory)).collect();
    ensure!(
        got == [
            ("DEPENDS_ON".into(), m[2]),
            ("USES_ALGORITHM".into(), m[1]),
            ("USES_ALGORITHM".into(), m[0])
        ],
        "out edges by predicate then newest: {got:?}"
    );
    let pred = s(r.edges(&any, &[n[0]], Some(&["USES_ALGORITHM".into()]), Direction::Out, Some(1)))?;
    ensure!(pred.len() == 1 && pred[0].memory == m[1], "predicate filter and per-node limit");
    let now = s(r.edges(
        &MemoryFilter::current(3 * DAY),
        &[n[0]],
        Some(&["USES_ALGORITHM".into()]),
        Direction::Out,
        None,
    ))?;
    ensure!(now.len() == 1 && now[0].object == n[2], "current edges only");
    let asof = s(r.edges(
        &MemoryFilter {
            at: TimeSel::AsOf(DAY),
            ..MemoryFilter::current(0)
        },
        &[n[0]],
        Some(&["USES_ALGORITHM".into()]),
        Direction::Out,
        None,
    ))?;
    ensure!(asof.len() == 1 && asof[0].object == n[1], "as-of edges");
    let incoming = s(r.edges(&any, &[n[2]], None, Direction::In, None))?;
    ensure!(incoming.len() == 2 && incoming.iter().all(|e| e.object == n[2]), "in edges");
    ensure!(
        s(r.edges(&any, &[n[0]], None, Direction::In, None))?.is_empty(),
        "no in edges of the subject"
    );
    let out_links = s(r.links(&[m[1]], Direction::Out, None, 8))?;
    ensure!(
        out_links.len() == 1 && out_links[0].to == m[0] && out_links[0].kind == LinkType::Supersedes,
        "out links"
    );
    let in_links = s(r.links(&[m[0]], Direction::In, None, 8))?;
    ensure!(
        in_links.iter().map(|l| l.from).collect::<Vec<_>>() == [m[2], m[1]],
        "in links newest first"
    );
    ensure!(
        s(r.links(&[m[0]], Direction::Both, Some(&[LinkType::Related]), 8))?.len() == 1,
        "type filter"
    );
    let read = s(r.memories(&[m[0]]))?;
    ensure!(
        read[0].triple.as_ref().map(|t| t.subject.as_str()) == Some("Auth_Service") && read[0].subject_rid == Some(n[0]),
        "a claim reports the node names: {:?}",
        read[0].triple
    );
    let mut q = current(3 * DAY);
    q.subject = Some("auth_service".into());
    q.predicate = Some("DEPENDS_ON".into());
    ensure!(s(r.query(&q))?.items.is_empty(), "graph filters wait for the link stage");
    q.graph_min_stage = Stage::Received;
    ensure!(
        s(r.query(&q))?.items.iter().map(|m| m.rid).collect::<Vec<_>>() == [m[2]],
        "subject and predicate"
    );
    Ok(())
}

pub(super) fn entities_exact_alias_identity_ambiguity(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt")?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let mut ana = node(&f.ids, "Ana Ruiz", "person");
    ana.aliases = vec!["Ana R".into()];
    ana.identities = vec!["github:anar".into()];
    let mut ana2 = node(&f.ids, "Ana Ruiz", "person");
    ana2.disambig = "h:2".into();
    let mut selfn = node(&f.ids, "self", "agent");
    selfn.is_self = true;
    let rids = s(w.put_nodes(&[ana.clone(), ana2, selfn]))?;
    ensure!(s(w.put_nodes(&[ana.clone()]))? == [rids[0]], "put_nodes is idempotent by key");
    s(w.set_node_kind(rids[0], "agent", 9))?;
    s(w.commit())?;
    let r = s(f.store.read())?;
    let exact = s(r.nodes_by_key(&["ana_ruiz".into()]))?;
    ensure!(exact.len() == 2, "ambiguity returns every candidate: {}", exact.len());
    let alias = s(r.nodes_by_key(&["ana_r".into()]))?;
    ensure!(
        alias.len() == 1 && alias[0].rid == rids[0] && alias[0].aliases == ["Ana R"],
        "alias"
    );
    let byid = s(r.node_by_identity("github:anar"))?;
    ensure!(byid.as_ref().map(|n| n.rid) == Some(rids[0]), "identity");
    ensure!(byid.is_some_and(|n| n.kind == "agent" && n.updated_at == 9), "kind changed");
    ensure!(s(r.node_by_identity("github:nobody"))?.is_none(), "unknown identity");
    ensure!(s(r.node_by_ref(&ana.r#ref))?.len() == 1, "by ref");
    ensure!(s(r.self_node())?.map(|n| n.rid) == Some(rids[2]), "self node");
    Ok(())
}

pub(super) fn link_hints_and_spans(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt")?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let mut m = mem(&f.ids, "Billing Service writes PDFs; billing_service retries.", Kind::Fact, 0);
    m.link_hints = LinkHints {
        about: vec!["Billing_Service".into(), "n-0123456789".into()],
        entity_kinds: vec![("Billing_Service".into(), "service".into())],
    };
    m.memory.triple = Some(RawTriple {
        subject: "Billing_Service".into(),
        predicate: "WRITES".into(),
        object: "PDFs".into(),
    });
    let plain = mem(&f.ids, "no hints here", Kind::Fact, 0);
    let rids = s(w.insert_memories(&[m.clone(), plain]))?;
    let hints = s(w.link_hints(&rids))?;
    ensure!(
        hints.len() == 1 && hints[0] == (rids[0], m.link_hints.clone()),
        "hints written when non-empty: {hints:?}"
    );
    let pending = s(w.memories(&rids[..1]))?;
    ensure!(pending[0].triple == m.memory.triple, "the written triple before the link stage");
    let n = s(w.put_nodes(&[node(&f.ids, "Billing_Service", "service"), node(&f.ids, "PDFs", "concept")]))?;
    s(w.update_memories(&[MemoryChange {
        rid: rids[0],
        claim: Some(Some(Claim {
            subject: n[0],
            predicate: "WRITES".into(),
            object: n[1],
        })),
        ..Default::default()
    }]))?;
    s(w.clear_link_hints(&rids))?;
    s(w.put_mentions(&[
        Mention {
            node: n[0],
            memory: rids[0],
            role: 1,
            at: 0,
        },
        Mention {
            node: n[1],
            memory: rids[0],
            role: 2,
            at: 0,
        },
    ]))?;
    s(w.put_spans(&[SpanWrite {
        target: SpanTarget::Gist,
        target_rid: rids[0].0,
        spans: vec![(n[0], 0, 15), (n[0], 30, 15), (n[1], 22, 4)],
    }]))?;
    s(w.put_spans(&[SpanWrite {
        target: SpanTarget::Gist,
        target_rid: rids[0].0,
        spans: vec![(n[0], 0, 15), (n[0], 30, 15)],
    }]))?;
    s(w.commit())?;
    let r = s(f.store.read())?;
    ensure!(s(r.link_hints(&rids))?.is_empty(), "cleared");
    ensure!(
        s(r.memories(&rids[..1]))?[0].triple == m.memory.triple,
        "the claim keeps the triple"
    );
    let spans = s(r.spans_of(n[0]))?;
    ensure!(
        spans.iter().map(|x| (x.start, x.len)).collect::<Vec<_>>() == [(0, 15), (30, 15)],
        "spans {spans:?}"
    );
    ensure!(s(r.spans_of(n[1]))?.is_empty(), "put_spans replaces a text's spans");
    let ms = s(r.mentions_in(&rids[..1]))?;
    ensure!(
        ms.iter().map(|x| (x.node, x.role)).collect::<Vec<_>>() == [(n[0], 1), (n[1], 2)],
        "mentions {ms:?}"
    );
    let mut q = current(1);
    q.about = Some("pdfs".into());
    q.graph_min_stage = Stage::Received;
    ensure!(s(r.query(&q))?.total == 1, "about filter through mention edges");
    Ok(())
}

pub(super) fn space(dims: u32) -> EmbeddingSpace {
    let centre: Vec<f32> = (0..dims).map(|i| if i % 2 == 0 { 0.1 } else { -0.1 }).collect();
    EmbeddingSpace {
        id: 0,
        name: format!("test-model@abc/{dims}/c01234567"),
        model: "test-model".into(),
        weights_hash: "abc".into(),
        dims,
        pooling: "cls".into(),
        query_prefix: String::new(),
        doc_prefix: String::new(),
        max_tokens: 512,
        center_hash: center_hash(&centre),
        code_center: centre,
        state: SpaceState::Active,
        created_at: 1,
    }
}

pub(super) fn vectors_and_codes(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt")?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let sp = space(16);
    let id = s(w.put_space(&sp))?;
    ensure!(s(w.put_space(&sp))? == id, "put_space is idempotent by name");
    let rids = s(w.insert_memories(&[mem(&f.ids, "vector one", Kind::Fact, 0), mem(&f.ids, "vector two", Kind::Fact, 0)]))?;
    let v: Vec<Vec<f32>> = (0..2)
        .map(|k| (0..16).map(|i| ((i * (k + 3)) % 7) as f32 / 7.0 - 0.4).collect())
        .collect();
    let writes: Vec<VectorWrite> = rids
        .iter()
        .zip(&v)
        .map(|(m, x)| VectorWrite {
            memory: *m,
            vec: x.clone(),
            code: centred_code(x, &sp.code_center),
        })
        .collect();
    let vr = s(w.put_vectors(id, &writes))?;
    let missing = w.put_vectors(id + 100, &writes[..1]);
    ensure!(missing.is_err(), "unknown space");
    s(w.update_memories(&[MemoryChange {
        rid: rids[1],
        tier: Some(Tier::Cold),
        valid_to: Some(Some(9)),
        ..Default::default()
    }]))?;
    s(w.commit())?;
    let r = s(f.store.read())?;
    let spaces = s(r.spaces())?;
    ensure!(
        spaces.len() == 1 && spaces[0].code_center == sp.code_center && spaces[0].id == id,
        "space round trip"
    );
    let codes = s(r.codes(id))?;
    ensure!(
        codes.len() == 2 && codes.iter().map(|c| c.rid).collect::<Vec<_>>() == vr,
        "codes {codes:?}"
    );
    let mems = s(r.memories(&rids))?;
    for ((c, x), m) in codes.iter().zip(&v).zip(&mems) {
        ensure!(
            c.code == centred_code(x, &spaces[0].code_center),
            "codes equal those recomputed from the vectors"
        );
        ensure!(
            c.flags == code_flags(m.tier, m.status, m.valid_to.is_some()),
            "flags mirror tier and status: {}",
            c.flags
        );
    }
    let rows = s(r.vectors(id, &[vr[1], vr[0]]))?;
    ensure!(
        rows.len() == 2 && rows[0].memory == rids[1] && rows[0].vec == v[1],
        "vectors by primary key"
    );
    let of = s(r.codes_of(id, &rids[1..]))?;
    ensure!(of.len() == 1 && of[0].1.rid == vr[1], "codes of a memory");
    drop(r);
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let vr2 = s(w.put_vectors(id, &writes[..1]))?;
    s(w.commit())?;
    let r = s(f.store.read())?;
    ensure!(
        s(r.codes(id))?.len() == 2 && s(r.vectors(id, &vr[..1]))?.is_empty() && vr2[0] != vr[0],
        "a new vector replaces the old"
    );
    drop(r);
    // A space goes in steps: out of use at once, then its vectors, then its row. The memories and other spaces stay.
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let name = "other".to_string();
    let other = s(w.put_space(&EmbeddingSpace { name, ..sp.clone() }))?;
    s(w.put_vectors(other, &writes))?;
    let undo = s(w.savepoint())?;
    ensure!(s(w.drop_space(id, 9))? && s(w.spaces())?.len() == 1, "gone in one step");
    s(w.rollback_to(undo))?;
    ensure!(
        s(w.spaces())?.iter().all(|x| x.state == SpaceState::Active) && s(w.codes(id))?.len() == 2,
        "a rollback brings the space back"
    );
    let mut left = vec![];
    for max in [0, 1] {
        ensure!(!s(w.drop_space(id, max))?, "vectors are left");
        let state = s(w.spaces())?.into_iter().find(|x| x.id == id).map(|x| x.state);
        left.push((state, s(w.codes(id))?.len()));
    }
    let retiring = Some(SpaceState::Retiring);
    ensure!(left == [(retiring, 2), (retiring, 1)], "steps {left:?}");
    ensure!(s(w.drop_space(id, 1))? && s(w.codes(id))?.is_empty(), "the last step");
    s(w.commit())?;
    let r = s(f.store.read())?;
    let spaces: Vec<SpaceId> = s(r.spaces())?.iter().map(|x| x.id).collect();
    ensure!(
        spaces == [other] && s(r.codes(other))?.len() == 2 && s(r.memories(&rids))?.len() == 2,
        "what stays: {spaces:?}"
    );
    Ok(())
}

pub(super) fn deletion_cascades(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt")?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let (n, m) = claims(&f, &mut w)?;
    let sp = space(8);
    let id = s(w.put_space(&sp))?;
    let v = vec![0.5f32; 8];
    s(w.put_vectors(
        id,
        &[VectorWrite {
            memory: m[0],
            vec: v.clone(),
            code: centred_code(&v, &sp.code_center),
        }],
    ))?;
    s(w.put_details(&[DetailWrite {
        memory: m[0],
        detail: "a detail".into(),
    }]))?;
    s(w.put_mentions(&[Mention {
        node: n[0],
        memory: m[0],
        role: 1,
        at: 0,
    }]))?;
    s(w.put_links(&[Link {
        from: m[1],
        kind: LinkType::Supersedes,
        to: m[0],
        weight: 1.0,
        created_at: 0,
    }]))?;
    s(w.update_memories(&[MemoryChange {
        rid: m[1],
        supersedes: Some(Some(m[0])),
        ..Default::default()
    }]))?;
    s(w.put_spans(&[SpanWrite {
        target: SpanTarget::Gist,
        target_rid: m[0].0,
        spans: vec![(n[0], 0, 4)],
    }]))?;
    let id0 = s(w.memories(&m[..1]))?[0].id;
    let t = Tombstone {
        kind: "memory",
        deleted_at: 7,
        reason: "purge".into(),
    };
    ensure!(s(w.delete_memories(&[m[0], MemRid(9999)], &t))? == 1, "one deleted");
    s(w.commit())?;
    let r = s(f.store.read())?;
    ensure!(s(r.memories(&m[..1]))?.is_empty() && s(r.by_id(&id0))?.is_none(), "row gone");
    ensure!(s(r.details(&m[..1]))?.is_empty(), "detail cascaded");
    ensure!(s(r.mentions_in(&m[..1]))?.is_empty(), "mentions cascaded");
    ensure!(s(r.links(&[m[1]], Direction::Both, None, 8))?.is_empty(), "links cascaded");
    ensure!(s(r.codes(id))?.is_empty(), "vectors and codes cascaded");
    ensure!(s(r.spans_of(n[0]))?.is_empty(), "spans deleted with their memory");
    ensure!(s(r.memories(&m[1..2]))?[0].supersedes.is_none(), "supersedes set to null");
    Ok(())
}
