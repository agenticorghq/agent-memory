//! Conformance cases of P1b B7: the text scan and rewrite, re-pointing and erasing a node, the
//! forget log, and the physical cleanup call.

use agent_memory_core::storage::*;

use super::*;

fn entry(state: ForgetState, label: &str, seq: u64, placeholder: u64) -> ForgetLogEntry {
    ForgetLogEntry {
        seq,
        at: 5,
        placeholder: Some(placeholder),
        label: Some(label.into()),
        requested_by: "adm".into(),
        attribution: None,
        reason: "asked".into(),
        counts: "{}".into(),
        state,
        start_revision: 3,
        checkpoint: Some("step=1".into()),
    }
}

pub(super) fn forgetting_a_person_texts_nodes_and_log(kind: BackendKind) -> Result<(), String> {
    let f = fixture(kind, "agt")?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let ana = s(w.put_nodes(&[node(&f.ids, "Ana Ruiz", "person")]))?[0];
    let ph = s(w.put_nodes(&[node(&f.ids, "Person A (forgotten)", "person")]))?[0];
    let mut a = mem(&f.ids, "Ana Ruiz prefers small pull requests.", Kind::Preference, 1);
    a.memory.search_extra = "Ana Ruiz".into();
    let b = mem(&f.ids, "Billing writes invoices.", Kind::Fact, 2);
    let ms = s(w.insert_memories(&[a, b]))?;
    s(w.put_details(&[DetailWrite {
        memory: ms[1],
        detail: "Reviewed with ana ruiz on Monday.".into(),
    }]))?;
    s(w.put_mentions(&[Mention {
        node: ana,
        memory: ms[0],
        role: 3,
        at: 1,
    }]))?;
    s(w.commit())?;
    let mut w = s(f.store.write(WriteOpts::default()))?;
    let forms = vec!["ana ruiz".to_string()];
    let gist = s(w.texts_containing(&forms, TextKind::Gist, 0, 10))?;
    ensure!(
        gist.len() == 1 && gist[0].rid == ms[0].0 && gist[0].extra.as_deref() == Some("Ana Ruiz"),
        "a gist matches case-insensitively with its extra: {gist:?}"
    );
    ensure!(
        s(w.texts_containing(&forms, TextKind::Gist, ms[0].0, 10))?.is_empty(),
        "after the row id"
    );
    let detail = s(w.texts_containing(&forms, TextKind::Detail, 0, 10))?;
    ensure!(detail.len() == 1 && detail[0].rid == ms[1].0, "a detail matches");
    ensure!(
        s(w.texts_containing(&forms, TextKind::Message, 0, 10))?.is_empty(),
        "no message matches"
    );
    // Rewriting.
    let n = s(w.rewrite_texts(&[
        TextRewrite {
            kind: TextKind::Gist,
            rid: ms[0].0,
            key: String::new(),
            text: "Person A (forgotten) prefers small pull requests.".into(),
            extra: Some("Person A (forgotten)".into()),
        },
        TextRewrite {
            kind: TextKind::Detail,
            rid: ms[1].0,
            key: String::new(),
            text: "Reviewed with Person A (forgotten) on Monday.".into(),
            extra: None,
        },
    ]))?;
    ensure!(n == 2, "rows rewritten: {n}");
    ensure!(
        s(w.texts_containing(&forms, TextKind::Gist, 0, 10))?.is_empty()
            && s(w.texts_containing(&forms, TextKind::Detail, 0, 10))?.is_empty(),
        "nothing matches after the rewrite"
    );
    let m = s(w.memories(&[ms[0]]))?.remove(0);
    ensure!(
        m.text.starts_with("Person A") && m.row_version >= 2 && m.text_hash == agent_memory_core::text::text_hash(&m.text),
        "text, hash and version follow: {} {}",
        m.row_version,
        m.text
    );
    // Re-pointing: in batches, the mention moves, the node stays until erased.
    let r = s(w.repoint_node(ana, ph, 100))?;
    ensure!(r.done && r.rows >= 1, "repointed: {r:?}");
    ensure!(
        s(w.mentions_in(&[ms[0]]))?.iter().all(|x| x.node == ph),
        "the mention is the placeholder's"
    );
    let again = s(w.repoint_node(ana, ph, 100))?;
    ensure!(again.done && again.rows == 0, "nothing left: {again:?}");
    // Erasure: the node is gone, its tombstone has no name.
    s(w.erase_node(
        ana,
        &Tombstone {
            kind: "node",
            deleted_at: 9,
            reason: "forgotten".into(),
        },
    ))?;
    ensure!(s(w.nodes_by_key(&["ana_ruiz".into()]))?.is_empty(), "the name is gone");
    ensure!(
        w.erase_node(
            ana,
            &Tombstone {
                kind: "node",
                deleted_at: 9,
                reason: "x".into()
            }
        )
        .is_err(),
        "an erased node is unknown"
    );
    // The forget log: insert, replace, read, the row's reason is scannable.
    let seq = s(w.log_forget(&entry(ForgetState::Running, "Person A (forgotten)", 0, ph.0)))?;
    ensure!(seq == 1, "seq {seq}");
    let mut done = entry(ForgetState::Completed, "Person A (forgotten)", seq, ph.0);
    done.checkpoint = None;
    done.reason = "asked by Ana Ruiz".into();
    s(w.log_forget(&done))?;
    ensure!(
        s(w.texts_containing(&forms, TextKind::ForgetReason, 0, 10))?.len() == 1,
        "a log reason is scanned"
    );
    s(w.commit())?;
    let r = s(f.store.read())?;
    let row = s(r.forget_log(1))?.ok_or("log row")?;
    ensure!(
        row.state == ForgetState::Completed && row.checkpoint.is_none() && row.placeholder == Some(ph.0) && s(r.forget_logs())?.len() == 1,
        "the log row: {row:?}"
    );
    ensure!(s(r.forget_log(9))?.is_none(), "an unknown row");
    drop(r);
    s(f.store.secure_cleanup())?;
    let r = s(f.store.read())?;
    ensure!(s(r.memories(&ms))?.len() == 2, "cleanup keeps every row");
    Ok(())
}
