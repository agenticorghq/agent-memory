//! What stands around a memory. "I raised it to 512 MB and deployed again" is kept as it was said, and the problem that
//! this solved stands in the request before it. Whoever has to judge the sentence alone can't know.

use std::collections::{BTreeMap, HashMap};

use agent_memory_proto::time::format_day;

use crate::pipeline::listen::parts;
use crate::read::privacy::Privacy;
use crate::read::recall::episodes::preview_chars;
use crate::read::trace::eligible_episode;
use crate::sanitize::for_render;
use crate::storage::{EpisodeEvidenceScope, EpisodeMessage, EpisodeRid, MemRid, Memory, MemoryFilter, ReadTxn, StoreError, TimeSel};

/// The most of a request, and of the sentence before, that is read along.
const PART_CHARS: usize = 200;

/// Where a memory was said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Setting {
    episode: EpisodeRid,
    seq: u32,
    /// The message that the assistant replied to, if the assistant said it.
    request: Option<(u32, String)>,
    /// The sentence before it in the same message.
    before: Option<String>,
}

impl Setting {
    /// The memory in its place, for whoever judges or finds it by its meaning.
    pub fn around(&self, text: &str) -> Option<String> {
        let before: Vec<&str> = self.request.iter().map(|r| &r.1).chain(&self.before).map(String::as_str).collect();
        (!before.is_empty()).then(|| format!("{} {text}", before.join(" ")))
    }

    fn replies_to(&self, other: &Self) -> bool {
        self.episode == other.episode
            && self
                .request
                .as_ref()
                .is_some_and(|r| r.0 == other.seq || other.request.as_ref() == Some(r))
    }
}

/// Whether both come from one request and the reply to it. Then they are parts of one answer, not two to choose from.
pub(crate) fn one_exchange(settings: &HashMap<MemRid, Setting>, a: MemRid, b: MemRid) -> bool {
    matches!((settings.get(&a), settings.get(&b)), (Some(x), Some(y)) if x.replies_to(y) || y.replies_to(x))
}

/// Shows a reader what the answers were about: `(asked: "The checkout page returns a 502")`, once for each request.
/// The one that answers with what it [`replaced`] says that too.
pub(crate) fn note<'a>(
    answers: &[MemRid],
    settings: &'a HashMap<MemRid, Setting>,
    replaced: Option<(MemRid, String)>,
    notes: &mut HashMap<MemRid, String>,
) {
    let mut add = |rid: MemRid, note: String| {
        let n = notes.entry(rid).or_default();
        *n = if n.is_empty() { note } else { format!("{note} {n}") };
    };
    if let Some((rid, older)) = replaced {
        add(rid, older);
    }
    let mut shown: Vec<&'a str> = Vec::new();
    for rid in answers {
        let Some(request) = settings.get(rid).and_then(|s| s.request.as_ref()).map(|r| r.1.as_str()) else {
            continue;
        };
        if shown.contains(&request) {
            continue;
        }
        shown.push(request);
        add(*rid, format!("(asked: \"{}\")", for_render(request).replace('"', "'")));
    }
}

/// What each of these memories replaced: `(before 2031-07-01: The office is in Lisbon.)`. "Where was the office before
/// Porto?" has no answer in "The office is in Porto now", and the closed memory isn't searched.
pub(crate) fn replaced(
    txn: &dyn ReadTxn,
    memories: &[&Memory],
    filter: &MemoryFilter,
    privacy: &Privacy,
) -> Result<HashMap<MemRid, String>, StoreError> {
    let older: Vec<MemRid> = memories.iter().filter_map(|m| m.supersedes).collect();
    if older.is_empty() {
        return Ok(HashMap::new());
    }
    let any_time = MemoryFilter {
        at: TimeSel::Any,
        ..filter.clone()
    };
    let hidden = privacy.hidden_memories(txn, &older)?;
    let older: HashMap<MemRid, Memory> = txn
        .memories(&older)?
        .into_iter()
        .filter(|m| any_time.admits(m) && !m.is_rule() && !hidden.contains(&m.rid) && !privacy.hides_text(&m.text))
        .map(|m| (m.rid, m))
        .collect();
    let told = memories.iter().filter_map(|m| {
        let old = older.get(&m.supersedes?)?;
        let text = for_render(&preview_chars(&old.text, PART_CHARS));
        Some((m.rid, format!("(before {}: {text})", format_day(old.valid_to?))))
    });
    Ok(told.collect())
}

/// Where each of these memories was said. What stood before is only given for the assistant's words: what people say
/// about themselves stands alone more often, and nobody has to have asked for it.
pub(crate) fn settings(
    txn: &dyn ReadTxn,
    memories: &[&Memory],
    scope: EpisodeEvidenceScope,
    privacy: &Privacy,
) -> Result<HashMap<MemRid, Setting>, StoreError> {
    let texts: HashMap<MemRid, &str> = memories.iter().filter(|m| !m.is_rule()).map(|m| (m.rid, m.text.as_str())).collect();
    let mut out = HashMap::new();
    if texts.is_empty() {
        return Ok(out);
    }
    let rids: Vec<MemRid> = texts.keys().copied().collect();
    let mut episodes = BTreeMap::new();
    for e in txn.evidence_of(&rids)? {
        let messages = match episodes.entry(e.episode) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                let mut messages = eligible_episode(txn, e.episode, scope)?.map(|x| x.1).unwrap_or_default();
                let hidden = privacy.hidden_episode_messages(txn, e.episode, &messages)?;
                messages.retain(|m| scope.admits_message(m) && !hidden.contains(&m.seq));
                entry.insert(messages)
            }
        };
        if let Some(setting) = setting(texts[&e.memory], messages, e.episode, e.seq) {
            out.entry(e.memory).or_insert(setting);
        }
    }
    Ok(out)
}

fn setting(quote: &str, messages: &[EpisodeMessage], episode: EpisodeRid, seq: u32) -> Option<Setting> {
    let said = messages.iter().find(|m| m.seq == seq && !m.is_tool_call())?;
    let mut setting = Setting {
        episode,
        seq,
        request: None,
        before: None,
    };
    if said.role == "assistant" {
        let sentences = parts(&said.text);
        let first = sentences.iter().position(|part| quote.contains(&said.text[part.clone()]))?;
        let before = first.checked_sub(1).map(|i| &said.text[sentences[i].clone()]);
        let request = messages.iter().rfind(|m| m.role == "user" && m.seq < seq);
        setting.before = before.map(|text| preview_chars(text, PART_CHARS));
        setting.request = request.map(|m| (m.seq, preview_chars(&m.text, PART_CHARS)));
    }
    Some(setting)
}
