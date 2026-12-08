//! T1 (round 27): opening the source of a memory. `get e-…` reads an episode's messages (with
//! `around` and `window`, the messages around one of them); `get --trace m-…` adds the memory's
//! evidence, the evidence messages with their neighbours, and the session it was learned in;
//! `get --sessions <id>` describes sessions: kind, title, the host's link to reopen the thread,
//! and its fork point. Memory and message text stay data: they render inside the fence.

use std::collections::{BTreeMap, BTreeSet};

use agent_memory_proto::time::{format_day, ms_timestamp};
use agent_memory_proto::v1 as wire;

use crate::error::ApiError;
use crate::model::thread::SessionInfo;
use crate::render::Text;
use crate::sanitize::for_render;
use crate::storage::{Episode, EpisodeMessage, EpisodeRid, Memory, ReadTxn, StoreError};

/// Messages shown on each side of a cited message by default.
pub const DEFAULT_WINDOW: u32 = 3;
/// Messages shown on each side of a memory's evidence with `--trace`.
pub const TRACE_WINDOW: u32 = 2;
/// At most this many messages on each side.
pub const MAX_WINDOW: u32 = 50;
/// The most bytes of one message's text in the rendered answer (the typed answer has it whole).
const RENDER_CUT: usize = 600;

/// The seqs of `messages` within `window` of any of `around` (all when `around` is empty).
fn keep(messages: &[EpisodeMessage], around: &BTreeSet<u32>, window: u32) -> Vec<EpisodeMessage> {
    messages
        .iter()
        .filter(|m| around.is_empty() || around.iter().any(|a| m.seq + window >= *a && m.seq <= a + window))
        .cloned()
        .collect()
}

fn cut(s: &str) -> String {
    let flat: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.len() <= RENDER_CUT {
        return flat;
    }
    let mut end = RENDER_CUT;
    while !flat.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &flat[..end])
}

/// An episode's wire form with the messages kept, and its rendered lines.
pub fn episode_out(
    txn: &dyn ReadTxn,
    rid: EpisodeRid,
    around: &BTreeSet<u32>,
    window: u32,
    text: &mut Text,
) -> Result<Option<(wire::Episode, Episode)>, StoreError> {
    let Some((ep, messages)) = txn.episode(rid)? else { return Ok(None) };
    let total = messages.len() as u32;
    let kept = keep(&messages, around, window);
    let authors: BTreeMap<u32, _> = txn.message_authors(rid)?.into_iter().collect();
    let author_nodes: BTreeMap<_, _> = txn
        .nodes(&authors.values().copied().collect::<Vec<_>>())?
        .into_iter()
        .map(|n| (n.rid, n))
        .collect();
    let mut out = Vec::with_capacity(kept.len());
    let when = format_day(ep.occurred_at);
    for m in &kept {
        let author = authors.get(&m.seq).and_then(|r| author_nodes.get(r));
        let who = author.map_or_else(|| m.role.clone(), |n| for_render(&n.name));
        let mark = if around.contains(&m.seq) { "*" } else { " " };
        let injected = if m.injected { " (injected)" } else { "" };
        text.line(
            "EVIDENCE",
            format!(
                "{mark} {} #{} {when} {who}{injected}: \"{}\"",
                ep.r#ref,
                m.seq,
                for_render(&cut(&m.text)).replace('"', "'")
            ),
        );
        out.push(wire::EpisodeMessage {
            seq: m.seq,
            role: m.role.clone(),
            source: m.source.to_wire(),
            author: author.map(|n| n.r#ref.clone()),
            name: m.name.clone(),
            text: m.text.clone(),
            injected: m.injected,
        });
    }
    let w = wire::Episode {
        id: ep.id.hyphenated(),
        r#ref: ep.r#ref.clone(),
        session: ep.session.clone(),
        trajectory: ep.trajectory.clone(),
        occurred_at: Some(ms_timestamp(ep.occurred_at)),
        state: ep.state.word().to_string(),
        messages: out,
        purged: false,
        total_messages: total,
    };
    Ok(Some((w, ep)))
}

/// The cited seqs of each episode.
pub type Cited = BTreeMap<EpisodeRid, BTreeSet<u32>>;

/// The evidence of a memory as wire refs, and the cited seqs by episode.
pub fn evidence(txn: &dyn ReadTxn, m: &Memory) -> Result<(Vec<wire::EvidenceRef>, Cited), StoreError> {
    let mut by_episode: BTreeMap<EpisodeRid, BTreeSet<u32>> = BTreeMap::new();
    for e in txn.evidence_of(&[m.rid])? {
        by_episode.entry(e.episode).or_default().insert(e.seq);
    }
    let mut refs = Vec::new();
    for (rid, seqs) in &by_episode {
        if let Some((ep, _)) = txn.episode(*rid)? {
            refs.extend(seqs.iter().map(|s| wire::EvidenceRef {
                episode: ep.r#ref.clone(),
                seq: *s,
            }));
        }
    }
    Ok((refs, by_episode))
}

/// One rendered line for a session: what it is, how to reopen it, what came from it.
pub fn session_line(s: &SessionInfo) -> String {
    let mut line = format!("- {} ({})", s.name(), for_render(&s.id));
    if let Some(f) = &s.thread.fork_of {
        line.push_str(&format!(", forked from {}", for_render(&f.session)));
    }
    line.push_str(&format!(
        ", started {}, {} memories, {} episodes",
        format_day(s.started_at),
        s.memories,
        s.episodes
    ));
    if let Some(l) = &s.thread.link {
        line.push_str(&format!(", link {}", for_render(l)));
    }
    line
}

/// The `around` and `window` of a `get`: `around` alone gives the default window.
pub fn window_of(around: Option<u32>, window: Option<u32>) -> Result<(BTreeSet<u32>, u32), ApiError> {
    let w = window.unwrap_or(DEFAULT_WINDOW);
    if w > MAX_WINDOW {
        return Err(ApiError::invalid("window", format!("at most {MAX_WINDOW} messages on each side")));
    }
    Ok((around.into_iter().collect(), w))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::enums::Trust;

    fn msg(seq: u32) -> EpisodeMessage {
        EpisodeMessage {
            seq,
            role: "user".into(),
            source: Trust::Person,
            name: None,
            text: format!("m{seq}"),
            memories: vec![],
            injected: false,
        }
    }

    #[test]
    fn a_window_keeps_the_messages_around_each_cited_one() {
        let ms: Vec<_> = (0..20).map(msg).collect();
        let seqs = |k: Vec<EpisodeMessage>| k.iter().map(|m| m.seq).collect::<Vec<_>>();
        assert_eq!(seqs(keep(&ms, &[10].into(), 2)), vec![8, 9, 10, 11, 12]);
        assert_eq!(seqs(keep(&ms, &[0, 19].into(), 1)), vec![0, 1, 18, 19]);
        assert_eq!(keep(&ms, &BTreeSet::new(), 1).len(), 20);
        assert!(window_of(Some(3), Some(51)).is_err());
    }
}
