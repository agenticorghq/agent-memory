//! Candidate generation from assertion versions in the read transaction's knowledge snapshot.

use std::collections::HashSet;

use crate::model::enums::Kind;
use crate::model::lexical::{bm25, row_frequencies, LexIndex, LexStats};
use crate::read::lexical::{query_terms, LexResult};
use crate::read::{privacy::Privacy, trace};
use crate::storage::*;

const HISTORY_SCAN: u32 = 4096;
const HISTORY_PAGE: u32 = 256;

pub(super) fn search(
    txn: &dyn ReadTxn,
    filter: &MemoryFilter,
    scope: EpisodeEvidenceScope,
    query: &str,
    subjects: &mut Subjects,
    kinds: &[Kind],
    limit: usize,
) -> Result<LexResult, StoreError> {
    let terms = query_terms(query);
    if terms.is_empty() && subjects.keys.is_empty() && subjects.pins.is_empty() {
        return Ok(LexResult::default());
    }

    let privacy = Privacy::load(txn)?;
    let stems: Vec<_> = terms.iter().map(|t| t.stem.clone()).collect();
    let mut docs = vec![0; stems.len()];
    let mut stats = LexStats::default();
    let mut candidates = Vec::new();
    let mut through = MemRid(u64::MAX);
    let mut scanned = 0;
    let mut windowed = false;
    while scanned < HISTORY_SCAN {
        let rows = txn.historical_memories(scope.knowledge_revision, filter, through, HISTORY_PAGE)?;
        let n = rows.len() as u32;
        if n == 0 {
            break;
        }
        through = MemRid(rows.last().expect("nonempty page").rid.0.saturating_sub(1));
        scanned += n;
        let allowed = authorized(txn, scope, &rows, &privacy)?;
        for m in rows {
            if !allowed.contains(&m.rid) || (!kinds.is_empty() && !kinds.contains(&m.kind())) {
                continue;
            }
            let about = subjects.matches(&m);
            let (freq, len) = row_frequencies(&[&m.text, &m.search_extra], LexIndex::Memories.weights(), &stems);
            stats.rows += 1;
            stats.tokens += len;
            for (docs, f) in docs.iter_mut().zip(&freq) {
                *docs += u64::from(*f > 0.0);
            }
            if about || freq.iter().any(|f| *f > 0.0) {
                candidates.push((m, freq, len, about));
            }
        }
        if n < HISTORY_PAGE {
            break;
        }
        if scanned == HISTORY_SCAN {
            windowed = !txn.historical_memories(scope.knowledge_revision, filter, through, 1)?.is_empty();
        }
    }

    let mut hits: Vec<(Memory, f64)> = candidates
        .into_iter()
        .map(|(m, freq, len, about)| (m, bm25(&stats, &docs, &freq, len) + if about { 1e-6 } else { 0.0 }))
        .collect();
    hits.sort_by(|(a, x), (b, y)| y.total_cmp(x).then(a.rid.cmp(&b.rid)));
    hits.truncate(limit);
    let unmatched = terms
        .into_iter()
        .zip(docs)
        .filter(|(_, n)| *n == 0)
        .map(|(t, _)| t.written)
        .collect();
    Ok(LexResult { hits, unmatched, windowed })
}

fn authorized(txn: &dyn ReadTxn, scope: EpisodeEvidenceScope, rows: &[Memory], privacy: &Privacy) -> Result<HashSet<MemRid>, StoreError> {
    let rids: Vec<_> = rows.iter().map(|m| m.rid).collect();
    let hidden = privacy.hidden_memories(txn, &rids)?;
    let unsupported = trace::unsupported_memories(txn, rows, scope, privacy)?;
    let captured: Vec<_> = rows.iter().filter(|m| m.origin == Origin::Capture).map(|m| m.rid).collect();
    let linked: HashSet<_> = txn
        .linked_messages_of(&captured)?
        .into_iter()
        .chain(txn.historical_evidence(&captured, scope.knowledge_revision)?)
        .map(|e| e.memory)
        .collect();
    let sources: Vec<_> = rows.iter().filter_map(|m| m.source.as_ref().map(|s| s.source)).collect();
    let sources: HashSet<_> = txn.sources(&sources)?.into_iter().filter(|s| s.state == 0).map(|s| s.rid).collect();

    Ok(rows
        .iter()
        .filter(|m| {
            !hidden.contains(&m.rid)
                && !unsupported.contains(&m.rid)
                && (m.origin != Origin::Capture || linked.contains(&m.rid))
                && [m.subject_rid, m.object_rid]
                    .into_iter()
                    .flatten()
                    .all(|rid| !privacy.hides_node(rid))
                && m.triple
                    .as_ref()
                    .is_none_or(|t| !privacy.hides_text(&t.subject) && !privacy.hides_text(&t.object))
                && m.source
                    .as_ref()
                    .is_none_or(|s| scope.include_untrusted && sources.contains(&s.source))
                && !matches!(m.origin, Origin::Projection | Origin::Reflection | Origin::Manifest)
        })
        .map(|m| m.rid)
        .collect())
}

/// Only stable references and names on the selected assertions can seed
/// a historical read. The live alias table is still used for current policy.
#[derive(Default)]
pub(super) struct Subjects {
    keys: HashSet<String>,
    pins: HashSet<NodeRid>,
    owners: std::collections::HashMap<String, NodeRid>,
    pub named: Vec<NodeRid>,
    pub ambiguous: bool,
}

impl Subjects {
    pub fn from_request(txn: &dyn ReadTxn, selectors: &[String], privacy: &Privacy) -> Result<Self, StoreError> {
        use crate::model::{parse_ref, RefInput, RefKind};
        let mut subjects = Self::default();
        for name in selectors {
            match parse_ref(name.trim()) {
                Some(RefInput::Id(id)) => {
                    if let Some(rid) = txn.node_by_id(&id)? {
                        if !privacy.hides_node(rid) {
                            subjects.pins.insert(rid);
                        }
                    }
                }
                Some(RefInput::Short(RefKind::Node, s)) => {
                    let nodes = txn.node_by_ref(&s)?;
                    let mut visible = nodes.iter().filter(|n| !privacy.hides_node(n.rid));
                    if let Some(n) = visible.next() {
                        subjects.ambiguous |= visible.next().is_some();
                        subjects.pins.insert(n.rid);
                    }
                }
                _ => {
                    subjects.keys.insert(crate::text::name_key(name));
                }
            }
        }
        Ok(subjects)
    }

    fn matches(&mut self, m: &Memory) -> bool {
        if self.keys.is_empty() && self.pins.is_empty() {
            return false;
        }
        let mut found = false;
        for (rid, label) in [
            (m.subject_rid, m.triple.as_ref().map(|t| &t.subject)),
            (m.object_rid, m.triple.as_ref().map(|t| &t.object)),
        ] {
            let Some(rid) = rid else {
                // Receipt precedes linking. A label stored in this version
                // can still seed retrieval, but it does not mint a node ID.
                found |= label.is_some_and(|s| self.keys.contains(&crate::text::name_key(s)));
                continue;
            };
            if !self.pins.contains(&rid) {
                let Some(label) = label else { continue };
                let key = crate::text::name_key(label);
                if !self.keys.contains(&key) {
                    continue;
                }
                self.ambiguous |= self.owners.insert(key, rid).is_some_and(|owner| owner != rid);
            }
            if !self.named.contains(&rid) && self.named.len() < super::MAX_ABOUT {
                self.named.push(rid);
            }
            found = true;
        }
        found
    }
}
