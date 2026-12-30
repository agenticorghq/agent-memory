//! The episode generator `E` (recall §3.1, §10): the query's terms against the messages of
//! captured episodes, messages authored by a seed person or agent boosted ×1.5, the 10 best, kept
//! apart from the fusion: the packer gives them their own share of the budget (at most 30 % of what
//! the never-dropped parts and the answer leave, in snippets of at most 300 bytes) as EVIDENCE.
//!
//! Candidate pooling balances across block types (`Text`, `ToolUse`, `ToolResult`) so verbose
//! compiler or test logs in `tool_result` cannot drown out user/assistant prose.

use std::collections::BTreeMap;
use std::ops::Range;

use agent_memory_proto::time::{format_day, ms_timestamp};
use agent_memory_proto::v1 as wire;

use crate::read::lexical::{query_terms, Term};
use crate::read::{privacy::Privacy, trace};
use crate::sanitize::for_render;
use crate::storage::*;
use crate::write::authors::told_name;

/// Hits the generator keeps.
pub const GENERATOR: u32 = 10;
/// Among this many of the best hits is one of a person's or the agent's own words, if there is any.
const BEST: usize = 3;
/// Compact `--oneline` snippets packed so agents can scan 8+ hits cheaply.
pub const MAX_SNIPPETS_ONELINE: usize = 8;
/// The bytes of one snippet.
pub const SNIPPET_BYTES: usize = 300;
/// A message with this many bytes more than the query says more than a question that asks for the same.
const SAME_QUESTION_BYTES: usize = 200;
/// Opening preview length (in chars) for `--oneline` and framing turns.
pub const ONELINE_PREVIEW_CHARS: usize = 120;
/// The share of the remaining budget EVIDENCE may take. A message that answers may take more.
pub const BUDGET_SHARE: f64 = 0.3;

/// First-pass candidate caps per block type within [`GENERATOR`] = 10.
const CAP_TEXT: usize = 6;
const CAP_TOOL_USE: usize = 2;
const CAP_TOOL_RESULT: usize = 2;

/// Coarse block/message type of an episode turn for candidate pool balancing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BlockType {
    Text,
    ToolUse,
    ToolResult,
}

/// Classifies an episode message into `Text` (user/assistant/system prose), `ToolUse`, or
/// `ToolResult`.
pub fn classify_message(m: &EpisodeMessage) -> BlockType {
    if m.role == "tool" {
        BlockType::ToolResult
    } else if m.is_tool_call() || (m.role == "assistant" && m.name.is_some()) {
        BlockType::ToolUse
    } else {
        BlockType::Text
    }
}

/// One framing turn around an episode hit (opening user prompt, assistant final answer, or next
/// user prompt).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FramingTurn {
    pub role: String,
    pub label: &'static str,
    pub seq: u32,
    pub text: String,
}

impl FramingTurn {
    pub fn to_wire(&self) -> wire::FramingTurn {
        wire::FramingTurn {
            role: self.role.clone(),
            label: self.label.to_string(),
            seq: self.seq,
            text: self.text.clone(),
        }
    }
}

/// One message found, ready to render.
#[derive(Debug, Clone, PartialEq)]
pub struct Snippet {
    pub hit: EpisodeHit,
    pub author_ref: Option<String>,
    pub author_name: Option<String>,
    /// At most [`SNIPPET_BYTES`] around the best match.
    pub text: String,
    /// Framing turns (opening user prompt, assistant final answer, next user prompt) around `hit.seq`.
    pub framing: Vec<FramingTurn>,
    /// What the assistant said until the user wrote again, for a message that [`may_repeat`] the query: its last text, at most
    /// [`SNIPPET_BYTES`] around the best match, and those before it that fit in as well. Read by the verifier, not returned.
    pub reply: Option<String>,
    /// The start of the message with what is over in it marked, for a compact line.
    pub preview: Option<String>,
}

/// Whether a message is short enough to do nothing but ask what the query asks.
pub(super) fn may_repeat(query: &str, message: &str) -> bool {
    message.len() <= query.len() + SAME_QUESTION_BYTES
}

/// Flattens whitespace and truncates `text` to at most `max_chars` Unicode scalar values.
pub fn preview_chars(text: &str, max_chars: usize) -> String {
    let flat: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = flat.chars();
    let taken: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{taken}...")
    } else {
        taken
    }
}

impl Snippet {
    /// The message it comes from.
    pub fn place(&self) -> (EpisodeRid, u32) {
        (self.hit.episode, self.hit.seq)
    }

    /// `- e-1c2d3e4f5a 2026-11-21 Alice_Martin: "never deploy billing on Fridays" (get e-1c2d3e4f5a --around 2)`.
    pub fn line(&self) -> String {
        let who = self
            .author_name
            .as_deref()
            .map(|n| format!(" {}", for_render(n)))
            .unwrap_or_default();
        format!(
            "- {} {}{who}: \"{}\" (get {} --around {})",
            self.hit.episode_ref,
            format_day(self.hit.at),
            for_render(&self.text).replace('"', "'"),
            self.hit.episode_ref,
            self.hit.seq,
        )
    }

    /// Compact single-line representation for `--oneline` recall scanning.
    pub fn oneline(&self) -> String {
        let who = self
            .author_name
            .as_deref()
            .map(|n| format!(" {}", for_render(n)))
            .unwrap_or_default();
        let preview = self
            .preview
            .clone()
            .unwrap_or_else(|| preview_chars(&self.hit.text, ONELINE_PREVIEW_CHARS));
        format!(
            "- {} #{} {}{who} [get {} --around {}] \"{}\"",
            self.hit.episode_ref,
            self.hit.seq,
            format_day(self.hit.at),
            self.hit.episode_ref,
            self.hit.seq,
            for_render(&preview).replace('"', "'"),
        )
    }

    /// Formats one framing turn line for rendered `EVIDENCE` output.
    pub fn format_framing_line(&self, f: &FramingTurn) -> String {
        format!(
            "  {} {} #{} (get {} --around {}): \"{}\"",
            f.label,
            self.hit.episode_ref,
            f.seq,
            self.hit.episode_ref,
            f.seq,
            for_render(&f.text).replace('"', "'"),
        )
    }

    pub fn to_wire(&self) -> wire::EvidenceSnippet {
        wire::EvidenceSnippet {
            episode: self.hit.episode_ref.clone(),
            seq: self.hit.seq,
            author: self.author_ref.clone(),
            at: Some(ms_timestamp(self.hit.at)),
            score: self.hit.score as f32,
            text: self.text.clone(),
            framing: self.framing.iter().map(FramingTurn::to_wire).collect(),
        }
    }
}

/// Extracts up to three framing turns around `hit_seq` from the episode's eligible messages:
/// opening user prompt, assistant final answer of that exchange, and next user prompt.
/// Excludes `hit_seq` itself so the hit is never duplicated.
pub fn extract_framing(messages: &[EpisodeMessage], hit_seq: u32) -> Vec<FramingTurn> {
    let mut out = Vec::new();
    let is_user = |m: &EpisodeMessage| m.role == "user";
    let is_assistant_prose = |m: &EpisodeMessage| m.role == "assistant" && classify_message(m) == BlockType::Text;

    // Opening user prompt: nearest user turn at or before hit_seq.
    let opening = messages.iter().rfind(|m| is_user(m) && m.seq <= hit_seq);
    let opening_seq = opening.map(|m| m.seq);
    if let Some(u) = opening {
        if u.seq != hit_seq {
            out.push(FramingTurn {
                role: u.role.clone(),
                label: "prompt",
                seq: u.seq,
                text: preview_chars(&u.text, ONELINE_PREVIEW_CHARS),
            });
        }
    }

    // Next user prompt: first user turn strictly after hit_seq.
    let next_user = messages.iter().find(|m| is_user(m) && m.seq > hit_seq);
    let exchange_end = next_user.map_or(u32::MAX, |m| m.seq);
    let exchange_start = opening_seq.unwrap_or(0);

    // Assistant final answer: last assistant prose turn within [exchange_start, exchange_end).
    let answer = messages
        .iter()
        .rfind(|m| is_assistant_prose(m) && m.seq >= exchange_start && m.seq < exchange_end)
        .or_else(|| {
            messages
                .iter()
                .rfind(|m| m.role == "assistant" && m.seq >= exchange_start && m.seq < exchange_end)
        });
    if let Some(a) = answer {
        if a.seq != hit_seq && Some(a.seq) != opening_seq {
            out.push(FramingTurn {
                role: a.role.clone(),
                label: "answer",
                seq: a.seq,
                text: preview_chars(&a.text, ONELINE_PREVIEW_CHARS),
            });
        }
    }

    if let Some(nu) = next_user {
        if nu.seq != hit_seq && !out.iter().any(|f| f.seq == nu.seq) {
            out.push(FramingTurn {
                role: nu.role.clone(),
                label: "next",
                seq: nu.seq,
                text: preview_chars(&nu.text, ONELINE_PREVIEW_CHARS),
            });
        }
    }
    out
}

/// [`Snippet::reply`] to the message `seq`.
fn reply_to(seq: u32, messages: &[EpisodeMessage], terms: &[Term]) -> Option<String> {
    let after = messages.iter().filter(|m| m.seq > seq).take_while(|m| m.role != "user");
    let said: Vec<&EpisodeMessage> = after
        .filter(|m| m.role == "assistant" && classify_message(m) == BlockType::Text)
        .collect();
    let mut texts = said.iter().rev().map(|m| snippet_of(&m.text, terms, SNIPPET_BYTES));
    let mut reply = texts.next()?;
    for text in texts {
        if text.len() + reply.len() >= SNIPPET_BYTES {
            break;
        }
        reply = format!("{text} {reply}");
    }
    Some(reply)
}

/// Balances candidate episode hits across block types so verbose `tool_result` / `tool_use`
/// blocks cannot drown out `Text` prose while preserving BM25 relevance order within per-type
/// caps. A top-scoring `ToolResult` is never unconditionally evicted from the 3 best, and
/// whenever any `Text` candidate matched, at least one `Text` hit is guaranteed in the top
/// `BEST`.
fn balance_candidates<T>(items: Vec<(BlockType, T)>, limit: usize) -> Vec<T> {
    if items.len() <= 1 || limit == 0 {
        return items.into_iter().take(limit).map(|(_, x)| x).collect();
    }

    // First pass: enforce per-type caps in exact BM25 order; excess hits go to overflow backfill.
    let mut text_n = 0usize;
    let mut use_n = 0usize;
    let mut res_n = 0usize;
    let mut capped: Vec<(BlockType, T)> = Vec::with_capacity(items.len().min(limit));
    let mut overflow: Vec<(BlockType, T)> = Vec::new();
    for (kind, item) in items {
        let take = match kind {
            BlockType::Text if text_n < CAP_TEXT => {
                text_n += 1;
                true
            }
            BlockType::ToolUse if use_n < CAP_TOOL_USE => {
                use_n += 1;
                true
            }
            BlockType::ToolResult if res_n < CAP_TOOL_RESULT => {
                res_n += 1;
                true
            }
            _ => false,
        };
        if take {
            capped.push((kind, item));
        } else {
            overflow.push((kind, item));
        }
    }

    // Guarantee at least one `Text` hit appears in the top `BEST` when any `Text` matched,
    // without displacing the #1/#2 highest-scoring non-text hits ahead of it.
    let top_window = BEST.min(limit).min(capped.len());
    if top_window >= 2 && !capped[..top_window].iter().any(|(k, _)| *k == BlockType::Text) {
        if let Some(pos) = capped.iter().position(|(k, _)| *k == BlockType::Text) {
            let best_text = capped.remove(pos);
            capped.insert(top_window - 1, best_text);
        }
    }

    // Second pass backfill: if any cap went unused, fill remaining slots with overflow in BM25 order.
    let mut selected: Vec<T> = capped.into_iter().take(limit).map(|(_, x)| x).collect();
    for (_, item) in overflow {
        if selected.len() >= limit {
            break;
        }
        selected.push(item);
    }
    selected
}

/// At most `max` bytes of `text` around the first query term it contains, on character
/// boundaries, with `...` where it is cut.
pub fn snippet_of(text: &str, terms: &[Term], max: usize) -> String {
    let flat: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let Range { start, end } = window(&flat, terms, max);
    format!(
        "{}{}{}",
        if start > 0 { "..." } else { "" },
        &flat[start..end],
        if end < flat.len() { "..." } else { "" }
    )
}

/// The part of a flattened text that [`snippet_of`] shows.
pub(super) fn window(flat: &str, terms: &[Term], max: usize) -> Range<usize> {
    if flat.len() <= max {
        return 0..flat.len();
    }
    let lower = flat.to_lowercase();
    let at = terms
        .iter()
        .filter_map(|t| lower.find(&t.token.to_lowercase()))
        .min()
        .filter(|i| flat.is_char_boundary(*i))
        .unwrap_or(0);
    let mut start = at.saturating_sub(max / 3);
    while !flat.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = (start + max).min(flat.len());
    while !flat.is_char_boundary(end) {
        end -= 1;
    }
    start..end
}

/// The generator: up to [`GENERATOR`] snippets, best first. `seeds` are the nodes whose messages
/// are boosted (explicit, spotted and touched entities).
pub fn generate(
    txn: &dyn ReadTxn,
    query: &str,
    seeds: &[NodeRid],
    scope: EpisodeEvidenceScope,
    privacy: &Privacy,
) -> Result<(Vec<Snippet>, bool), StoreError> {
    let (snippets, exhausted, _) = with_speakers(txn, query, seeds, scope, privacy)?;
    Ok((snippets, exhausted))
}

/// Aligned with generator order until the verifier selects its witnesses.
/// A declared role does not authenticate a person. Keep role hints private.
#[derive(Default)]
pub(super) struct Speakers {
    pub first_person: [bool; GENERATOR as usize],
    pub reviewable: [bool; GENERATOR as usize],
}

pub(super) fn with_speakers(
    txn: &dyn ReadTxn,
    query: &str,
    seeds: &[NodeRid],
    scope: EpisodeEvidenceScope,
    privacy: &Privacy,
) -> Result<(Vec<Snippet>, bool, Speakers), StoreError> {
    let mut users = Speakers::default();
    let terms = query_terms(query);
    if terms.is_empty() {
        return Ok((vec![], false, users));
    }
    let q = LexQuery {
        index: LexIndex::Memories,
        terms: terms.iter().map(|t| t.token.clone()).collect(),
        shape: LexShape::Ranked,
        exclude_rules: true,
    };
    // Over-fetch so per-block-type balancing can see prose candidates behind bulky tool logs.
    let window = if privacy.is_empty() { GENERATOR * 4 } else { GENERATOR * 8 };
    let (candidates, exhausted) = txn.lexical_episode_evidence(&q, seeds, window, scope)?;
    let filled_window = candidates.len() == window as usize;
    let mut episodes = BTreeMap::new();
    struct EligibleHit {
        hit: EpisodeHit,
        /// The name that came with a person's message.
        name: Option<String>,
        first_person: bool,
        reviewable: bool,
        framing: Vec<FramingTurn>,
    }
    let mut pool: Vec<(BlockType, EligibleHit)> = Vec::new();
    for mut hit in candidates {
        let payload = match episodes.entry(hit.episode) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                let mut payload = trace::eligible_episode(txn, hit.episode, scope)?;
                if let Some((_, messages)) = &mut payload {
                    let hidden = privacy.hidden_episode_messages(txn, hit.episode, messages)?;
                    messages.retain(|m| scope.admits_message(m) && !hidden.contains(&m.seq));
                }
                entry.insert(payload)
            }
        };
        let Some((ep, messages)) = payload else {
            continue;
        };
        let Some(message) = messages.iter().find(|m| m.seq == hit.seq) else {
            continue;
        };
        if hit.author.is_some_and(|node| privacy.hides_node(node)) {
            continue;
        }
        hit.episode_ref.clone_from(&ep.r#ref);
        hit.at = ep.occurred_at;
        hit.text.clone_from(&message.text);
        let user = message.role == "user" && message.source != crate::model::enums::Trust::External;
        let first_person = user && hit.author.is_none();
        // A permitted tool result can support a lookup. It cannot
        // speak for a user, even when it contains first-person text.
        let reviewable = user || (message.role == "tool" && hit.author.is_none());
        let block_type = classify_message(message);
        let framing = extract_framing(messages, hit.seq);
        pool.push((
            block_type,
            EligibleHit {
                hit,
                name: told_name(message).filter(|_| user),
                first_person,
                reviewable,
                framing,
            },
        ));
    }
    let selected = balance_candidates(pool, GENERATOR as usize);
    let exhausted = (exhausted || filled_window) && selected.len() < GENERATOR as usize;
    let mut authors: Vec<NodeRid> = selected.iter().filter_map(|h| h.hit.author).collect();
    authors.sort();
    authors.dedup();
    let nodes = txn.nodes(&authors)?;
    let mut snippets = Vec::with_capacity(selected.len());
    for (idx, item) in selected.into_iter().enumerate() {
        users.first_person[idx] = item.first_person;
        users.reviewable[idx] = item.reviewable;
        let node = item.hit.author.and_then(|a| {
            nodes
                .iter()
                .find(|n| n.rid == a && n.created_at <= scope.effective_at && !privacy.hides_text(&n.name))
        });
        let talk = episodes.get(&item.hit.episode).and_then(Option::as_ref);
        let reply = talk
            .filter(|_| may_repeat(query, &item.hit.text))
            .and_then(|(_, messages)| reply_to(item.hit.seq, messages, &terms));
        snippets.push(Snippet {
            author_ref: node.map(|n| n.r#ref.clone()),
            author_name: node.map(|n| n.name.clone()).or(item.name),
            text: snippet_of(&item.hit.text, &terms, SNIPPET_BYTES),
            reply,
            hit: item.hit,
            framing: item.framing,
            preview: None,
        });
    }
    Ok((snippets, exhausted, users))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::enums::Trust;

    fn msg(seq: u32, role: &str, text: &str) -> EpisodeMessage {
        EpisodeMessage {
            seq,
            role: role.into(),
            source: if role == "tool" { Trust::External } else { Trust::Person },
            name: None,
            text: text.into(),
            memories: vec![],
            injected: false,
        }
    }

    #[test]
    fn a_snippet_is_cut_around_the_first_match_on_character_boundaries() {
        let text = format!("{} the canary failed on friday {}", "é".repeat(200), "ü".repeat(200));
        let terms = query_terms("canary");
        let s = snippet_of(&text, &terms, SNIPPET_BYTES);
        assert!(s.len() <= SNIPPET_BYTES + 6, "{}", s.len());
        assert!(s.contains("canary") && s.starts_with("...") && s.ends_with("..."));
        assert_eq!(snippet_of("short  text\nhere", &terms, SNIPPET_BYTES), "short text here");
    }

    #[test]
    fn a_reply_is_all_that_the_assistant_said_if_it_is_short() {
        let mut talk = vec![
            msg(0, "user", "Where did Tomasz park?"),
            msg(1, "assistant", "On Canal Street."),
            msg(2, "assistant", "[tool_use Bash] {}"),
            msg(3, "assistant", "He didn't say which side."),
            msg(4, "user", "Thanks!"),
            msg(5, "assistant", "You're welcome."),
        ];
        let reply = |seq, talk: &[EpisodeMessage]| reply_to(seq, talk, &query_terms("Tomasz"));
        assert_eq!(reply(0, &talk).unwrap(), "On Canal Street. He didn't say which side.");
        assert_eq!(reply(4, &talk).unwrap(), "You're welcome.");
        assert_eq!(reply(5, &talk), None);
        talk[1].text = "I looked through all the letters. ".repeat(9);
        assert_eq!(reply(0, &talk).unwrap(), "He didn't say which side.");
    }

    #[test]
    fn classifies_text_tool_use_and_tool_result() {
        assert_eq!(classify_message(&msg(0, "user", "hello")), BlockType::Text);
        assert_eq!(classify_message(&msg(1, "assistant", "sure")), BlockType::Text);
        assert_eq!(
            classify_message(&msg(2, "assistant", "[tool_use Bash] {\"command\":\"cargo test\"}")),
            BlockType::ToolUse
        );
        let mut named = msg(3, "assistant", "running check");
        named.name = Some("Bash".into());
        assert_eq!(classify_message(&named), BlockType::ToolUse);
        assert_eq!(
            classify_message(&msg(4, "tool", "error[E0308]: mismatched types")),
            BlockType::ToolResult
        );
    }

    #[test]
    fn balances_mixed_block_types_so_tool_results_cannot_drown_out_prose() {
        let mut items: Vec<(BlockType, &str)> = Vec::new();
        for i in 0..12 {
            items.push((BlockType::ToolResult, if i == 0 { "tr0" } else { "tr" }));
        }
        items.push((BlockType::ToolUse, "tu0"));
        items.push((BlockType::Text, "prose0"));
        items.push((BlockType::Text, "prose1"));
        let out = balance_candidates(items, 10);
        assert_eq!(out.len(), 10);
        // Prose must appear within BEST = 3 even when 12 tool_result logs outscored it,
        // while keeping the #1 tool_result hit in top 3.
        assert!(out[..BEST].contains(&"prose0"), "{out:?}");
        assert!(out[..BEST].contains(&"tr0"), "{out:?}");
        assert!(out[..5].contains(&"tu0"), "{out:?}");
        assert!(out[..5].contains(&"prose1"), "{out:?}");
    }

    #[test]
    fn top_scoring_tool_result_is_not_evicted_from_top_three_snippets() {
        let items = vec![
            (BlockType::ToolResult, "tr_top"),
            (BlockType::Text, "prose0"),
            (BlockType::Text, "prose1"),
            (BlockType::ToolUse, "tu0"),
        ];
        let out = balance_candidates(items, 10);
        assert_eq!(&out[..BEST], &["tr_top", "prose0", "prose1"]);
    }

    #[test]
    fn balances_tool_use_and_tool_result_even_without_text() {
        let items = vec![
            (BlockType::ToolResult, "tr0"),
            (BlockType::ToolResult, "tr1"),
            (BlockType::ToolResult, "tr2"),
            (BlockType::ToolResult, "tr3"),
            (BlockType::ToolUse, "tu0"),
        ];
        let out = balance_candidates(items, 4);
        assert_eq!(out, vec!["tr0", "tr1", "tu0", "tr2"]);
    }

    #[test]
    fn extracts_exchange_framing_without_duplicating_the_hit() {
        let msgs = vec![
            msg(0, "user", "Why did the billing test fail?"),
            msg(1, "assistant", "[tool_use Bash] {\"command\":\"cargo test\"}"),
            msg(2, "tool", "test billing::rounding ... FAILED"),
            msg(3, "assistant", "Rounding used floor instead of half-even."),
            msg(4, "user", "Please fix it and rerun."),
        ];
        let framing = extract_framing(&msgs, 2);
        assert_eq!(framing.len(), 3);
        assert_eq!((framing[0].label, framing[0].seq), ("prompt", 0));
        assert_eq!((framing[1].label, framing[1].seq), ("answer", 3));
        assert_eq!((framing[2].label, framing[2].seq), ("next", 4));

        // When the hit itself is the opening prompt, it is not duplicated as prompt.
        let framing0 = extract_framing(&msgs, 0);
        assert_eq!(
            framing0.iter().map(|f| (f.label, f.seq)).collect::<Vec<_>>(),
            vec![("answer", 3), ("next", 4)]
        );
    }
}
