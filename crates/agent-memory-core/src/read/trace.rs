//! T1 (round 27): opening the source of a memory. `get e-…` reads an episode's messages (with
//! `around` and `window`, the messages around one of them); `get --trace m-…` adds the memory's
//! evidence, the evidence messages with their neighbours, and the session it was learned in;
//! `get --sessions <id>` describes sessions: kind, title, the host's link to reopen the thread,
//! and its fork point. Memory and message text stay data: they render inside the fence.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use agent_memory_proto::time::{format_day, ms_timestamp};
use agent_memory_proto::v1 as wire;

use crate::error::ApiError;
use crate::model::thread::SessionInfo;
use crate::read::privacy::Privacy;
use crate::render::Text;
use crate::sanitize::for_render;
use crate::storage::{Episode, EpisodeEvidenceScope, EpisodeMessage, EpisodeRid, MemRid, Memory, Origin, ReadTxn, StoreError};
use crate::write::authors::told_name;

/// Messages shown on each side of a cited message by default.
pub const DEFAULT_WINDOW: u32 = 3;
/// Messages shown on each side of a memory's evidence with `--trace`.
pub const TRACE_WINDOW: u32 = 2;
/// At most this many messages on each side.
pub const MAX_WINDOW: u32 = 50;
/// The most bytes of one message's text in the rendered answer (the typed answer has it whole).
const RENDER_CUT: usize = 600;

/// The seqs of `messages` within `window` of any of `around` (all when `around` is empty).
fn keep(messages: Vec<EpisodeMessage>, around: &BTreeSet<u32>, window: u32) -> Vec<EpisodeMessage> {
    messages
        .into_iter()
        .filter(|m| around.is_empty() || around.iter().any(|a| m.seq.abs_diff(*a) <= window))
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

/// Loads an evidence episode only when its recording revision and occurrence are visible.
pub fn eligible_episode(
    txn: &dyn ReadTxn,
    rid: EpisodeRid,
    scope: EpisodeEvidenceScope,
) -> Result<Option<(Episode, Vec<EpisodeMessage>)>, StoreError> {
    let Some(known_from) = txn.episode_knowledge_revision(rid)? else {
        return Ok(None);
    };
    Ok(txn
        .historical_episode(rid, scope.knowledge_revision)?
        .filter(|(ep, _)| scope.admits_episode(ep, known_from)))
}

/// Extracted statements need every cited turn because the storage evidence does not distinguish
/// independent citations from turns that jointly support the statement.
pub fn unsupported_memories(
    txn: &dyn ReadTxn,
    memories: &[Memory],
    scope: EpisodeEvidenceScope,
    privacy: &Privacy,
) -> Result<HashSet<MemRid>, StoreError> {
    let derived: Vec<MemRid> = memories
        .iter()
        .filter(|m| m.origin == Origin::Extracted && !m.is_rule())
        .map(|m| m.rid)
        .collect();
    let captured: Vec<MemRid> = memories
        .iter()
        .filter(|m| m.origin == Origin::Capture && !m.is_rule())
        .map(|m| m.rid)
        .collect();
    // Automatically surfaced background reflections remain supported only while
    // their independent evidence is current. Explicit inspection keeps the record.
    let mut unsupported = super::insight::unsupported_insights(txn, memories, scope.effective_at)?;
    if derived.is_empty() && captured.is_empty() {
        return Ok(unsupported);
    }
    let corrections: HashMap<MemRid, _> = memories
        .iter()
        .filter(|m| m.origin == Origin::Extracted && m.supersedes.is_some() && m.valid_at(scope.effective_at))
        .map(|m| (m.rid, m.valid_from))
        .collect();
    let mut citations = HashSet::new();
    let mut eligible = BTreeMap::new();
    // A resumed interval of a raw capture copies its origin as evidence. The
    // original episode-to-memory binding still points at the initial interval.
    let ids: Vec<_> = derived.iter().chain(&captured).copied().collect();
    let evidence = if scope.knowledge_revision == txn.knowledge_revision()? {
        txn.evidence_of(&ids)?
    } else {
        txn.historical_evidence(&ids, scope.knowledge_revision)?
    };
    let linked = if captured.is_empty() {
        vec![]
    } else {
        txn.linked_messages_of(&captured)?
    };
    for e in evidence.into_iter().chain(linked) {
        citations.insert(e.memory);
        let payload = match eligible.entry(e.episode) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                let knowledge = EpisodeEvidenceScope {
                    effective_at: i64::MAX,
                    ..scope
                };
                let payload = if let Some((ep, messages)) = eligible_episode(txn, e.episode, knowledge)? {
                    let hidden = privacy.hidden_episode_messages(txn, e.episode, &messages)?;
                    let seqs: HashSet<_> = messages
                        .iter()
                        .filter(|m| scope.admits_message(m) && !hidden.contains(&m.seq))
                        .map(|m| m.seq)
                        .collect();
                    Some((ep.occurred_at, seqs))
                } else {
                    None
                };
                entry.insert(payload)
            }
        };
        // A later correction can revise belief at T once known at K. Its text can support the
        // corrected assertion here. Episode snippets and trace always enforce occurrence at T.
        if !payload.as_ref().is_some_and(|(at, seqs)| {
            (*at <= scope.effective_at || corrections.get(&e.memory).is_some_and(|from| from < at)) && seqs.contains(&e.seq)
        }) {
            unsupported.insert(e.memory);
        }
    }
    unsupported.extend(derived.into_iter().filter(|rid| !citations.contains(rid)));
    Ok(unsupported)
}

/// An episode loaded with purge detection and privacy filtering applied once.
pub struct VisibleEpisode {
    pub ep: Episode,
    pub messages: Vec<EpisodeMessage>,
    pub purged: bool,
}

/// Loads an episode, checks purge state, and applies privacy/scope message filtering.
/// Returns `Ok(None)` when the episode does not exist, is outside `scope`, or when a non-empty
/// episode has every message hidden by `privacy`.
pub fn load_visible_episode(
    txn: &dyn ReadTxn,
    rid: EpisodeRid,
    scope: Option<EpisodeEvidenceScope>,
    privacy: &Privacy,
) -> Result<Option<VisibleEpisode>, StoreError> {
    let payload = match scope {
        Some(scope) => eligible_episode(txn, rid, scope)?,
        None => txn.episode(rid)?,
    };
    let Some((ep, mut messages)) = payload else {
        return Ok(None);
    };
    let raw_len = messages.len();
    let purged = (scope.is_none() && txn.episode_knowledge_revision(rid)?.is_none()) || (raw_len == 0 && ep.bytes > 0);
    if purged {
        return Ok(Some(VisibleEpisode {
            ep,
            messages: Vec::new(),
            purged: true,
        }));
    }
    let hidden = privacy.hidden_episode_messages(txn, rid, &messages)?;
    messages.retain(|m| !hidden.contains(&m.seq) && scope.is_none_or(|s| s.admits_message(m)));
    if raw_len > 0 && messages.is_empty() {
        return Ok(None);
    }
    Ok(Some(VisibleEpisode {
        ep,
        messages,
        purged: false,
    }))
}

/// Builds a `wire::Episode` envelope with privacy-filtered session/trajectory fields.
pub fn episode_wire(
    ep: &Episode,
    privacy: &Privacy,
    purged: bool,
    total_messages: u32,
    messages: Vec<wire::EpisodeMessage>,
) -> wire::Episode {
    wire::Episode {
        id: ep.id.hyphenated(),
        r#ref: ep.r#ref.clone(),
        session: ep.session.as_ref().filter(|s| !privacy.hides_text(s)).cloned(),
        trajectory: ep.trajectory.as_ref().filter(|s| !privacy.hides_text(s)).cloned(),
        occurred_at: Some(ms_timestamp(ep.occurred_at)),
        state: ep.state.word().to_string(),
        messages,
        purged,
        total_messages,
        sketch: None,
    }
}

/// Renders an already-loaded [`VisibleEpisode`] into its wire form and rendered lines.
pub fn episode_out_from_visible(
    txn: &dyn ReadTxn,
    visible: VisibleEpisode,
    around: &BTreeSet<u32>,
    window: u32,
    scope: Option<EpisodeEvidenceScope>,
    privacy: &Privacy,
    text: &mut Text,
) -> Result<Option<(wire::Episode, Episode)>, StoreError> {
    let VisibleEpisode { ep, messages, purged } = visible;
    if purged {
        let w = episode_wire(&ep, privacy, true, 0, Vec::new());
        return Ok(Some((w, ep)));
    }
    if scope.is_some() && !messages.iter().any(|m| around.contains(&m.seq)) {
        return Ok(None);
    }
    let total = messages.len() as u32;
    let kept = keep(messages, around, window);
    let authors: BTreeMap<u32, _> = txn.message_authors(ep.rid)?.into_iter().collect();
    let author_nodes: BTreeMap<_, _> = txn
        .nodes(&authors.values().copied().collect::<Vec<_>>())?
        .into_iter()
        .map(|n| (n.rid, n))
        .collect();
    let mut out = Vec::with_capacity(kept.len());
    let when = format_day(ep.occurred_at);
    for m in &kept {
        let author = authors
            .get(&m.seq)
            .and_then(|r| author_nodes.get(r))
            .filter(|n| !privacy.hides_text(&n.name) && scope.is_none_or(|s| n.created_at <= s.effective_at));
        let who = author
            .map(|n| n.name.clone())
            .or_else(|| told_name(m))
            .map_or_else(|| m.role.clone(), |n| for_render(&n));
        let mark = if around.contains(&m.seq) { "*" } else { " " };
        let injected = if m.injected { " (injected)" } else { "" };
        text.line(
            if scope.is_some() { "EVIDENCE" } else { "EPISODES" },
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
    let w = episode_wire(&ep, privacy, false, total, out);
    Ok(Some((w, ep)))
}

/// An episode's wire form with the messages kept, and its rendered lines.
pub fn episode_out(
    txn: &dyn ReadTxn,
    rid: EpisodeRid,
    around: &BTreeSet<u32>,
    window: u32,
    scope: Option<EpisodeEvidenceScope>,
    privacy: &Privacy,
    text: &mut Text,
) -> Result<Option<(wire::Episode, Episode)>, StoreError> {
    let Some(visible) = load_visible_episode(txn, rid, scope, privacy)? else {
        return Ok(None);
    };
    episode_out_from_visible(txn, visible, around, window, scope, privacy, text)
}

/// The cited seqs of each episode.
pub type Cited = BTreeMap<EpisodeRid, BTreeSet<u32>>;

/// The evidence of a memory as wire refs, and the cited seqs by episode.
pub fn evidence(
    txn: &dyn ReadTxn,
    m: &Memory,
    scope: EpisodeEvidenceScope,
    privacy: &Privacy,
) -> Result<(Vec<wire::EvidenceRef>, Cited), StoreError> {
    let mut by_episode: BTreeMap<EpisodeRid, BTreeSet<u32>> = BTreeMap::new();
    let evidence = if scope.knowledge_revision == txn.knowledge_revision()? {
        txn.evidence_of(&[m.rid])?
    } else {
        txn.historical_evidence(&[m.rid], scope.knowledge_revision)?
    };
    for e in evidence {
        by_episode.entry(e.episode).or_default().insert(e.seq);
    }
    let mut refs = Vec::new();
    let mut admitted = Cited::new();
    for (rid, mut seqs) in by_episode {
        let Some((ep, messages)) = eligible_episode(txn, rid, scope)? else {
            continue;
        };
        let hidden = privacy.hidden_episode_messages(txn, rid, &messages)?;
        seqs.retain(|s| !hidden.contains(s) && messages.iter().any(|m| m.seq == *s && scope.admits_message(m)));
        if seqs.is_empty() {
            continue;
        }
        refs.extend(seqs.iter().map(|s| wire::EvidenceRef {
            episode: ep.r#ref.clone(),
            seq: *s,
        }));
        admitted.insert(rid, seqs);
    }
    Ok((refs, admitted))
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
        assert_eq!(seqs(keep(ms.clone(), &[10].into(), 2)), vec![8, 9, 10, 11, 12]);
        assert_eq!(seqs(keep(ms.clone(), &[0, 19].into(), 1)), vec![0, 1, 18, 19]);
        assert_eq!(keep(ms, &BTreeSet::new(), 1).len(), 20);
        assert!(window_of(Some(3), Some(51)).is_err());
    }
}
