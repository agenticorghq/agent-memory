//! P1a-A11 conformance cases: export pages and import records (storage §14), and `detach` and
//! `attach` (storage §12), on every backend. The cross-backend equality (memory ↔ SQLite) is the
//! test `tests/a11_export.rs`.

use std::path::Path;

use agent_memory_core::model::enums::*;
use agent_memory_core::model::export::*;
use agent_memory_core::ports::{IdSource, Uuid};
use agent_memory_core::storage::*;
use agent_memory_core::write::import::{finish, NodeMap};

use super::*;
use crate::backends::BackendKind;

fn nd(ids: &SeqIds, name: &str, kind: &str, aliases: &[&str], is_self: bool) -> NewNode {
    let mut n = node(ids, name, kind);
    n.aliases = aliases.iter().map(|a| a.to_string()).collect();
    n.is_self = is_self;
    n
}

/// Fills a store with one of everything a stream carries (the store must be empty).
pub fn fill_rich(store: &dyn Store, ids: &SeqIds) -> Result<(), String> {
    let mut w = s(store.write(WriteOpts::default()))?;
    let sess = |id: &str, parent: Option<&str>, now| SessionWrite {
        id: id.into(),
        parent: parent.map(str::to_string),
        label: Some(format!("label-{id}")),
        model: Some("model-x".into()),
        now,
        thread: Default::default(),
    };
    let s1 = s(w.put_session(&sess("sess-1", None, 1_000)))?;
    s(w.put_session(&sess("sess-2", Some("sess-1"), 2_000)))?;
    let mut me = nd(ids, "self", "agent", &["Coder"], true);
    me.trust = Trust::Admin;
    let mut ana = nd(ids, "Ana_Ruiz", "person", &["Ana", "aruiz"], false);
    ana.identities = vec!["acme:member/7".into()];
    ana.summary = Some("works on billing".into());
    let repo = nd(ids, "billing-service", "project", &[], false);
    let nodes = s(w.put_nodes(&[me, ana, repo]))?;
    let (me_r, ana_r, repo_r) = (nodes[0], nodes[1], nodes[2]);

    let mut m1 = mem(ids, "Ana reviews the billing service", Kind::Fact, 10_000);
    m1.memory.session = Some("sess-1".into());
    m1.memory.stage = Stage::Consolidated;
    m1.memory.appraisal = Appraisal {
        salience: 0.62,
        valence: -0.25,
        surprise: 0.1,
        emotion: 4,
        emotion2: 0,
    };
    m1.memory.tags = vec!["review".into(), "billing".into()];
    m1.memory.search_extra = "Ana billing".into();
    m1.memory.subject_rid = Some(ana_r);
    m1.memory.object_rid = Some(repo_r);
    m1.memory.triple = Some(RawTriple {
        subject: "Ana_Ruiz".into(),
        predicate: "REVIEWS".into(),
        object: "billing-service".into(),
    });
    let r1 = s(w.insert_memories(&[m1]))?[0];
    let mut m2 = mem(ids, "Ana now owns the billing service", Kind::Event, 20_000);
    m2.memory.supersedes = Some(r1);
    m2.memory.stage = Stage::Linked;
    m2.memory.trust = Trust::Person;
    let r2 = s(w.insert_memories(&[m2]))?[0];
    let mut m3 = mem(ids, "Billing rounding is half-even", Kind::Lesson, 30_000);
    m3.link_hints = LinkHints {
        about: vec!["billing-service".into()],
        entity_kinds: vec![("billing-service".into(), "project".into())],
    };
    let r3 = s(w.insert_memories(&[m3]))?[0];
    let gone = mem(ids, "this memory is forgotten", Kind::Fact, 40_000);
    let gone_id = gone.memory.id;
    let r4 = s(w.insert_memories(&[gone]))?[0];

    s(w.put_details(&[DetailWrite {
        memory: r1,
        detail: "the long verbatim detail of the review".into(),
    }]))?;
    s(w.put_mentions(&[
        Mention {
            node: ana_r,
            memory: r1,
            role: 1,
            at: 10_000,
        },
        Mention {
            node: repo_r,
            memory: r1,
            role: 2,
            at: 10_000,
        },
        Mention {
            node: me_r,
            memory: r2,
            role: 4,
            at: 20_000,
        },
    ]))?;
    s(w.put_spans(&[SpanWrite {
        target: SpanTarget::Gist,
        target_rid: r1.0,
        spans: vec![(ana_r, 0, 3), (repo_r, 20, 15)],
    }]))?;
    s(w.put_links(&[
        Link {
            from: r2,
            kind: LinkType::Supports,
            to: r1,
            weight: 0.5,
            created_at: 21_000,
        },
        Link {
            from: r2,
            kind: LinkType::Related,
            to: r3,
            weight: 1.0,
            created_at: 22_000,
        },
    ]))?;
    s(w.put_signals(&[SignalWrite {
        memory: r1,
        channel: "feedback".into(),
        value: 0.7,
        valence: Some(0.5),
        tags: vec!["praised".into()],
        source_kind: "person".into(),
        source_trust: Trust::Person,
        at: 11_000,
    }]))?;
    let ep_id = ids.uuid_v7(50_000);
    let ep = s(w.put_episode(&NewEpisode {
        episode: Episode {
            rid: EpisodeRid(0),
            id: ep_id,
            r#ref: format!("e-{}", ep_id.tail10()),
            session: Some("sess-1".into()),
            trajectory: Some("traj-1".into()),
            created_by: "dev_1".into(),
            min_trust: Trust::Agent,
            bytes: 25,
            occurred_at: 50_000,
            recorded_at: 50_001,
            state: EpisodeState::Done,
            extracted_at: Some(50_100),
        },
        messages: vec![
            EpisodeMessage {
                seq: 0,
                role: "user".into(),
                source: Trust::Person,
                name: None,
                text: "who reviews billing?".into(),
                memories: vec![r1],
                injected: false,
            },
            EpisodeMessage {
                seq: 1,
                role: "tool".into(),
                source: Trust::External,
                name: Some("search".into()),
                text: "Ana".into(),
                memories: vec![],
                injected: false,
            },
        ],
    }))?;
    s(w.put_evidence(r2, ep, &[0, 1]))?;
    let note = |scope, section: &str, session, text: &str| NoteDelta {
        scope,
        section: section.into(),
        session,
        op: NoteOp::Set,
        text: text.into(),
        if_etag: None,
        created_at: 60_000,
    };
    s(w.put_note_delta(&note(NoteScope::Agent, "objective", s1, "ship billing")))?;
    s(w.commit_notes(NoteScope::Agent, s1, 60_000, "dev_1", 10_000))?;
    s(w.put_note_delta(&note(NoteScope::Session, "scratch", s1, "mine")))?;
    s(w.commit_notes(NoteScope::Session, s1, 61_000, "dev_1", 10_000))?;
    let wid = ids.uuid_v7(62_000);
    s(w.put_watchpoint(&NewWatchpoint {
        id: wid,
        r#ref: format!("w-{}", wid.tail10()),
        on_entity: Some(ana_r),
        on_file_glob: Some("billing/**".into()),
        on_tool: None,
        text: "update the rounding mode".into(),
        one_shot: true,
        trust: Trust::Person,
        created_at: 62_000,
        created_by: "dev_1".into(),
        schedule: None,
    }))?;
    let centre = vec![0.0f32; 8];
    let space = s(w.put_space(&EmbeddingSpace {
        id: 0,
        name: "toy@abc/8/c0".into(),
        model: "toy".into(),
        weights_hash: "abc".into(),
        dims: 8,
        pooling: "cls".into(),
        query_prefix: "q: ".into(),
        doc_prefix: "d: ".into(),
        max_tokens: 64,
        code_center: centre.clone(),
        center_hash: center_hash(&centre),
        state: SpaceState::Active,
        created_at: 63_000,
    }))?;
    let v: Vec<f32> = (0..8).map(|i| if i % 2 == 0 { 0.25 } else { -0.125 }).collect();
    s(w.put_vectors(
        space,
        &[VectorWrite {
            memory: r1,
            code: centred_code(&v, &centre),
            vec: v,
        }],
    ))?;
    s(w.delete_memories(
        &[r4],
        &Tombstone {
            kind: "memory",
            deleted_at: 70_000,
            reason: "forget".into(),
        },
    ))?;
    let _ = gone_id;
    s(w.commit())?;
    Ok(())
}

/// The whole stream of a store, read in pages of `max_records` (a new read snapshot per page).
pub fn dump(store: &dyn Store, vectors: bool, max_records: u32) -> Result<Vec<ExportRecord>, String> {
    let mut out: Vec<ExportRecord> = Vec::new();
    let mut cursor = ExportCursor::default();
    for _ in 0..100_000 {
        let txn = s(store.read())?;
        let opts = ExportOpts {
            episodes: true,
            vectors,
            events: true,
            cursor,
            max_records,
        };
        let stats = s(txn.export(&opts, &mut out))?;
        drop(txn);
        match stats.next {
            Some(c) => cursor = c,
            None => return Ok(out),
        }
    }
    Err("an export that never ends".into())
}

/// Applies records through `import`, a few per write transaction, remapping nodes like the driver.
pub fn load(store: &dyn Store, recs: &[ExportRecord], policy: ConflictPolicy) -> Result<Vec<ImportEffect>, String> {
    let mut map = NodeMap::default();
    let mut effects = Vec::new();
    for chunk in recs.chunks(4) {
        let mut w = s(store.write(WriteOpts::default()))?;
        for r in chunk {
            let mut r = r.clone();
            map.rewrite(&mut r);
            let e = s(w.import(&r, policy))?;
            map.learn(e);
            effects.push(e);
        }
        s(w.commit())?;
    }
    let mut w = s(store.write(WriteOpts::default()))?;
    s(finish(&mut *w, 1))?;
    s(w.commit())?;
    Ok(effects)
}

fn second(f: &Fixture, agent: &str) -> Result<Arc<dyn Store>, String> {
    let id = s(f.inst.backend.create(&NewStore {
        store_id: format!("st-{agent}"),
        agent: agent.into(),
        display_name: agent.into(),
        settings: vec![],
        created_at: 0,
    }))?;
    s(f.inst.backend.open(&id))
}

fn first_difference(a: &[ExportRecord], b: &[ExportRecord]) -> String {
    if a.len() != b.len() {
        return format!("{} records against {}", a.len(), b.len());
    }
    match a.iter().zip(b).position(|(x, y)| x != y) {
        Some(i) => format!("record {i}:\n  {:?}\n  {:?}", a[i], b[i]),
        None => "equal".into(),
    }
}

fn count(recs: &[ExportRecord], name: &str) -> usize {
    recs.iter().filter(|r| r.type_name() == name).count()
}

/// Export pages in rid order carry every table; any page size gives the same stream; importing it
/// into an empty store gives a store that exports the same stream; importing twice changes nothing
/// (`skip`) or is refused (`fail`).
pub(super) fn export_pages_round_trip_through_import(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "a11-src")?;
    fill_rich(&*f.store, &f.ids)?;
    let whole = dump(&*f.store, true, 100_000)?;
    for (name, n) in [
        ("session", 2),
        ("node", 3),
        ("memory", 3),
        ("supersede", 1),
        ("link", 2),
        ("signal", 1),
        ("episode", 1),
        ("evidence", 1),
        ("note", 2),
        ("watchpoint", 1),
        ("space", 1),
        ("vector", 1),
        ("tombstone", 1),
    ] {
        ensure!(
            count(&whole, name) == n,
            "{} {name} records, wanted {n}: {whole:#?}",
            count(&whole, name)
        );
    }
    ensure!(dump(&*f.store, true, 1)? == whole, "one record per page gives another stream");
    ensure!(dump(&*f.store, true, 7)? == whole, "seven records per page gives another stream");
    ensure!(count(&dump(&*f.store, false, 100)?, "vector") == 0, "vectors only when asked for");
    let dst = second(&f, "a11-dst")?;
    let effects = load(&*dst, &whole, ConflictPolicy::Skip)?;
    ensure!(
        effects.iter().all(|e| matches!(e, ImportEffect::Applied)),
        "an empty store applies everything: {effects:?}"
    );
    let again = dump(&*dst, true, 5)?;
    ensure!(
        again == whole,
        "the imported store exports another stream: {}",
        first_difference(&whole, &again)
    );
    // The second import: skipped records, and the same stream.
    let effects = load(&*dst, &whole, ConflictPolicy::Skip)?;
    ensure!(
        !effects.contains(&ImportEffect::Overwritten) && dump(&*dst, true, 100)? == whole,
        "a repeat under skip changes nothing"
    );
    let refused = load(&*dst, &whole, ConflictPolicy::Fail);
    ensure!(refused.is_err(), "a repeat under fail is refused");
    // A pending memory gets the stage job it still needs; a consolidated one none.
    let r = s(dst.read())?;
    let depth = s(r.pipeline_depth())?;
    ensure!(depth.pending_memories == 2, "two memories before consolidation: {depth:?}");
    // The received memory its encode job, the linked one its consolidate job and (no vector in
    // the stream for it) a reembed job.
    ensure!(depth.ready_jobs == 3, "the stage jobs are queued: {depth:?}");
    Ok(())
}

/// `overwrite` brings the stream's state back, `skip` keeps the target's, tombstones win in both
/// directions, and a node of the stream that is the target's own is remapped.
pub(super) fn import_policies_tombstones_and_remaps(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "a11-pol-src")?;
    fill_rich(&*f.store, &f.ids)?;
    let whole = dump(&*f.store, true, 50)?;
    let dst = second(&f, "a11-pol-dst")?;
    load(&*dst, &whole, ConflictPolicy::Skip)?;
    // The target changes a memory's tier; skip keeps it, overwrite restores the stream's.
    let rid = {
        let r = s(dst.read())?;
        s(r.export_rids(ExportTable::Memory, 0, 10))?[0]
    };
    let tier_of = |st: &Arc<dyn Store>| -> Result<Tier, String> {
        let r = s(st.read())?;
        Ok(s(r.memories(&[MemRid(rid)]))?[0].tier)
    };
    {
        let mut w = s(dst.write(WriteOpts::default()))?;
        s(w.update_memories(&[MemoryChange {
            rid: MemRid(rid),
            tier: Some(Tier::Cold),
            ..Default::default()
        }]))?;
        s(w.commit())?;
    }
    load(&*dst, &whole, ConflictPolicy::Skip)?;
    ensure!(tier_of(&dst)? == Tier::Cold, "skip keeps the target's state");
    let effects = load(&*dst, &whole, ConflictPolicy::Overwrite)?;
    ensure!(effects.contains(&ImportEffect::Overwritten), "overwrite reports it: {effects:?}");
    ensure!(tier_of(&dst)? == Tier::Hot, "overwrite restores the stream's state");
    ensure!(dump(&*dst, true, 100)? == whole, "and the dump is the stream's again");

    // A tombstone in the stream deletes the live memory of the target; one in the target keeps a
    // memory of the stream out.
    let tomb = whole
        .iter()
        .find_map(|r| match r {
            ExportRecord::Tombstone(t) => Some(t.clone()),
            _ => None,
        })
        .ok_or("no tombstone in the stream")?;
    let victim = Uuid::parse(&tomb.id).ok_or("tombstone id")?;
    let mem_rec = |id: Uuid| {
        ExportRecord::Memory(Box::new(MemoryRec {
            id,
            authority: Authority::Fact,
            stored_kind: StoredKind::World,
            origin: Origin::Remember,
            trust: Trust::Agent,
            status: Status::Active,
            retired_reason: None,
            stage: Stage::Consolidated,
            tier: Tier::Hot,
            sensitivity: Sensitivity::Normal,
            polarity: None,
            rule_scope: None,
            rule_key: None,
            text: "reach me at ana@example.com".into(),
            search_extra: String::new(),
            triple: None,
            claim: None,
            confidence: 1.0,
            stack: None,
            epoch: 1,
            session: None,
            trajectory: None,
            valid_from: 1,
            valid_to: None,
            recorded_at: 1,
            retired_at: None,
            appraisal: Appraisal::default(),
            tags: vec![],
            created_by: "dev_1".into(),
            stale: false,
            detail: None,
            mentions: vec![],
            spans: vec![],
            link_hints: LinkHints::default(),
            source: None,
        }))
    };
    let other = second(&f, "a11-pol-other")?;
    let live = ExportRecord::Memory(match mem_rec(victim) {
        ExportRecord::Memory(m) => m,
        _ => unreachable!(),
    });
    let effects = load(&*other, std::slice::from_ref(&live), ConflictPolicy::Skip)?;
    ensure!(effects == vec![ImportEffect::Applied], "the memory lands: {effects:?}");
    // Redaction re-ran on the text, and its hash follows the redacted text.
    {
        let r = s(other.read())?;
        let m = s(r.by_id(&victim))?.ok_or("memory missing")?;
        let m = s(r.memories(&[m]))?.remove(0);
        ensure!(
            m.text.contains("[REDACTED]") && !m.text.contains("example.com"),
            "redacted: {:?}",
            m.text
        );
        ensure!(
            m.text_hash == agent_memory_core::text::text_hash(&m.text),
            "the hash follows the text"
        );
    }
    load(&*other, &[ExportRecord::Tombstone(tomb.clone())], ConflictPolicy::Skip)?;
    {
        let r = s(other.read())?;
        ensure!(s(r.by_id(&victim))?.is_none(), "the tombstone deleted the live memory");
        ensure!(s(r.tombstone(&tomb.id))?.is_some(), "and is recorded");
    }
    let effects = load(&*other, &[live], ConflictPolicy::Overwrite)?;
    ensure!(
        effects == vec![ImportEffect::Skipped],
        "a tombstoned memory is not resurrected: {effects:?}"
    );

    // The stream's self node is the target's own self node.
    let own = second(&f, "a11-pol-self")?;
    let own_self = {
        let mut w = s(own.write(WriteOpts::default()))?;
        let me = nd(&f.ids, "self", "agent", &[], true);
        let id = me.id;
        s(w.put_nodes(&[me]))?;
        s(w.commit())?;
        id
    };
    let effects = load(&*own, &whole, ConflictPolicy::Skip)?;
    ensure!(
        effects
            .iter()
            .any(|e| matches!(e, ImportEffect::Remapped { to, .. } if *to == own_self)),
        "the stream's self node is remapped: {effects:?}"
    );
    let r = s(own.read())?;
    let self_rid = s(r.self_node())?.ok_or("self node")?.rid;
    let stream_self_mentions = whole
        .iter()
        .filter_map(|x| match x {
            ExportRecord::Memory(m) => Some(m.mentions.len()),
            _ => None,
        })
        .sum::<usize>();
    let mentions_of_self = s(r.mentions_of(self_rid, MentionOrder::Recent, &MemoryFilter::current(1_000_000), 10))?.total;
    ensure!(
        stream_self_mentions == 3 && mentions_of_self > 0,
        "mentions of the stream's self node follow the remap"
    );
    Ok(())
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        if e.file_type()?.is_dir() {
            copy_tree(&e.path(), &to.join(e.file_name()))?;
        } else {
            std::fs::copy(e.path(), to.join(e.file_name()))?;
        }
    }
    Ok(())
}

/// `detach` closes a store's file and `attach` takes a directory over: the same data root after a
/// detach, from `trash/` after an archive, and another data root's copy. The memory backend has no
/// files: both answer `unsupported`.
pub(super) fn detach_and_attach_move_store_directories(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "a11-mv")?;
    let backend = f.inst.backend.clone();
    let id = "st-a11-mv".to_string();
    if kind == BackendKind::Memory {
        let e = backend.detach(&id).err().ok_or("memory detach must fail")?;
        ensure!(e.kind == StoreErrorKind::Unsupported, "{e}");
        let e = backend
            .attach(Path::new("/nonexistent"), None)
            .err()
            .ok_or("memory attach must fail")?;
        ensure!(e.kind == StoreErrorKind::Unsupported, "{e}");
        return Ok(());
    }
    fill_rich(&*f.store, &f.ids)?;
    let before = dump(&*f.store, true, 1000)?;
    s(f.store.close())?;
    let dir = s(backend.detach(&id))?;
    ensure!(dir.join("memory.db").is_file(), "the directory holds the store: {}", dir.display());
    let rec = s(backend.registry().store_by_agent(&"a11-mv".to_string()))?.ok_or("record")?;
    ensure!(rec.state == AgentState::Detached, "registry detached: {:?}", rec.state);
    // Detached twice is a conflict; attach of a wrong agent too.
    ensure!(backend.detach(&id).is_err(), "not active any more");
    let wrong = backend.attach(&dir, Some(&"someone-else".to_string())).err().ok_or("wrong agent")?;
    ensure!(wrong.kind == StoreErrorKind::Conflict, "{wrong}");
    let back = s(backend.attach(&dir, Some(&"a11-mv".to_string())))?;
    ensure!(back.state == AgentState::Active && back.id == id, "attached again: {back:?}");
    let reopened = s(backend.open(&id))?;
    ensure!(dump(&*reopened, true, 1000)? == before, "the store is as it was");
    ensure!(backend.attach(&dir, None).is_err(), "an active agent cannot be attached");
    let nothing = backend.attach(&std::env::temp_dir(), None).err().ok_or("not a store")?;
    ensure!(nothing.kind == StoreErrorKind::NotFound, "{nothing}");

    // Archive moves the directory to trash/; attach restores it.
    s(reopened.close())?;
    s(backend.archive(&id, ArchiveMode::Archive))?;
    let root = f.inst.dir.as_ref().ok_or("a data root")?.path.clone();
    let trashed = std::fs::read_dir(root.join("trash"))
        .map_err(|e| e.to_string())?
        .next()
        .ok_or("nothing in trash")?
        .map_err(|e| e.to_string())?
        .path();
    let restored = s(backend.attach(&trashed, None))?;
    ensure!(restored.state == AgentState::Active, "restored: {restored:?}");
    let reopened = s(backend.open(&id))?;
    ensure!(dump(&*reopened, true, 1000)? == before, "the restored store is as it was");

    // Another data root: a copy of the directory registers the agent there.
    s(reopened.close())?;
    let dir = s(backend.detach(&id))?;
    let other = kind.make()?;
    let copy = root.join("copy-of-store");
    copy_tree(&dir, &copy).map_err(|e| e.to_string())?;
    let there = s(other.backend.attach(&copy, None))?;
    ensure!(
        there.agent == "a11-mv" && there.state == AgentState::Active,
        "registered there: {there:?}"
    );
    let opened = s(other.backend.open(&there.id))?;
    ensure!(dump(&*opened, true, 1000)? == before, "the copy is the same store");
    ensure!(!copy.exists(), "attach took the directory over");
    Ok(())
}
