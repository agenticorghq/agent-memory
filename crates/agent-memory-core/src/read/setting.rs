//! What stands around a memory. "I raised it to 512 MB and deployed again" is kept as it was said, and the problem that
//! this solved stands in the request before it. Whoever has to judge the sentence alone can't know.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::pipeline::listen::parts;
use crate::read::privacy::Privacy;
use crate::read::recall::episodes::preview_chars;
use crate::read::trace::eligible_episode;
use crate::sanitize::for_render;
use crate::storage::{EpisodeEvidenceScope, EpisodeMessage, EpisodeRid, MemRid, Memory, ReadTxn, StoreError};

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
    pub fn has_before(&self) -> bool {
        self.request.is_some() || self.before.is_some()
    }

    /// The memory in its place, for whoever judges or finds it by its meaning.
    pub fn around(&self, text: &str) -> Option<String> {
        let before: Vec<&str> = self.request.iter().map(|r| &r.1).chain(&self.before).map(String::as_str).collect();
        self.has_before().then(|| format!("{} {text}", before.join(" ")))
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
pub(crate) fn asked(answers: &[MemRid], settings: &HashMap<MemRid, Setting>) -> HashMap<MemRid, String> {
    let mut notes = HashMap::new();
    let mut shown: Vec<&str> = Vec::new();
    for rid in answers {
        let Some(request) = settings.get(rid).and_then(|s| s.request.as_ref()).map(|r| r.1.as_str()) else {
            continue;
        };
        if shown.contains(&request) {
            continue;
        }
        shown.push(request);
        notes.insert(*rid, format!("(asked: \"{}\")", for_render(request).replace('"', "'")));
    }
    notes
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
    // Each conversation with the messages that may not be read.
    let mut episodes = BTreeMap::new();
    for e in txn.evidence_of(&rids)? {
        let (messages, hidden) = match episodes.entry(e.episode) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                let messages = eligible_episode(txn, e.episode, scope)?.map(|x| x.1).unwrap_or_default();
                let mut hidden = privacy.hidden_episode_messages(txn, e.episode, &messages)?;
                hidden.extend(messages.iter().filter(|m| !scope.admits_message(m)).map(|m| m.seq));
                entry.insert((messages, hidden))
            }
        };
        if let Some(setting) = setting(texts[&e.memory], messages, hidden, e.episode, e.seq) {
            out.entry(e.memory).or_insert(setting);
        }
    }
    Ok(out)
}

fn setting(quote: &str, messages: &[EpisodeMessage], hidden: &HashSet<u32>, episode: EpisodeRid, seq: u32) -> Option<Setting> {
    let may_read = |m: &&EpisodeMessage| !hidden.contains(&m.seq);
    let said = messages.iter().find(|m| m.seq == seq && !m.is_tool_call()).filter(may_read)?;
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
        // A reply to something that may not be read has no request. The one before that asked for something else.
        let asked = messages.iter().rfind(|m| m.role == "user" && !m.injected && m.seq < seq);
        let request = asked.filter(may_read);
        // Nothing is left of a request that was erased.
        let told = |text: &&str| text.contains(char::is_alphanumeric);
        setting.before = before.filter(told).map(|text| preview_chars(text, PART_CHARS));
        setting.request = request
            .filter(|m| told(&m.text.as_str()))
            .map(|m| (m.seq, preview_chars(&m.text, PART_CHARS)));
    }
    Some(setting)
}
