//! The resident code index (storage §10.3, H17, H32): per open store and active embedding space,
//! the centred 1-bit codes of every vector with its `memory_vectors.rid` and a tier/status flag
//! byte, built lazily from `memory_codes` on the first vector query, kept up to date by the
//! pipeline after each commit that adds vectors, and dropped when the store closes.
//!
//! A search computes the query's centred code, scans every admitted entry with a popcount of the
//! XOR (Hamming distance), selects the `k' = 32k` nearest in one pass over the distances, then reranks
//! them exactly by cosine over the canonical f32 vectors read by primary key in the caller's
//! snapshot, applying the read's filter exactly to the memory rows (entries newer than the
//! snapshot, or with stale flags, simply drop out).
//!
//! The Hamming scan uses the hardware popcount picked at run time ([`popcount`], the core's one
//! documented `unsafe` module).

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, RwLock};

use crate::error::ApiError;
use crate::model::enums::{Status, Tier};
use crate::model::vectors::{centred_code, flags_bounded, flags_status, flags_tier};
use crate::pipeline::encode::Added;
use crate::storage::*;

#[allow(unsafe_code)]
pub mod popcount;

/// Candidates per result (`search.code_candidates`, storage §10.3).
pub const CODE_CANDIDATES: usize = 32;

/// The resident codes of one space, in `rid` order (a lookup is a binary search: no hash map to
/// fill on a cold open).
#[derive(Debug, Default)]
pub struct CodeIndex {
    space: SpaceId,
    centre: Vec<f32>,
    words: usize,
    codes: Vec<u64>,
    rids: Vec<VecRid>,
    flags: Vec<u8>,
    dead: usize,
}

/// A removed entry's flag byte: never admitted.
const DEAD: u8 = 0xff;

/// Rows that a search passes over at once when none of them is near enough.
const BLOCK: usize = 64;

/// Packs a code's bytes into `words` little-endian words.
fn pack_into(code: &[u8], out: &mut [u64]) {
    out.fill(0);
    for (i, b) in code.iter().enumerate().take(out.len() * 8) {
        out[i / 8] |= u64::from(*b) << ((i % 8) * 8);
    }
}

fn pack(code: &[u8], words: usize) -> Vec<u64> {
    let mut out = vec![0u64; words];
    pack_into(code, &mut out);
    out
}

impl CodeIndex {
    /// An empty index of `space` with room for `capacity` entries.
    pub fn with_capacity(space: &EmbeddingSpace, capacity: usize) -> CodeIndex {
        let words = (space.dims as usize).div_ceil(64);
        CodeIndex {
            space: space.id,
            centre: space.code_center.clone(),
            words,
            codes: Vec::with_capacity(capacity * words),
            rids: Vec::with_capacity(capacity),
            flags: Vec::with_capacity(capacity),
            dead: 0,
        }
    }

    /// Builds the index of `space` from its code rows.
    pub fn build(space: &EmbeddingSpace, rows: Vec<CodeRow>) -> CodeIndex {
        let mut ix = CodeIndex::with_capacity(space, rows.len());
        for r in rows {
            ix.add(r.rid, &r.code, r.flags);
        }
        ix
    }

    /// Builds the index of `space` straight from the store's code table (one sequential read, no
    /// row allocated: storage §10.3's cold open).
    pub fn load(space: &EmbeddingSpace, txn: &dyn ReadTxn) -> Result<CodeIndex, StoreError> {
        let mut ix = CodeIndex::with_capacity(space, 0);
        txn.scan_codes(space.id, &mut |rid, code, flags| ix.add(rid, code, flags))?;
        Ok(ix)
    }

    pub fn space(&self) -> SpaceId {
        self.space
    }

    /// Entries, live and removed.
    pub fn len(&self) -> usize {
        self.rids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rids.len() == self.dead
    }

    fn find(&self, rid: VecRid) -> Result<usize, usize> {
        match self.rids.last() {
            Some(last) if *last < rid => Err(self.rids.len()),
            _ => self.rids.binary_search(&rid),
        }
    }

    /// Adds an entry or replaces its code and flags; entries stay in `rid` order (appending a new
    /// highest `rid`, the usual case, moves nothing).
    pub fn add(&mut self, rid: VecRid, code: &[u8], flags: u8) {
        let w = self.words;
        match self.find(rid) {
            Ok(i) => {
                pack_into(code, &mut self.codes[i * w..(i + 1) * w]);
                if self.flags[i] == DEAD {
                    self.dead -= 1;
                }
                self.flags[i] = flags;
            }
            Err(i) => {
                let packed = pack(code, w);
                self.rids.insert(i, rid);
                self.flags.insert(i, flags);
                self.codes.splice(i * w..i * w, packed);
            }
        }
    }

    /// Adds an entry or replaces its code and flags.
    pub fn upsert(&mut self, row: &CodeRow) {
        self.add(row.rid, &row.code, row.flags);
    }

    pub fn set_flags(&mut self, rid: VecRid, flags: u8) {
        if let Ok(i) = self.find(rid) {
            if self.flags[i] == DEAD && flags != DEAD {
                self.dead -= 1;
            }
            self.flags[i] = flags;
        }
    }

    /// Flags an entry removed; the index compacts when removals pass 10 %.
    pub fn remove(&mut self, rid: VecRid) {
        if let Ok(i) = self.find(rid) {
            if self.flags[i] != DEAD {
                self.flags[i] = DEAD;
                self.dead += 1;
            }
        }
        if self.dead * 10 > self.rids.len() {
            self.compact();
        }
    }

    fn compact(&mut self) {
        let w = self.words;
        let mut ix = CodeIndex {
            space: self.space,
            centre: std::mem::take(&mut self.centre),
            words: w,
            ..Default::default()
        };
        for i in 0..self.rids.len() {
            if self.flags[i] != DEAD {
                ix.rids.push(self.rids[i]);
                ix.flags.push(self.flags[i]);
                ix.codes.extend_from_slice(&self.codes[i * w..(i + 1) * w]);
            }
        }
        *self = ix;
    }

    /// The `k'` entries nearest to the query's centred code (Hamming), among the admitted ones.
    pub fn candidates(&self, query: &[f32], k_prime: usize, admit: impl Fn(u8) -> bool) -> Vec<VecRid> {
        let mut out = self.shortlist(query, k_prime, admit);
        out.sort_unstable();
        out.into_iter().map(|(_, rid)| rid).collect()
    }

    /// Selects the same nearest entries in row ID order for the store reads.
    fn shortlist(&self, query: &[f32], k_prime: usize, admit: impl Fn(u8) -> bool) -> Vec<(u16, VecRid)> {
        if k_prime == 0 {
            return Vec::new();
        }
        let q = pack(&centred_code(query, &self.centre), self.words);
        let mut dist: Vec<u16> = Vec::with_capacity(self.rids.len());
        popcount::distances(&self.codes, self.words, &q, &mut dist);
        // The rows up to `cutoff` and how many there are at each distance. As soon as `k_prime` rows are nearer, the
        // cutoff falls, so most of a large index is passed over in blocks.
        let mut cutoff = (self.words * 64) as u16;
        let mut near: Vec<(u16, VecRid)> = Vec::new();
        let (mut at, mut within) = (vec![0usize; usize::from(cutoff) + 1], 0usize);
        for (block, dist) in dist.chunks(BLOCK).enumerate() {
            if dist.iter().fold(u16::MAX, |least, &d| least.min(d)) > cutoff {
                continue;
            }
            let rows = block * BLOCK..;
            for (row, &d) in rows.zip(dist) {
                let flags = self.flags[row];
                if d > cutoff || flags == DEAD || !admit(flags) {
                    continue;
                }
                near.push((d, self.rids[row]));
                at[usize::from(d)] += 1;
                within += 1;
                while within - at[usize::from(cutoff)] >= k_prime {
                    within -= at[usize::from(cutoff)];
                    cutoff -= 1;
                }
            }
        }
        // Keep all rows below the cutoff and only enough ties to fill the shortlist. Rows
        // are stored in increasing rid order, so the first ties match a sort by (distance, rid).
        let mut ties = k_prime.saturating_sub(within - at[usize::from(cutoff)]);
        near.retain(|&(d, _)| {
            let tie = d == cutoff && ties > 0;
            ties -= usize::from(tie);
            tie || d < cutoff
        });
        near
    }
}

/// Whether a flag byte may hold a result of the filter (a pre-filter: the rerank is exact).
fn admits_flags(f: &MemoryFilter, deep: bool, flags: u8) -> bool {
    let status_ok = flags_status(flags).is_some_and(|s| f.statuses.contains(&s) || (s == Status::Staged && f.own_trajectory.is_some()));
    let tier_ok = deep || flags_tier(flags) != Some(Tier::Cold);
    status_ok && tier_ok
}

fn flag_admission(f: &MemoryFilter, deep: bool) -> impl Fn(u8) -> bool {
    // The filter is fixed for the scan. Resolve status membership and tier once per flag value.
    let admitted: [bool; 256] = std::array::from_fn(|flags| admits_flags(f, deep, flags as u8));
    move |flags| admitted[usize::from(flags)]
}

/// The exact rerank of candidates: cosine over the canonical vectors in the caller's snapshot,
/// the filter applied to the memory rows, best first.
pub fn rerank(
    txn: &dyn ReadTxn,
    space: SpaceId,
    query: &[f32],
    candidates: &[VecRid],
    k: usize,
    f: &MemoryFilter,
) -> Result<Vec<(MemRid, f32)>, StoreError> {
    // In `rid` order: neighbouring rows share the B-tree's pages and the disk's read-ahead.
    let mut sorted = candidates.to_vec();
    sorted.sort_unstable();
    rerank_sorted(txn, space, query, &sorted, k, f)
}

fn rerank_sorted(
    txn: &dyn ReadTxn,
    space: SpaceId,
    query: &[f32],
    candidates: &[VecRid],
    k: usize,
    f: &MemoryFilter,
) -> Result<Vec<(MemRid, f32)>, StoreError> {
    let mut scored = txn.score_vectors(space, candidates, query)?;
    scored.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    // The filter on the memory rows, best first, a chunk at a time until `k` pass: the code flags
    // already left out most rows the filter refuses, so the first chunk usually holds them all
    // (P2 C7b: reading all 1,600 candidate rows cost about 20 ms per space at 1M memories).
    let mut out = Vec::with_capacity(k);
    for chunk in scored.chunks((2 * k).max(64)) {
        let mems = txn.memories(&chunk.iter().map(|s| s.0).collect::<Vec<_>>())?;
        let ok: HashSet<MemRid> = mems.iter().filter(|m| f.admits(m)).map(|m| m.rid).collect();
        out.extend(chunk.iter().filter(|s| ok.contains(&s.0)).copied());
        if out.len() >= k {
            break;
        }
    }
    out.truncate(k);
    Ok(out)
}

/// A space's index once a search has read it. Until then the last [`KEPT`] codes that were added, since that search may
/// have a snapshot from before them.
type Slot = Arc<RwLock<(Option<CodeIndex>, VecDeque<CodeRow>)>>;
const KEPT: usize = 1_024;

/// A vector search: the space (its name, `EmbeddingSpaceSpec::space_name`), the unit query
/// vector, how many results, the read's filter, and whether cold entries count (only the novelty of a new memory does without).
pub struct VectorQuery<'a> {
    pub space: &'a str,
    pub vector: &'a [f32],
    pub k: usize,
    pub filter: &'a MemoryFilter,
    pub deep: bool,
    /// The most code candidates scored exactly (0: `k` × [`CODE_CANDIDATES`]). Recall's deep vector
    /// list (round 47) keeps the 50-deep search's 1,600, so 200 memories cost no more reads.
    pub max_candidates: usize,
}

impl VectorQuery<'_> {
    /// The code candidates this search scores exactly: `k` × [`CODE_CANDIDATES`], at most
    /// `max_candidates` when set, and never fewer than `k`.
    pub fn candidates(&self) -> usize {
        let want = self.k.saturating_mul(CODE_CANDIDATES);
        if self.max_candidates == 0 {
            want
        } else {
            want.min(self.max_candidates.max(self.k))
        }
    }
}

/// The resident indexes of the open stores, by agent and space name.
#[derive(Default)]
pub struct Codes {
    map: Mutex<HashMap<(AgentId, String), Slot>>,
    /// Agents that have at least one resident index loaded (fast-path filter for write notifications).
    loaded: RwLock<HashSet<AgentId>>,
    /// Memories whose flags changed since the index last looked, per agent.
    changed: Mutex<HashMap<AgentId, HashSet<MemRid>>>,
    /// The same, by memory id (foreground writes know ids, not rids).
    changed_ids: Mutex<HashMap<AgentId, HashSet<String>>>,
}

impl Codes {
    fn has_loaded(&self, agent: &AgentId) -> bool {
        self.loaded.read().map(|s| s.contains(agent)).unwrap_or(true)
    }

    fn mark_loaded(&self, agent: &AgentId) {
        if !self.has_loaded(agent) {
            if let Ok(mut s) = self.loaded.write() {
                s.insert(agent.clone());
            }
        }
    }

    fn slot(&self, agent: &AgentId, space: &str) -> Slot {
        let mut map = self.map.lock().unwrap_or_else(|e| e.into_inner());
        map.entry((agent.clone(), space.to_string())).or_default().clone()
    }

    /// Vectors a pipeline commit added: appended to the index, now or when it is read.
    pub fn added(&self, agent: &AgentId, rows: &[Added]) {
        for r in rows {
            let slot = self.slot(agent, &r.space);
            let (index, last) = &mut *slot.write().unwrap_or_else(|e| e.into_inner());
            if let Some(ix) = index {
                ix.upsert(&r.row);
                continue;
            }
            last.truncate(KEPT - 1);
            last.push_front(r.row.clone());
        }
    }

    /// Memories whose status, tier or validity changed: their flags are refreshed on the next
    /// search.
    pub fn changed(&self, agent: &AgentId, rids: &[MemRid]) {
        if rids.is_empty() || !self.has_loaded(agent) {
            return;
        }
        let mut c = self.changed.lock().unwrap_or_else(|e| e.into_inner());
        c.entry(agent.clone()).or_default().extend(rids.iter().copied());
    }

    /// As [`Codes::changed`], by memory id (`Done.affected` of a foreground write).
    pub fn changed_ids(&self, agent: &AgentId, ids: &[String]) {
        if ids.is_empty() || !self.has_loaded(agent) {
            return;
        }
        let mut c = self.changed_ids.lock().unwrap_or_else(|e| e.into_inner());
        c.entry(agent.clone()).or_default().extend(ids.iter().cloned());
    }

    /// Drops an agent's indexes (store closed or evicted).
    pub fn forget(&self, agent: &AgentId) {
        if let Ok(mut s) = self.loaded.write() {
            s.remove(agent);
        }
        self.map.lock().unwrap_or_else(|e| e.into_inner()).retain(|k, _| &k.0 != agent);
        self.changed.lock().unwrap_or_else(|e| e.into_inner()).remove(agent);
        self.changed_ids.lock().unwrap_or_else(|e| e.into_inner()).remove(agent);
    }

    /// Vector KNN (H17; H32 with `deep`): the `k` nearest memories passing the filter, by
    /// cosine, in the snapshot `txn`. `Ok(None)` when the store has no such space (no vectors
    /// yet). The index is built on the first call for the store and space.
    pub fn search(&self, agent: &AgentId, txn: &dyn ReadTxn, q: &VectorQuery<'_>) -> Result<Option<Vec<(MemRid, f32)>>, ApiError> {
        let Some(space) = txn.spaces()?.into_iter().find(|s| s.name == q.space) else {
            return Ok(None);
        };
        let pending = self.drain(agent, txn)?;
        Ok(Some(self.search_with(agent, txn, &space, q, &pending)?))
    }

    /// The memories whose flags changed since the last search of this agent (taken: the caller
    /// refreshes every index it searches with them).
    fn drain(&self, agent: &AgentId, txn: &dyn ReadTxn) -> Result<Vec<MemRid>, ApiError> {
        let mut pending: Vec<MemRid> = {
            let mut c = self.changed.lock().unwrap_or_else(|e| e.into_inner());
            c.remove(agent).map(|s| s.into_iter().collect()).unwrap_or_default()
        };
        let ids: Vec<String> = {
            let mut c = self.changed_ids.lock().unwrap_or_else(|e| e.into_inner());
            c.remove(agent).map(|s| s.into_iter().collect()).unwrap_or_default()
        };
        for id in ids.iter().filter_map(|i| crate::ports::Uuid::parse(i)) {
            pending.extend(txn.by_id(&id)?);
        }
        Ok(pending)
    }

    /// [`Codes::search`] with the changed memories already taken (`pending`).
    fn search_with(
        &self,
        agent: &AgentId,
        txn: &dyn ReadTxn,
        space: &EmbeddingSpace,
        q: &VectorQuery<'_>,
        pending: &[MemRid],
    ) -> Result<Vec<(MemRid, f32)>, ApiError> {
        let slot = self.slot(agent, &space.name);
        {
            let (index, last) = &mut *slot.write().unwrap_or_else(|e| e.into_inner());
            match index {
                None => {
                    // Mark loaded before scanning so concurrent writes record flag invalidations.
                    self.mark_loaded(agent);
                    let mut ix = CodeIndex::load(space, txn)?;
                    for row in last.drain(..) {
                        if ix.find(row.rid).is_err() {
                            ix.upsert(&row);
                        }
                    }
                    *index = Some(ix);
                }
                Some(ix) if !pending.is_empty() => {
                    for (_, row) in txn.codes_of(space.id, pending)? {
                        ix.set_flags(row.rid, row.flags);
                    }
                }
                Some(_) => {}
            }
        }
        let admit = flag_admission(q.filter, q.deep);
        let nearest = |admit: &dyn Fn(u8) -> bool| -> Vec<VecRid> {
            let g = slot.read().unwrap_or_else(|e| e.into_inner());
            let ix = g.0.as_ref().expect("code index initialized before search");
            ix.shortlist(q.vector, q.candidates(), admit)
                .into_iter()
                .map(|(_, rid)| rid)
                .collect()
        };
        let candidates = nearest(&admit);
        let mut found = rerank_sorted(txn, space.id, q.vector, &candidates, q.k, q.filter)?;
        // What has ended keeps its code. If the old values of something fill the shortlist of a search for what holds now,
        // the memories without an end get a list of their own (AM-ADR-173).
        if found.len() < q.k && candidates.len() >= q.candidates() && matches!(q.filter.at, TimeSel::Current(_)) {
            let open = nearest(&|flags| admit(flags) && !flags_bounded(flags));
            let more = rerank_sorted(txn, space.id, q.vector, &open, q.k, q.filter)?;
            let known: HashSet<MemRid> = found.iter().map(|h| h.0).collect();
            found.extend(more.into_iter().filter(|h| !known.contains(&h.0)));
            found.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
            found.truncate(q.k);
        }
        Ok(found)
    }
}

impl Codes {
    /// [`Codes::search`] over a space and its aside space (`<space>#aside`, recall §3.1): a memory
    /// scores the higher of its two cosines; the `k` best memories. `Ok(None)` when neither space
    /// exists.
    pub fn search_keys(&self, agent: &AgentId, txn: &dyn ReadTxn, q: &VectorQuery<'_>) -> Result<Option<Vec<(MemRid, f32)>>, ApiError> {
        let name = format!("{}{}", q.space, crate::model::vectors::ASIDE_SUFFIX);
        let spaces = txn.spaces()?;
        let main = spaces.iter().find(|s| s.name == q.space);
        let aside = spaces.iter().find(|s| s.name == name);
        if main.is_none() && aside.is_none() {
            return Ok(None);
        }
        // Both indexes take the same changed memories: a status change reaches the aside codes too.
        let pending = self.drain(agent, txn)?;
        let main = main.map(|space| self.search_with(agent, txn, space, q, &pending)).transpose()?;
        let Some(aside) = aside else { return Ok(main) };
        let aside = self.search_with(agent, txn, aside, q, &pending)?;
        let mut best: HashMap<MemRid, f32> = HashMap::new();
        for (r, c) in main.into_iter().flatten().chain(aside) {
            let e = best.entry(r).or_insert(c);
            *e = e.max(c);
        }
        let mut out: Vec<(MemRid, f32)> = best.into_iter().collect();
        out.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        out.truncate(q.k);
        Ok(Some(out))
    }
}

/// The outcome of [`Engine::vector_knn`](crate::Engine::vector_knn).
#[derive(Debug, Clone, PartialEq)]
pub enum Knn {
    /// Nearest memories passing the filter, best first, with their cosine.
    Hits(Vec<(MemRid, f32)>),
    /// The vector generator is skipped; the reason is a `meta.degraded` word
    /// (`vector_unavailable`: no embedder, not loaded, or no vectors in the store yet).
    Unavailable(&'static str),
}

impl crate::Engine {
    /// Vector KNN for an agent (H17, H32 with `deep`): embeds `query` (query purpose, the query
    /// pool) and searches the store's resident code index in a fresh snapshot. Recall (E1b) runs
    /// [`Codes::search`] in its own snapshot instead.
    pub fn vector_knn(&self, agent: &AgentId, query: &str, k: usize, f: &MemoryFilter, deep: bool) -> Result<Knn, ApiError> {
        let Some(e) = self.embedder.as_ref().filter(|e| e.state() == crate::ports::EmbedderState::Ready) else {
            return Ok(Knn::Unavailable("vector_unavailable"));
        };
        let Some((_, store)) = self.stores.active(agent)? else {
            return Err(ApiError::not_found("no such agent"));
        };
        let v = e
            .embed(crate::ports::Purpose::Query, &[query])
            .map_err(|_| ApiError::new(agent_memory_proto::v1::ErrorCode::Unavailable, "the embedder failed"))?;
        let Some(v) = v.into_iter().next() else {
            return Ok(Knn::Unavailable("vector_unavailable"));
        };
        let txn = store.read()?;
        let spaces = txn.spaces()?;
        let Some(space) = e.space().find_space(&spaces, false) else {
            return Ok(Knn::Unavailable("vector_unavailable"));
        };
        let q = VectorQuery {
            space: &space.name,
            vector: &v,
            k,
            filter: f,
            deep,
            max_candidates: 0,
        };
        Ok(match self.codes.search(agent, txn.as_ref(), &q)? {
            Some(hits) => Knn::Hits(hits),
            None => Knn::Unavailable("vector_unavailable"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::enums::Status;
    use crate::model::vectors::code_flags;
    use std::collections::BTreeMap;

    fn unit(mut v: Vec<f32>) -> Vec<f32> {
        let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        v.iter_mut().for_each(|x| *x /= n);
        v
    }

    /// A deterministic pseudo-random generator (no dependency).
    fn rng(seed: &mut u64) -> f32 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        (*seed >> 40) as f32 / (1u64 << 24) as f32 - 0.5
    }

    /// Lopsided synthetic embeddings (a shared offset, like granite's, so centring matters) with
    /// neighbourhood structure: a 12-dimensional latent space projected into `dims`, plus noise.
    fn corpus(n: usize, dims: usize, seed: u64) -> (Vec<Vec<f32>>, Vec<f32>, Vec<Vec<f32>>) {
        let mut s = 0x9e37_79b9_7f4a_7c15;
        let offset: Vec<f32> = (0..dims).map(|_| rng(&mut s) * 3.0).collect();
        let proj: Vec<Vec<f32>> = (0..12).map(|_| (0..dims).map(|_| rng(&mut s)).collect()).collect();
        let embed = |z: &[f32], s: &mut u64| {
            unit(
                (0..dims)
                    .map(|d| offset[d] + z.iter().zip(&proj).map(|(a, p)| a * p[d]).sum::<f32>() + rng(s) * 0.05)
                    .collect(),
            )
        };
        let mut s = seed;
        let latents: Vec<Vec<f32>> = (0..n).map(|_| (0..12).map(|_| rng(&mut s) * 2.0).collect()).collect();
        let rows: Vec<Vec<f32>> = latents.iter().map(|z| embed(z, &mut s)).collect();
        let queries = latents
            .iter()
            .take(40)
            .map(|z| embed(&z.iter().map(|x| x + rng(&mut s) * 0.3).collect::<Vec<_>>(), &mut s))
            .collect();
        let mut mean = vec![0f32; dims];
        for r in &rows {
            for (m, x) in mean.iter_mut().zip(r) {
                *m += x / n as f32;
            }
        }
        (rows, mean, queries)
    }

    fn recall(rows: &[Vec<f32>], centre: &[f32], queries: &[Vec<f32>], k: usize, k_prime: usize) -> f64 {
        let space = EmbeddingSpace {
            id: 1,
            name: "t".into(),
            model: "t".into(),
            weights_hash: "0".into(),
            dims: rows[0].len() as u32,
            pooling: "cls".into(),
            query_prefix: String::new(),
            doc_prefix: String::new(),
            max_tokens: 512,
            code_center: centre.to_vec(),
            center_hash: String::new(),
            state: SpaceState::Active,
            created_at: 0,
        };
        let flags = code_flags(Tier::Hot, Status::Active, false);
        let code_rows = rows
            .iter()
            .enumerate()
            .map(|(i, v)| CodeRow {
                rid: VecRid(i as u64 + 1),
                code: centred_code(v, centre),
                flags,
            })
            .collect();
        let ix = CodeIndex::build(&space, code_rows);
        let mut hit = 0usize;
        for q in queries {
            let dot = |v: &Vec<f32>| v.iter().zip(q).map(|(a, b)| a * b).sum::<f32>();
            let mut exact: Vec<(f32, u64)> = rows.iter().enumerate().map(|(i, v)| (dot(v), i as u64 + 1)).collect();
            exact.sort_by(|a, b| b.0.total_cmp(&a.0));
            let truth: HashSet<u64> = exact.iter().take(k).map(|e| e.1).collect();
            let cands = ix.candidates(q, k_prime, |_| true);
            let mut reranked: Vec<(f32, u64)> = cands.iter().map(|r| (dot(&rows[r.0 as usize - 1]), r.0)).collect();
            reranked.sort_by(|a, b| b.0.total_cmp(&a.0));
            hit += reranked.iter().take(k).filter(|r| truth.contains(&r.1)).count();
        }
        hit as f64 / (queries.len() * k) as f64
    }

    #[test]
    fn code_index_recall_against_exact_cosine() {
        let (rows, mean, queries) = corpus(4000, 128, 7);
        let centred = recall(&rows, &mean, &queries, 10, 10 * CODE_CANDIDATES);
        assert!(centred >= 0.95, "centred recall@10 {centred}");
        // Centring applied: plain sign codes of these lopsided vectors are far worse.
        let plain = recall(&rows, &vec![0.0; 128], &queries, 10, 10 * 4);
        let centred_small = recall(&rows, &mean, &queries, 10, 10 * 4);
        eprintln!("recall@10: centred k'=320 {centred}, k'=40 centred {centred_small}, plain {plain}");
        assert!(centred_small > plain + 0.05, "centred {centred_small} vs plain {plain}");
    }

    fn test_space(dims: u32) -> EmbeddingSpace {
        EmbeddingSpace {
            id: 3,
            name: "t".into(),
            model: "t".into(),
            weights_hash: "0".into(),
            dims,
            pooling: "cls".into(),
            query_prefix: String::new(),
            doc_prefix: String::new(),
            max_tokens: 8,
            code_center: vec![0.0; dims as usize],
            center_hash: String::new(),
            state: SpaceState::Active,
            created_at: 0,
        }
    }

    #[test]
    fn upsert_flags_remove_and_admission() {
        let hot = code_flags(Tier::Hot, Status::Active, false);
        let row = |r: u64, b: u8| CodeRow {
            rid: VecRid(r),
            code: vec![b; 8],
            flags: hot,
        };
        let mut ix = CodeIndex::build(&test_space(64), vec![row(1, 0xff), row(2, 0x00)]);
        let q = vec![1.0f32; 64];
        let f = MemoryFilter::current(0);
        let adm = |fl| admits_flags(&f, false, fl);
        assert_eq!(ix.candidates(&q, 1, adm), vec![VecRid(1)]);
        ix.set_flags(VecRid(1), code_flags(Tier::Cold, Status::Active, false));
        assert_eq!(ix.candidates(&q, 1, adm), vec![VecRid(2)], "cold skipped");
        assert_eq!(
            ix.candidates(&q, 1, |fl| admits_flags(&f, true, fl)),
            vec![VecRid(1)],
            "deep includes cold"
        );
        ix.upsert(&row(3, 0xff));
        ix.remove(VecRid(2));
        assert_eq!(ix.candidates(&q, 5, adm), vec![VecRid(3)]);
        assert_eq!(ix.len(), 2, "compacted after removals passed 10 %");
    }

    #[test]
    fn shortlist_matches_sort_with_ties_and_filtered_rows() {
        let hot = code_flags(Tier::Hot, Status::Active, false);
        let cold = code_flags(Tier::Cold, Status::Active, false);
        let mut rows = vec![
            (2, 0xffu8, cold),
            (4, 0xff, hot),
            (10, 0xfe, hot),
            (14, 0xfc, hot),
            (16, 0xfd, hot),
            (20, 0xef, hot),
            (22, 0x00, hot),
            (24, 0xf0, cold),
            (26, 0xe7, hot),
            (28, 0xff, hot),
        ];
        let mut ix = CodeIndex::with_capacity(&test_space(64), rows.len());
        for &(rid, byte, flags) in &rows {
            ix.add(VecRid(rid), &[byte; 8], flags);
        }
        ix.remove(VecRid(4));
        assert_eq!(ix.len(), rows.len(), "removed row remains in the index");
        rows[1].2 = DEAD;
        ix.add(VecRid(6), &[0xf7; 8], hot);
        rows.push((6, 0xf7, hot));

        let q = [1.0; 64];
        let f = MemoryFilter::current(0);
        for deep in [false, true] {
            let admit = |flags| admits_flags(&f, deep, flags);
            let mut sorted: Vec<_> = rows
                .iter()
                .filter(|&&(_, _, flags)| flags != DEAD && admit(flags))
                .map(|&(rid, byte, _)| ((!byte).count_ones() * 8, VecRid(rid)))
                .collect();
            sorted.sort_unstable();
            for k in 0..=rows.len() + 1 {
                let expected: Vec<_> = sorted.iter().take(k).map(|&(_, rid)| rid).collect();
                assert_eq!(ix.candidates(&q, k, admit), expected, "distance order at k={k}, deep={deep}");
                let mut expected = expected;
                expected.sort_unstable();
                let actual: Vec<_> = ix.shortlist(&q, k, admit).into_iter().map(|(_, rid)| rid).collect();
                assert_eq!(actual, expected, "row ID order at k={k}, deep={deep}");
            }
        }
    }

    mod oracle;

    #[test]
    fn flag_admission_matches_direct_filter_in_shortlist() {
        let mut ix = CodeIndex::with_capacity(&test_space(64), 256);
        for flags in 0..DEAD {
            // Repeat distances so the test exercises the row-ID tie break.
            let code = [flags & 7; 8];
            ix.add(VecRid(u64::from(flags) + 1), &code, flags);
        }
        let removed = VecRid(u64::from(DEAD) + 1);
        ix.add(removed, &[7; 8], code_flags(Tier::Hot, Status::Active, false));
        ix.remove(removed);

        let mut with_trajectory = MemoryFilter::current(0);
        with_trajectory.own_trajectory = Some("trajectory".into());
        let mut staged_only = MemoryFilter::current(0);
        staged_only.statuses = [Status::Staged].into_iter().collect();
        let mut no_statuses = MemoryFilter::current(0);
        no_statuses.statuses.clear();
        let q = [1.0; 64];
        for filter in [MemoryFilter::current(0), with_trajectory, staged_only, no_statuses] {
            for deep in [false, true] {
                for k in [0, 1, 15, 128, 256, 257] {
                    let expected = ix.shortlist(&q, k, |flags| admits_flags(&filter, deep, flags));
                    let actual = ix.shortlist(&q, k, flag_admission(&filter, deep));
                    assert_eq!(actual, expected, "k={k}, deep={deep}, filter={filter:?}");
                }
            }
        }
    }

    #[test]
    fn a_deeper_list_reads_no_more_code_candidates() {
        let f = MemoryFilter::current(0);
        let q = |k, max_candidates| VectorQuery {
            space: "s",
            vector: &[],
            k,
            filter: &f,
            deep: false,
            max_candidates,
        };
        assert_eq!(q(50, 0).candidates(), 1_600);
        assert_eq!(q(200, 0).candidates(), 6_400);
        assert_eq!(q(200, 1_600).candidates(), 1_600, "round 47: 200 deep from the 50-deep candidates");
        assert_eq!(q(20, 1_600).candidates(), 640);
        assert_eq!(q(2_000, 1_600).candidates(), 2_000, "never fewer than k");
    }
}
