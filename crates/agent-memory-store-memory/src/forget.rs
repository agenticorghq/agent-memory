//! Forgetting a person in the memory backend (P1b B7): the text scan, text rewrites, the
//! re-pointing of a node's rows, the node's erasure and the `forget_log`.

use std::collections::{BTreeSet, HashSet};

use agent_memory_core::storage::*;
use agent_memory_core::text::text_hash;

use crate::state::{State, Undo};
use crate::txn::Txn;

/// A message's row id in this backend: its episode and position.
pub(crate) fn msg_rid(ep: EpisodeRid, seq: u32) -> u64 {
    ep.0 * 1_000_000 + u64::from(seq)
}

pub(crate) fn linked_messages_of(st: &State, memories: &[MemRid]) -> Vec<Evidence> {
    if memories.is_empty() {
        return vec![];
    }
    let requested: HashSet<_> = memories.iter().copied().collect();
    let mut out = Vec::new();
    for (episode, (_, messages)) in &st.episodes {
        for m in messages {
            out.extend(m.memories.iter().filter(|r| requested.contains(r)).map(|&memory| Evidence {
                memory,
                episode: *episode,
                seq: m.seq,
            }));
        }
    }
    out.sort_unstable();
    out
}

/// `(episode, seq)` of the messages of these authors and of these messages.
fn messages_of(st: &State, authors: &[NodeRid], message_rows: &[u64]) -> HashSet<(EpisodeRid, u32)> {
    let row_ids: HashSet<u64> = message_rows.iter().copied().collect();
    let authored = |episode, seq| {
        let author = st.kv.get(&crate::episode_search::author_key(episode, seq));
        author
            .and_then(|v| v.parse().ok())
            .is_some_and(|rid| authors.contains(&NodeRid(rid)))
    };
    let every = st
        .episodes
        .iter()
        .flat_map(|(episode, (_, messages))| messages.iter().map(|m| (*episode, m.seq)));
    every
        .filter(|&(episode, seq)| row_ids.contains(&msg_rid(episode, seq)) || authored(episode, seq))
        .collect()
}

pub(crate) fn memories_from_messages(st: &State, authors: &[NodeRid], message_rows: &[u64]) -> Vec<MemRid> {
    let messages = messages_of(st, authors, message_rows);
    let cited = st
        .evidence
        .iter()
        .filter(|e| messages.contains(&(e.episode, e.seq)))
        .map(|e| e.memory);
    let stored = st.episodes.iter().flat_map(|(episode, (_, all))| {
        let these = all.iter().filter(|m| messages.contains(&(*episode, m.seq)));
        these.flat_map(|m| m.memories.iter().copied())
    });
    cited.chain(stored).collect::<BTreeSet<_>>().into_iter().collect()
}

pub(crate) fn memories_heard_with(st: &State, authors: &[NodeRid], message_rows: &[u64]) -> Vec<MemRid> {
    let episodes: HashSet<EpisodeRid> = messages_of(st, authors, message_rows).into_iter().map(|m| m.0).collect();
    let heard = st.evidence.iter().filter(|e| episodes.contains(&e.episode)).map(|e| e.memory);
    heard.collect::<BTreeSet<_>>().into_iter().collect()
}

fn has(text: &str, forms: &[String]) -> bool {
    agent_memory_core::text::contains_any(text, forms)
}

pub(crate) fn texts_containing(st: &State, forms: &[String], kind: TextKind, after: u64, limit: u32) -> Vec<TextRow> {
    let forms: Vec<String> = forms
        .iter()
        .map(|f| agent_memory_core::text::fold(f))
        .filter(|f| !f.is_empty())
        .collect();
    let row = |rid: u64, key: &str, text: &str, extra: Option<&str>| TextRow {
        kind,
        rid,
        key: key.to_string(),
        text: text.to_string(),
        extra: extra.map(str::to_string),
    };
    let mut out: Vec<TextRow> = Vec::new();
    match kind {
        TextKind::Gist => {
            for (rid, m) in st.memories.range(MemRid(after + 1)..) {
                if has(&m.text, &forms) || has(&m.search_extra, &forms) {
                    out.push(row(rid.0, "", &m.text, Some(&m.search_extra)));
                }
            }
        }
        TextKind::Detail => {
            let mut v: Vec<(&MemRid, &String)> = st.details.iter().filter(|(r, _)| r.0 > after).collect();
            v.sort_by_key(|x| *x.0);
            for (rid, d) in v {
                if has(d, &forms) {
                    out.push(row(rid.0, "", d, None));
                }
            }
        }
        TextKind::Message => {
            for (ep, (_, msgs)) in &st.episodes {
                for m in msgs {
                    let rid = msg_rid(*ep, m.seq);
                    let name = m.name.as_deref();
                    if rid > after && (has(&m.text, &forms) || name.is_some_and(|n| has(n, &forms))) {
                        out.push(row(rid, "", &m.text, name));
                    }
                }
            }
            out.sort_by_key(|r| r.rid);
        }
        TextKind::Note => {
            for ((scope, section), n) in &st.notes {
                if has(&n.committed, &forms) {
                    out.push(row(*scope, section, &n.committed, None));
                }
            }
        }
        TextKind::NoteDelta => {
            for (i, d) in st.note_deltas.iter().enumerate() {
                if i as u64 + 1 > after && has(&d.text, &forms) {
                    out.push(row(i as u64 + 1, "", &d.text, None));
                }
            }
        }
        TextKind::Watchpoint => {
            for (rid, w) in st.watchpoints.range(WatchRid(after + 1)..) {
                if has(&w.text, &forms) {
                    out.push(row(rid.0, "", &w.text, None));
                }
            }
        }
        TextKind::IdentityReason => {
            for r in st.identity.log.iter().filter(|r| r.seq > after) {
                if has(&r.reason, &forms) {
                    out.push(row(r.seq, "", &r.reason, None));
                }
            }
        }
        TextKind::OpsResponse => {
            for (rev, o) in st.ops.iter().filter(|(r, _)| r.0 > after) {
                if let Some(resp) = &o.response {
                    let text = String::from_utf8_lossy(resp).to_string();
                    if has(&text, &forms) {
                        out.push(row(rev.0, "", &text, None));
                    }
                }
            }
        }
        TextKind::ForgetReason => {
            for (i, r) in st.forget_log.iter().enumerate() {
                if i as u64 + 1 > after && has(&r.reason, &forms) {
                    out.push(row(i as u64 + 1, "", &r.reason, None));
                }
            }
        }
    }
    if kind != TextKind::Note {
        out.truncate(limit as usize);
    }
    out
}

fn not_found(what: &str) -> StoreError {
    StoreError::new(StoreErrorKind::NotFound, format!("unknown {what}"))
}

impl Txn<'_> {
    pub(crate) fn rewrite_texts_impl(&mut self, t: &[TextRewrite]) -> Result<u64, StoreError> {
        let mut n = 0;
        for w in t {
            match w.kind {
                TextKind::Gist | TextKind::Detail => {
                    let rid = MemRid(w.rid);
                    let Some(mut m) = self.st().memories.get(&rid).cloned() else {
                        continue;
                    };
                    if w.kind != TextKind::Gist || m.text != w.text || w.extra.as_ref().is_some_and(|x| *x != m.search_extra) {
                        self.invalidate_assertion(rid);
                    }
                    if w.kind == TextKind::Gist {
                        m.text = w.text.clone();
                        m.text_hash = text_hash(&w.text);
                        if let Some(x) = &w.extra {
                            m.search_extra = x.clone();
                        }
                    } else {
                        self.log(|st| st.set_detail(rid, Some(w.text.clone())));
                    }
                    m.row_version += 1;
                    self.log(|st| st.set_mem(rid, Some(m)));
                    let vecs: Vec<VecRid> = self.st().vectors.iter().filter(|(_, v)| v.memory == rid).map(|(r, _)| *r).collect();
                    for v in vecs {
                        self.log(|st| st.set_vector(v, None));
                    }
                    n += 1;
                }
                TextKind::Message => {
                    let (ep, seq) = (EpisodeRid(w.rid / 1_000_000), (w.rid % 1_000_000) as u32);
                    let Some(mut e) = self.st().episodes.get(&ep).cloned() else {
                        continue;
                    };
                    if let Some(m) = e.1.iter_mut().find(|m| m.seq == seq) {
                        self.invalidate_message_history(ep, seq);
                        m.text = w.text.clone();
                        if w.extra.is_some() {
                            m.name = w.extra.clone();
                        }
                        self.log(|st| st.set_episode(ep, Some(e)));
                        n += 1;
                    }
                }
                TextKind::Note => {
                    self.push_undo(Undo::NoteRow(
                        (w.rid, w.key.clone()),
                        self.st().notes.get(&(w.rid, w.key.clone())).cloned(),
                    ));
                    if let Some(r) = self.st_mut().notes.get_mut(&(w.rid, w.key.clone())) {
                        r.committed = w.text.clone();
                        n += 1;
                    }
                }
                TextKind::NoteDelta => {
                    let old = self.st().note_deltas.clone();
                    self.push_undo(Undo::NoteDeltas(old));
                    if let Some(d) = self.st_mut().note_deltas.get_mut(w.rid as usize - 1) {
                        d.text = w.text.clone();
                        n += 1;
                    }
                }
                TextKind::Watchpoint => {
                    let rid = WatchRid(w.rid);
                    if let Some(mut x) = self.st().watchpoints.get(&rid).cloned() {
                        let old = Box::new(x.clone());
                        x.text = w.text.clone();
                        self.push_undo(Undo::Watch(rid, Some(old)));
                        self.st_mut().watchpoints.insert(rid, x);
                        n += 1;
                    }
                }
                TextKind::IdentityReason => {
                    self.identity_snapshot();
                    if let Some(r) = self.st_mut().identity.log.iter_mut().find(|r| r.seq == w.rid) {
                        r.reason = w.text.clone();
                        n += 1;
                    }
                }
                TextKind::OpsResponse => {
                    let key = self
                        .st()
                        .ops
                        .iter()
                        .find(|(r, _)| r.0 == w.rid)
                        .map(|(_, o)| (o.caller.clone(), o.idempotency_key.clone()));
                    let snapshot = self.st().clone();
                    self.push_undo(Undo::State(Box::new(snapshot)));
                    let st = self.st_mut();
                    if let Some((caller, Some(k))) = key {
                        st.idem.remove(&(caller, k));
                    }
                    if let Some((_, o)) = st.ops.iter_mut().find(|(r, _)| r.0 == w.rid) {
                        o.response = None;
                        o.idempotency_key = None;
                        o.input_hash = None;
                        n += 1;
                    }
                }
                TextKind::ForgetReason => {
                    let old = self.st().forget_log.clone();
                    self.push_undo(Undo::ForgetLog(old));
                    if let Some(r) = self.st_mut().forget_log.get_mut(w.rid as usize - 1) {
                        r.reason = w.text.clone();
                        n += 1;
                    }
                }
            }
        }
        Ok(n)
    }

    pub(crate) fn repoint_node_impl(&mut self, from: NodeRid, into: NodeRid, limit: u32) -> Result<RepointReport, StoreError> {
        let mut budget = limit as usize;
        let mut rows = 0u32;
        // Mentions.
        let with: Vec<MemRid> = self
            .st()
            .mentions
            .iter()
            .filter(|(_, v)| v.iter().any(|m| m.node == from))
            .map(|(r, _)| *r)
            .collect();
        for rid in with.into_iter().take(budget) {
            self.invalidate_assertion(rid);
            let old = self.st().mentions.get(&rid).cloned().unwrap_or_default();
            let mut next: Vec<Mention> = Vec::new();
            for mut m in old {
                if m.node == from {
                    m.node = into;
                }
                if !next.iter().any(|x| x.node == m.node && x.role == m.role) {
                    next.push(m);
                }
            }
            self.log(|st| st.set_mentions(rid, Some(next)));
            rows += 1;
            budget -= 1;
        }
        // Claim ends.
        let claims: Vec<MemRid> = self
            .st()
            .memories
            .iter()
            .filter(|(_, m)| m.subject_rid == Some(from) || m.object_rid == Some(from))
            .map(|(r, _)| *r)
            .collect();
        for rid in claims.into_iter().take(budget) {
            if let Some(mut m) = self.st().memories.get(&rid).cloned() {
                self.invalidate_assertion(rid);
                if m.subject_rid == Some(from) {
                    m.subject_rid = Some(into);
                }
                if m.object_rid == Some(from) {
                    m.object_rid = Some(into);
                }
                self.log(|st| st.set_mem(rid, Some(m)));
                rows += 1;
                budget -= 1;
            }
        }
        // Message authors.
        let authors: Vec<String> = self
            .st()
            .kv
            .iter()
            .filter(|(k, v)| k.starts_with("ema:") && **v == from.0.to_string())
            .map(|(k, _)| k.clone())
            .collect();
        for k in authors.into_iter().take(budget) {
            if let Some((episode, seq)) = k
                .strip_prefix("ema:")
                .and_then(|parts| parts.split_once(':'))
                .and_then(|(episode, seq)| Some((EpisodeRid(episode.parse().ok()?), seq.parse().ok()?)))
            {
                self.invalidate_message_history(episode, seq);
            }
            self.log(|st| st.set_kv(k, Some(into.0.to_string())));
            rows += 1;
        }
        let left = self.st().mentions.values().any(|v| v.iter().any(|m| m.node == from))
            || self
                .st()
                .memories
                .values()
                .any(|m| m.subject_rid == Some(from) || m.object_rid == Some(from))
            || self.st().kv.iter().any(|(k, v)| k.starts_with("ema:") && *v == from.0.to_string());
        let done = !left;
        if done {
            self.identity_snapshot();
            let st = self.st_mut();
            for c in st.identity.cores.values_mut() {
                if c.counterpart == Some(from) {
                    c.counterpart = Some(into);
                }
            }
            if let Some(s) = st.identity.stats.remove(&from) {
                st.identity.stats.entry(into).or_default().add(&s);
            }
            let watch: Vec<Watchpoint> = st.watchpoints.values().filter(|w| w.on_entity == Some(from)).cloned().collect();
            for old in watch {
                self.push_undo(Undo::Watch(old.rid, Some(Box::new(old.clone()))));
                self.st_mut().watchpoints.insert(
                    old.rid,
                    Watchpoint {
                        on_entity: Some(into),
                        ..old
                    },
                );
            }
        }
        Ok(RepointReport { rows, done })
    }

    pub(crate) fn erase_node_impl(&mut self, node: NodeRid, t: &Tombstone) -> Result<(), StoreError> {
        let Some(n) = self.st().nodes.get(&node).cloned() else {
            return Err(not_found("node"));
        };
        let len = self.st().tombstones.len();
        self.erase_node_history(node);
        self.push_undo(Undo::Tombstones(len));
        self.st_mut().tombstones.push((n.id.hyphenated(), t.clone()));
        self.log(|st| st.set_node(node, None));
        // Match the SQLite cascade for schedules when their owner is physically removed.
        let owned: Vec<WatchRid> = self
            .st()
            .watchpoints
            .values()
            .filter(|w| w.on_entity == Some(node) && w.schedule.is_some())
            .map(|w| w.rid)
            .collect();
        for rid in owned {
            self.log(|st| Undo::Watch(rid, st.watchpoints.remove(&rid).map(Box::new)));
        }
        // Spans of the node go with it.
        let keys: Vec<(SpanTarget, u64)> = self
            .st()
            .spans
            .iter()
            .filter(|(_, v)| v.iter().any(|s| s.0 == node))
            .map(|(k, _)| *k)
            .collect();
        for k in keys {
            let rest: Vec<(NodeRid, u32, u32)> = self
                .st()
                .spans
                .get(&k)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|s| s.0 != node)
                .collect();
            self.log(|st| st.set_spans(k, if rest.is_empty() { None } else { Some(rest) }));
        }
        Ok(())
    }

    pub(crate) fn log_forget_impl(&mut self, e: &ForgetLogEntry) -> Result<u64, StoreError> {
        let old = self.st().forget_log.clone();
        self.push_undo(Undo::ForgetLog(old));
        let log = &mut self.st_mut().forget_log;
        if e.seq == 0 {
            let mut row = e.clone();
            row.seq = log.len() as u64 + 1;
            log.push(row.clone());
            return Ok(row.seq);
        }
        let next = e.seq as usize == log.len() + 1;
        match log.get_mut(e.seq as usize - 1) {
            Some(r) => *r = e.clone(),
            None if next => log.push(e.clone()),
            None => return Err(not_found("forget_log row")),
        }
        Ok(e.seq)
    }

    pub(crate) fn identity_snapshot(&mut self) {
        let snap = Box::new(self.st().identity.clone());
        self.push_undo(Undo::Identity(snap));
    }
}
