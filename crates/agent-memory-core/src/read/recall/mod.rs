//! `recall` (interfaces §8.2, recall §3): relevant memories for a question or a task step.
//!
//! Seeds: explicit (`about`, 1.0), spotted in the query (0.7, split when ambiguous) and touched
//! (`touched.entities`, 0.5). Rules: those whose target or `applies_to` is one of these seeds, or
//! whose target the conflict walk from them reaches (never from weak or vector-seeded entities,
//! AM-ADR-56), with the walk's conflicts. Generators: lexical L (frequent-term shape, storage
//! §10.3), vector V (the resident code index; off with `as_of` or without a ready embedder, listed
//! in `meta.degraded`) and graph G (spreading activation from the seeds and the entities of the
//! top 5 of L ∪ V); weighted RRF, the P1a factors, collapse, then packing within `k` and
//! `max_tokens`. Episodes, relationship memories, reminders and anchors arrive with P1b.

pub mod dates;
pub mod episodes;
pub mod focus;
pub mod graph;
pub mod pack;
pub mod rank;
pub mod rerank;
pub mod sources;
pub mod temporal;
pub mod trace;
pub mod tuning;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_memory_proto::time::timestamp_ms;
use agent_memory_proto::v1::{RecallInput, RecallOutput};

use crate::dispatch::{decode_input, Ctx, Output};
use crate::error::ApiError;
use crate::model::enums::{Kind, Polarity, Trust};
use crate::model::memory_to_wire;
use crate::ports::{EmbedError, EmbedderState, Purpose};
use crate::read::entities::{resolve, spot, Resolved};
use crate::read::lexical;
use crate::read::walk::{self, Key};
use crate::runtime::codes::VectorQuery;
use crate::runtime::query_pool::QueryHandle;
use crate::storage::*;
use graph::Seed;

/// Candidates per generator (recall §3.1).
pub const GENERATOR_SIZE: usize = 50;
pub const DEFAULT_MAX_TOKENS: u32 = 1_000;
pub const MAX_MAX_TOKENS: u32 = 8_000;
pub const DEFAULT_K: u32 = 20;
pub const MAX_K: u32 = 100;
pub const MAX_QUERY: usize = 2_000;
pub const MAX_ABOUT: usize = 32;
/// The end-to-end recall target (round 18): a recall without its own deadline may rerank until then.
pub const RECALL_TARGET_MS: u64 = 99;

/// Which generators run (bench only: the S3 suite runs every query lexical-only, vector-only and
/// hybrid; evaluation §4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Generators {
    pub lexical: bool,
    pub vector: bool,
    pub graph: bool,
}

impl Generators {
    pub const ALL: Generators = Generators {
        lexical: true,
        vector: true,
        graph: true,
    };

    pub fn bits(self) -> u8 {
        u8::from(self.lexical) | (u8::from(self.vector) << 1) | (u8::from(self.graph) << 2)
    }

    pub fn from_bits(b: u8) -> Generators {
        Generators {
            lexical: b & 1 != 0,
            vector: b & 2 != 0,
            graph: b & 4 != 0,
        }
    }
}

/// A seed node with its weight and whether it may deliver rules (explicit, spotted, touched).
struct SeedSet {
    seeds: Vec<(Node, f64)>,
}

impl SeedSet {
    fn add(&mut self, n: Node, w: f64) {
        match self.seeds.iter_mut().find(|(x, _)| x.rid == n.rid) {
            Some(s) => s.1 = s.1.max(w),
            None => self.seeds.push((n, w)),
        }
    }
}

fn resolve_all(txn: &dyn ReadTxn, names: &[String], weight: f64, set: &mut SeedSet) -> Result<(), StoreError> {
    for name in names {
        match resolve(txn, name)? {
            Resolved::One(n, _) => set.add(*n, weight),
            Resolved::Ambiguous(ns) => {
                let w = weight / ns.len() as f64;
                for n in ns {
                    set.add(n, w);
                }
            }
            Resolved::NotFound => {}
        }
    }
    Ok(())
}

/// The vector branch of one recall (recall §3.5): the query embedding in flight on the query
/// pool, or why there is none. The embedding is never cancelled: a late one finishes and fills
/// the per-store cache for the next identical query.
struct VectorBranch {
    handle: Option<Arc<QueryHandle>>,
    space: String,
    /// The embedding job's own clock (instrumentation).
    timing: Option<Arc<trace::EmbedTiming>>,
    cut_us: u64,
}

impl VectorBranch {
    fn off() -> Self {
        Self {
            handle: None,
            space: String::new(),
            timing: None,
            cut_us: 0,
        }
    }

    fn active(&self) -> bool {
        self.handle.is_some()
    }
}

/// What waiting for the embedding gave.
enum Embedded {
    Ready(Vec<f32>),
    /// The embedder failed (or the job was dropped): the vector branch is unavailable.
    Failed,
    /// Not done by the time asked.
    NotYet,
}

/// Starts the vector branch: a cache hit is ready at once; otherwise the embedding of the query's
/// first `query_embed_max_tokens` tokens is queued on the query pool.
fn start_vector(ctx: &Ctx, query: &str, degraded: &mut Vec<String>) -> Result<VectorBranch, ApiError> {
    let Some(e) = ctx.engine.embedder.as_ref() else {
        degraded.push("vector_unavailable".into());
        return Ok(VectorBranch::off());
    };
    match e.state() {
        EmbedderState::Ready => {}
        EmbedderState::Loading => {
            degraded.push("vector_loading".into());
            return Ok(VectorBranch::off());
        }
        EmbedderState::Downloading { .. } => {
            degraded.push("vector_downloading".into());
            return Ok(VectorBranch::off());
        }
        _ => {
            degraded.push("vector_unavailable".into());
            return Ok(VectorBranch::off());
        }
    }
    let agent = ctx.agent()?.clone();
    let space = e.space().space_name();
    let cut_started = Instant::now();
    let cut = e.query_cut(query, ctx.engine.recall_config().query_embed_max_tokens);
    let cut_us = trace::us(cut_started.elapsed());
    let key = format!("{space}\u{0}{}", cut.key);
    let cached = ctx.engine.query_vectors.lock().ok().and_then(|mut c| c.get(&agent, &key));
    if let Some(v) = cached {
        return Ok(VectorBranch {
            handle: Some(QueryHandle::ready(v)),
            space,
            timing: None,
            cut_us,
        });
    }
    let (e, cache) = (e.clone(), ctx.engine.query_vectors.clone());
    let timing = trace::EmbedTiming::new();
    let job_timing = timing.clone();
    let handle = ctx.engine.query_pool.submit(move || {
        if let Ok(mut b) = job_timing.begun.lock() {
            *b = Some(Instant::now());
        }
        let _end = EndOnDrop(job_timing);
        let mut vs = e.embed(Purpose::Query, &[cut.text.as_str()])?;
        let v = vs.pop().ok_or_else(|| EmbedError("the embedder returned no vector".into()))?;
        if let Ok(mut c) = cache.lock() {
            // At most 1,000 query vectors per store, the least recently used leaving first.
            c.insert(&agent, key, v.clone());
        }
        Ok(v)
    });
    Ok(VectorBranch {
        handle: Some(handle),
        space,
        timing: Some(timing),
        cut_us,
    })
}

/// Stamps the end of the embedding job whichever way it leaves.
struct EndOnDrop(Arc<trace::EmbedTiming>);

impl Drop for EndOnDrop {
    fn drop(&mut self) {
        if let Ok(mut e) = self.0.ended.lock() {
            *e = Some(Instant::now());
        }
    }
}

/// Starts the vector branch for this call, or records why there is none.
fn begin_vector(ctx: &Ctx, wanted: bool, as_of: bool, query: &str, degraded: &mut Vec<String>) -> Result<VectorBranch, ApiError> {
    if wanted && !query.trim().is_empty() {
        if as_of {
            degraded.push("vector_as_of".to_string());
        } else {
            return start_vector(ctx, query, degraded);
        }
    }
    Ok(VectorBranch::off())
}

/// Waits for the embedding until `until` (`now` polls).
fn embedded(b: &VectorBranch, until: Instant) -> Embedded {
    let Some(h) = &b.handle else { return Embedded::Failed };
    match h.wait_until(until) {
        Some(Ok(v)) => Embedded::Ready(v),
        Some(Err(_)) => Embedded::Failed,
        None => Embedded::NotYet,
    }
}

/// A vector hit: the memory and its cosine.
type VectorHit = (MemRid, f64);

/// The vector generator over the query vector: up to `size` memory rids by exact cosine.
fn vector_search(
    ctx: &Ctx,
    txn: &dyn ReadTxn,
    f: &MemoryFilter,
    space: &str,
    v: &[f32],
    deep: bool,
    size: usize,
) -> Result<Result<Vec<VectorHit>, &'static str>, ApiError> {
    let agent = ctx.agent()?.clone();
    let q = VectorQuery {
        space,
        vector: v,
        k: size,
        filter: f,
        deep,
    };
    Ok(match ctx.engine.codes.search(&agent, txn, &q)? {
        Some(hits) => Ok(hits.into_iter().map(|h| (h.0, f64::from(h.1))).collect()),
        None => Err("vector_unavailable"),
    })
}

/// `deadline_exceeded` when an explicit `deadline_ms` has passed.
fn check_deadline(hard: Option<Instant>) -> Result<(), ApiError> {
    if hard.is_some_and(|h| Instant::now() > h) {
        return Err(ApiError::new(
            agent_memory_proto::v1::ErrorCode::DeadlineExceeded,
            "the lexical or graph generator was not done by the call's deadline",
        ));
    }
    Ok(())
}

pub fn handle(ctx: &mut Ctx, input: &[u8]) -> Result<Output, ApiError> {
    let input: RecallInput = decode_input(input)?;
    let query = input.query.clone().unwrap_or_default();
    if query.len() > MAX_QUERY {
        return Err(ApiError::invalid("query", "query is at most 2,000 bytes"));
    }
    if query.trim().is_empty() && input.about.is_empty() {
        return Err(ApiError::invalid("query", "recall needs a query or about"));
    }
    if input.about.len() > MAX_ABOUT {
        return Err(ApiError::invalid("about", "about holds at most 32 entities"));
    }
    let max_tokens = input.max_tokens.unwrap_or(DEFAULT_MAX_TOKENS);
    if max_tokens == 0 || max_tokens > MAX_MAX_TOKENS {
        return Err(ApiError::invalid("max_tokens", "max_tokens is 1 to 8,000"));
    }
    let k = input.k.unwrap_or(DEFAULT_K);
    if k == 0 || k > MAX_K {
        return Err(ApiError::invalid("k", "k is 1 to 100"));
    }
    let mut kinds = Vec::new();
    for (i, w) in input.kinds.iter().enumerate() {
        kinds.push(Kind::from_wire(*w).ok_or_else(|| ApiError::invalid(format!("kinds[{i}]"), "unknown kind"))?);
    }
    let inc = input.include.unwrap_or_default();
    let (inc_conflicts, inc_untrusted, inc_memories) = (
        inc.conflicts.unwrap_or(true),
        inc.untrusted.unwrap_or(true),
        inc.memories.unwrap_or(true),
    );
    let as_of = input.as_of.as_ref().map(timestamp_ms);
    let t = as_of.unwrap_or(ctx.now);
    let mut filter = MemoryFilter::current(ctx.now);
    if let Some(a) = as_of {
        filter.at = TimeSel::AsOf(a);
    }
    filter.own_trajectory = ctx.meta.trajectory.clone();
    if !inc_untrusted {
        filter.min_trust = Some(Trust::Agent);
    }
    let gens = ctx.engine.recall_generators();
    let store = ctx.store()?.clone();
    let txn = store.read()?;
    let txn = txn.as_ref();
    let rc = ctx.engine.recall_config();
    let tracing = ctx.engine.recall_trace_on();
    let mut tr = trace::RecallTrace::default();
    let mut degraded: Vec<String> = Vec::new();
    // Experiment (`recall.embed_first`): the embedding is queued before spotting and the rules.
    let mut vb = VectorBranch::off();
    let mut vb_started = false;
    if rc.embed_first {
        vb = begin_vector(ctx, gens.vector, as_of.is_some(), &query, &mut degraded)?;
        vb_started = true;
        tr.pre_embed_us = trace::us(ctx.started.elapsed());
    }

    // Seeds: explicit, spotted, touched (the only ones that deliver rules).
    // An explicit name that resolves to nothing seeds nothing (it is not reported); an ambiguous one
    // seeds every match with its weight split, as spotting does. The weak seeds (the session's
    // workspace repository, session focus) are added below.
    let mut set = SeedSet { seeds: vec![] };
    // `.` is the session's workspace repository (recall §2.2); without a workspace it seeds nothing.
    let about_names: Vec<String> = input.about.iter().filter(|n| n.as_str() != ".").cloned().collect();
    if about_names.len() != input.about.len() {
        if let Some(n) = ctx
            .meta
            .workspace
            .as_deref()
            .map(|w| focus::workspace_node(txn, w))
            .transpose()?
            .flatten()
        {
            set.add(n, 1.0);
        }
    }
    resolve_all(txn, &about_names, 1.0, &mut set)?;
    for s in spot(txn, &query)? {
        set.add(s.node, s.weight);
    }
    let touched: Vec<String> = input.touched.as_ref().map(|t| t.entities.clone()).unwrap_or_default();
    resolve_all(txn, &touched, 0.5, &mut set)?;
    let rule_seeds: Vec<NodeRid> = set.seeds.iter().map(|(n, _)| n.rid).collect();
    // Weak seeds (recall §2.3): the workspace repository at 0.2 and the session's focus, up to 0.3.
    // They rank through the graph generator and never deliver rules.
    let mut weak: Vec<(NodeRid, f64)> = Vec::new();
    if let Some(n) = ctx
        .meta
        .workspace
        .as_deref()
        .map(|w| focus::workspace_node(txn, w))
        .transpose()?
        .flatten()
    {
        weak.push((n.rid, focus::WORKSPACE_WEIGHT));
    }
    if let Some(sid) = ctx.session_id() {
        weak.extend(ctx.engine.focus.seeds(ctx.agent()?, &sid));
    }
    weak.retain(|w| !rule_seeds.contains(&w.0));

    // Rules and conflicts by the walk from the seeds.
    let rules = walk::rules_at(txn, t)?;
    let starts: Vec<(Key, String)> = set.seeds.iter().map(|(n, _)| (Key::Node(n.rid), n.name.clone())).collect();
    let mut walk_filter = MemoryFilter::current(ctx.now);
    walk_filter.at = filter.at;
    let w = walk::walk(txn, &walk_filter, &starts, &[], 3)?;
    let delivered = walk::deliver(&rules, &rule_seeds, &w);
    let conflicts = if inc_conflicts { walk::conflicts(&rules, &w) } else { vec![] };
    let mut warnings = Vec::new();
    let contradiction = delivered.iter().any(|a| {
        delivered.iter().any(|b| {
            a.rule.target.is_some()
                && a.rule.target == b.rule.target
                && a.rule.rule.polarity == Some(Polarity::Forbid)
                && b.rule.rule.polarity == Some(Polarity::Require)
        })
    });
    if contradiction {
        warnings.push("rule_contradiction".to_string());
    }

    // Generators. A recall of named kinds draws more candidates per generator when the facts
    // generator is on (tuning, I3), since most of the store's other memories are of other kinds.
    let tuning = ctx.engine.recall_tuning();
    let gsize = if !kinds.is_empty() && tuning.facts.generator_size > GENERATOR_SIZE {
        tuning.facts.generator_size
    } else {
        GENERATOR_SIZE
    };
    // The deadline (recall §3.5): `D` is the call's `deadline_ms`, else `recall.deadline_ms`; the
    // cut-off is `D − R`. An explicit deadline that L or G misses answers `deadline_exceeded`.
    let d_ms = ctx.meta.deadline_ms.map(u64::from).unwrap_or(rc.deadline_ms).max(1);
    let cutoff = ctx.started + Duration::from_millis(d_ms.saturating_sub(rc.fusion_reserve_ms));
    let hard = ctx.meta.deadline_ms.map(|d| ctx.started + Duration::from_millis(u64::from(d)));
    // Everything starts at once: the query embedding is queued before L runs.
    if !vb_started {
        vb = begin_vector(ctx, gens.vector, as_of.is_some(), &query, &mut degraded)?;
        tr.pre_embed_us = trace::us(ctx.started.elapsed());
    }
    tr.cut_us = vb.cut_us;
    let lex_started = Instant::now();
    let lex = if gens.lexical && !query.trim().is_empty() {
        let mut lc = ctx.engine.lexical_config();
        if let Some(n) = rc.lexical_max_terms {
            lc.max_terms = n.clamp(1, lexical::MAX_TERMS);
        }
        lexical::search(txn, &filter, &query, gsize as u32, &lc)?
    } else {
        lexical::LexResult::default()
    };
    tr.lexical_us = trace::us(lex_started.elapsed());
    if lex.windowed {
        warnings.push("lexical_window".to_string());
    }
    let mut rows: HashMap<MemRid, Memory> = HashMap::new();
    let l_list: Vec<MemRid> = lex.hits.iter().map(|(m, _)| m.rid).collect();
    for (m, _) in &lex.hits {
        rows.insert(m.rid, m.clone());
    }
    if let Some(d) = ctx.engine.recall_delay() {
        std::thread::sleep(d);
    }
    check_deadline(hard)?;
    // The graph's second wave starts now with whatever V has by then (`graph_waits_for_vector`
    // waits for it, until the cut-off, so that the answer does not depend on timing).
    let mut v_list: Vec<MemRid> = vec![];
    // The vector hits with their cosines: the importance gate reads how close each is to the top.
    let mut v_hits: Vec<(MemRid, f64)> = vec![];
    if vb.active() {
        let until = if rc.graph_waits_for_vector { cutoff } else { Instant::now() };
        match embedded(&vb, until) {
            Embedded::Ready(v) => {
                tr.embed_ready_after_l = true;
                let t = Instant::now();
                match vector_search(ctx, txn, &filter, &vb.space, &v, input.deep, gsize)? {
                    Ok(list) => {
                        v_list = list.iter().map(|x| x.0).collect();
                        v_hits = list;
                    }
                    Err(why) => degraded.push(why.to_string()),
                }
                tr.v_search_us += trace::us(t.elapsed());
                vb.handle = None;
            }
            Embedded::Failed => {
                degraded.push("vector_unavailable".to_string());
                vb.handle = None;
            }
            Embedded::NotYet => {}
        }
    }
    let mut g_list = Vec::new();
    let graph_started = Instant::now();
    if gens.graph {
        let mut seeds: Vec<Seed> = set.seeds.iter().map(|(n, w)| Seed { node: n.rid, weight: *w }).collect();
        for (node, w) in &weak {
            match seeds.iter_mut().find(|s| s.node == *node) {
                Some(s) => s.weight = s.weight.max(*w),
                None => seeds.push(Seed { node: *node, weight: *w }),
            }
        }
        // Vector-seeded entities: those mentioned by the top 5 of L ∪ V, at 0.3 (they rank only).
        let fused = rank::rrf(&[(&l_list, 1.0), (&v_list, 1.0)], &ctx.engine.fusion_config());
        let mut top: Vec<(MemRid, f64)> = fused.into_iter().collect();
        top.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        let top: Vec<MemRid> = top.into_iter().take(5).map(|x| x.0).collect();
        let mut extra: Vec<NodeRid> = txn.mentions_in(&top)?.into_iter().map(|m| m.node).collect();
        extra.sort();
        extra.dedup();
        for n in extra {
            if !seeds.iter().any(|s| s.node == n) {
                seeds.push(Seed { node: n, weight: 0.3 });
            }
        }
        g_list = graph::spread(txn, &filter, &seeds, gsize)?.into_iter().map(|x| x.0).collect();
    }
    tr.graph_us = trace::us(graph_started.elapsed());
    check_deadline(hard)?;
    // The vector branch still running: wait for it until the cut-off, then leave it out. The
    // embedding itself goes on and fills the cache.
    let wait_started = Instant::now();
    let v_before_wait = tr.v_search_us;
    if vb.active() {
        match embedded(&vb, cutoff) {
            Embedded::Ready(v) => {
                let t = Instant::now();
                match vector_search(ctx, txn, &filter, &vb.space, &v, input.deep, gsize)? {
                    Ok(list) => {
                        v_list = list.iter().map(|x| x.0).collect();
                        v_hits = list;
                    }
                    Err(why) => degraded.push(why.to_string()),
                }
                tr.v_search_us += trace::us(t.elapsed());
            }
            Embedded::Failed => degraded.push("vector_unavailable".to_string()),
            Embedded::NotYet => {
                if let Some(h) = &vb.handle {
                    h.abandon();
                }
                degraded.push("vector_late".to_string());
                tr.late = true;
            }
        }
    }
    tr.wait_us = trace::us(wait_started.elapsed()).saturating_sub(tr.v_search_us - v_before_wait);
    let fuse_started = Instant::now();
    let missing: Vec<MemRid> = v_list.iter().chain(&g_list).filter(|r| !rows.contains_key(r)).copied().collect();
    for m in txn.memories(&missing)? {
        rows.insert(m.rid, m);
    }
    let mut cfg = ctx.engine.fusion_config();
    if tuning.advice_active() && tuning::is_advice_request(&query) {
        cfg.w_vector *= tuning.advice.vector_scale;
        cfg.w_lexical *= tuning.advice.lexical_scale;
    }
    let cues = if tuning.temporal_active() {
        temporal::spot(&query, t)
    } else {
        temporal::TimeCues::default()
    };
    let fused = rank::rrf(&[(&l_list, cfg.w_lexical), (&v_list, cfg.w_vector), (&g_list, cfg.w_graph)], &cfg);
    // `R` reads the activation columns of the candidates only (one query).
    let mut acts: HashMap<MemRid, crate::model::activation::Activation> = {
        let rids: Vec<MemRid> = fused.keys().copied().collect();
        txn.activations(&rids)?.into_iter().collect()
    };
    // `I` ranks only when `recall.salience_factor` is on (AM-ADR-90); the bench levers still apply.
    let factor_switches = tuning::FactorTuning {
        no_salience: tuning.factors.no_salience || !rc.salience_factor,
        ..tuning.factors
    };
    // Importance breaks near-ties only (recall §3.2): RRF keeps ranks, not margins, so `I` is
    // scaled by how close the memory's own lexical or vector score is to the best of its list.
    let lex_scores: Vec<(MemRid, f64)> = lex.hits.iter().map(|(m, s)| (m.rid, *s)).collect();
    let closeness = rank::closeness(&lex_scores, &v_hits);
    let mut scored: Vec<(Memory, f64)> = Vec::with_capacity(fused.len());
    let mut seen = HashSet::new();
    for (rid, r) in fused {
        let Some(m) = rows.get(&rid) else { continue };
        if !seen.insert(rid) || m.is_rule() || !filter.admits(m) || (!kinds.is_empty() && !kinds.contains(&m.kind())) {
            continue;
        }
        let gate = rank::importance_gate(closeness.get(&rid).copied().unwrap_or(0.0));
        scored.push((m.clone(), r * rank::factors_gated(m, t, acts.get(&rid), &factor_switches, gate)));
    }
    if tuning.neighbours.top > 0 {
        let mut order: Vec<usize> = (0..scored.len()).collect();
        order.sort_by(|&a, &b| scored[b].1.total_cmp(&scored[a].1).then(scored[a].0.rid.cmp(&scored[b].0.rid)));
        let mut want: HashMap<MemRid, (Option<String>, f64)> = HashMap::new();
        for &i in order.iter().take(tuning.neighbours.top) {
            let (m, s) = &scored[i];
            for rid in [m.rid.0.checked_sub(1), m.rid.0.checked_add(1)].into_iter().flatten() {
                let e = want.entry(MemRid(rid)).or_insert((m.session.clone(), 0.0));
                if e.1 < s * tuning.neighbours.decay {
                    *e = (m.session.clone(), s * tuning.neighbours.decay);
                }
            }
        }
        want.retain(|r, _| !seen.contains(r));
        let rids: Vec<MemRid> = want.keys().copied().collect();
        acts.extend(txn.activations(&rids)?);
        for m in txn.memories(&rids)? {
            let Some((session, s)) = want.get(&m.rid) else { continue };
            if m.session.is_some()
                && m.session == *session
                && !m.is_rule()
                && filter.admits(&m)
                && (kinds.is_empty() || kinds.contains(&m.kind()))
            {
                let f = rank::factors_gated(&m, t, acts.get(&m.rid), &factor_switches, 0.0);
                seen.insert(m.rid);
                scored.push((m, s * f));
            }
        }
    }
    if tuning.temporal_active() && !cues.is_empty() {
        let (lo, hi) = scored
            .iter()
            .fold((i64::MAX, i64::MIN), |a, x| (a.0.min(x.0.valid_from), a.1.max(x.0.valid_from)));
        for (m, s) in scored.iter_mut() {
            if tuning.temporal.window > 0.0 && !cues.windows.is_empty() {
                *s *= temporal::window_boost(&cues, m.valid_from, tuning.temporal.window);
            }
            if let Some(o) = cues.order {
                *s *= tuning::order_factor(o, m.valid_from, lo, hi, tuning.temporal.order);
            }
        }
    }
    // The factors the cross-encoder must not undo, by memory: `U` (C2) and the feedback demotion
    // (F1). They are applied again to the reordered scores (recall §3.7).
    let mut rescaled: HashMap<MemRid, f64> = HashMap::new();
    // C2: `U` for rated preferences and lessons (recall §11); 1.0 for every other memory.
    {
        let rids: Vec<MemRid> = scored
            .iter()
            .filter(|(m, _)| crate::model::utility::applies(m.kind()))
            .map(|(m, _)| m.rid)
            .collect();
        if !rids.is_empty() {
            let us: HashMap<MemRid, crate::model::utility::Utility> = txn.utilities(&rids)?.into_iter().collect();
            if us.values().any(|u| u.obs > 0) {
                let n = crate::write::utility::events(txn)?;
                for (m, s) in scored.iter_mut() {
                    if let Some(u) = us.get(&m.rid) {
                        let f = u.factor(n);
                        *s *= f;
                        if f != 1.0 {
                            rescaled.insert(m.rid, f);
                        }
                    }
                }
            }
        }
    }
    // F1: feedback marks. `D`, the smallest `d` of the open marks that apply to this question,
    // multiplies the score (demoted, never hidden); a mark still strong enough is named to the agent.
    let mut marked: HashMap<MemRid, crate::model::feedback::FeedbackMark> = HashMap::new();
    {
        let rids: Vec<MemRid> = scored.iter().map(|(m, _)| m.rid).collect();
        let marks = txn.feedback_marks(&rids)?;
        if !marks.is_empty() {
            let q = crate::model::feedback::query_terms(&query);
            let mut by: HashMap<MemRid, Vec<crate::model::feedback::FeedbackMark>> = HashMap::new();
            for m in marks {
                by.entry(m.memory).or_default().push(m);
            }
            for (m, s) in scored.iter_mut() {
                let Some(ms) = by.get(&m.rid) else { continue };
                let (d, mark) = crate::model::feedback::demotion(ms, &q, t);
                *s *= d;
                if d < 1.0 {
                    *rescaled.entry(m.rid).or_insert(1.0) *= d;
                }
                if let Some(mark) = mark.filter(|_| d < crate::model::feedback::SHOW_BELOW) {
                    marked.insert(m.rid, mark.clone());
                }
            }
        }
    }
    let mut notes: HashMap<MemRid, String> = marked.iter().map(|(r, m)| (*r, crate::model::feedback::note(m))).collect();
    let mut ranked = tuning::diversify(rank::collapse(scored), &tuning.diversity);
    // The cross-encoder (recall §3.7): the top `rerank_top` reordered by the best model whose
    // budget fits before the call's deadline (without one, the server's deadline but at least the
    // 99 ms end-to-end target), else by the fast one.
    let rerank_top = tuning.rerank_top.unwrap_or(rc.rerank_top);
    if rerank_top > 0 {
        let deadline = hard.unwrap_or(ctx.started + Duration::from_millis(d_ms.max(RECALL_TARGET_MS)));
        let mut choices = Vec::new();
        if let Some(r) = ctx.engine.reranker_best.as_deref() {
            choices.push(rerank::Choice {
                model: r,
                budget: Duration::from_millis(rc.rerank_best_budget_ms),
            });
        }
        if let Some(r) = ctx.engine.reranker.as_deref() {
            choices.push(rerank::Choice {
                model: r,
                budget: Duration::from_millis(rc.rerank_budget_ms),
            });
        }
        let rr_started = Instant::now();
        let outcome = rerank::apply(
            &choices,
            &query,
            &mut ranked,
            |m: &Memory| m.text.as_str(),
            rerank_top,
            Some(deadline),
        );
        tr.rerank_us = trace::us(rr_started.elapsed());
        if let rerank::Outcome::Done { n, .. } = outcome {
            // A rated lesson keeps its `U` and a memory marked not relevant stays demoted (F1): the
            // new score is scaled again.
            rerank::demote(&mut ranked[..n], |m: &Memory| rescaled.get(&m.rid).copied());
        }
        match outcome {
            rerank::Outcome::Late => degraded.push("rerank_late".to_string()),
            rerank::Outcome::Unavailable => degraded.push("rerank_unavailable".to_string()),
            rerank::Outcome::Done { .. } | rerank::Outcome::Skipped => {}
        }
    }
    // T1-A6: a memory learned in another thread names it (after the cross-encoder, so the top `k` is final).
    if rc.source_tag {
        sources::tag(txn, &ranked, k as usize, ctx.session_id().as_deref(), &mut notes)?;
    }
    // REMINDERS: watchpoints on the seeds (explicit, spotted, touched) and the touched files and
    // tools (recall §14).
    let (files, tools) = input
        .touched
        .as_ref()
        .map(|t| (t.files.clone(), t.tools.clone()))
        .unwrap_or_default();
    let reminders = crate::read::reminders::lines(txn, &rule_seeds, &files, &tools)?;
    // The episode generator E is kept apart from the fusion (recall §3.1): its snippets get their
    // own share of the budget in the packer.
    let snippets = if inc.episodes.unwrap_or(true) && !query.trim().is_empty() {
        episodes::generate(txn, &query, &rule_seeds)?
    } else {
        vec![]
    };
    // RELATIONSHIP lines (recall §10 step 3): the relationship core memory of each spotted person or
    // agent, at most 2; they appear only in the text.
    let mut relationship: Vec<String> = Vec::new();
    for (n, _) in &set.seeds {
        if relationship.len() < 2 && matches!(n.kind.as_str(), "person" | "agent") {
            if let Some(c) = txn.relationship(n.rid)? {
                let w = crate::identity::wire::core_to_wire(txn, &c)?;
                relationship.push(format!("- {} {}", c.r#ref, crate::sanitize::for_render(&w.text)));
            }
        }
    }
    let packed = pack::pack(
        &delivered,
        &conflicts,
        &reminders,
        ranked,
        &lex.unmatched,
        k as usize,
        max_tokens,
        &relationship,
        &snippets,
        as_of.unwrap_or(t),
        &notes,
    );
    if packed.rules_over_budget {
        warnings.push("rules_over_budget".to_string());
    }
    if let Some(sid) = ctx.session_id() {
        ctx.engine.focus.touch(ctx.agent()?, &sid, &rule_seeds);
    }
    let mut out = RecallOutput {
        rules: delivered.iter().map(|d| d.to_wire()).collect(),
        conflicts,
        unmatched_terms: lex.unmatched.clone(),
        evidence: packed.evidence.iter().map(episodes::Snippet::to_wire).collect(),
        ..Default::default()
    };
    // Side effects (ingestion §3.8): what was shown, and a `recalled` event; written later, in the
    // lane, at the lowest priority. The answer never waits for them.
    {
        let scope = match (ctx.meta.trajectory.as_deref().filter(|t| !t.is_empty()), ctx.session_id()) {
            (Some(t), _) => Some(format!("t:{t}")),
            (None, Some(s)) => Some(format!("s:{s}")),
            (None, None) => None,
        };
        let mut effects: Vec<crate::runtime::side_effects::Effect> = Vec::new();
        if let Some(scope) = scope {
            for (i, (m, _)) in packed.memories.iter().enumerate() {
                effects.push(crate::runtime::side_effects::Effect::Exposure {
                    scope: scope.clone(),
                    rid: m.rid,
                    rank: i as u32 + 1,
                });
            }
        }
        effects.push(crate::runtime::side_effects::Effect::Recalled {
            refs: packed.memories.iter().take(20).map(|(m, _)| m.r#ref.clone()).collect(),
            query_hash: blake3::hash(query.as_bytes()).to_hex()[..16].to_string(),
            session: ctx.session_id(),
            at: ctx.now,
        });
        ctx.engine.side_effects.push(ctx.agent()?, effects);
    }
    if inc_memories {
        for (m, score) in &packed.memories {
            let mut wm = memory_to_wire(m, txn, None)?;
            wm.score = Some(*score as f32);
            wm.feedback = marked.get(&m.rid).map(|f| agent_memory_proto::v1::FeedbackMark {
                verdict: match f.verdict {
                    crate::model::feedback::MarkVerdict::Harmful => agent_memory_proto::v1::UseVerdict::Harmful as i32,
                    crate::model::feedback::MarkVerdict::Irrelevant => agent_memory_proto::v1::UseVerdict::Irrelevant as i32,
                },
                scope: if f.any {
                    agent_memory_proto::v1::FeedbackScope::Any as i32
                } else {
                    agent_memory_proto::v1::FeedbackScope::Query as i32
                },
                at: Some(agent_memory_proto::time::ms_timestamp(f.at)),
            });
            out.memories.push(wm);
        }
    }
    if ctx.render_text() {
        out.text = packed.text.clone();
    }
    let mut o = Output::new(&out);
    o.text = Some(packed.text);
    o.tokens = Some(packed.tokens);
    o.truncated = packed.truncated;
    o.dropped = packed.dropped;
    o.degraded = degraded;
    o.warnings = warnings;
    if tracing {
        tr.fuse_pack_us = trace::us(fuse_started.elapsed());
        tr.total_us = trace::us(ctx.started.elapsed());
        tr.embed_timing = vb.timing.clone();
        tr.received = Some(ctx.started);
        if let Some(t) = &vb.timing {
            let at = |x: Instant| trace::us(x.saturating_duration_since(ctx.started));
            let begun = t.begun.lock().ok().and_then(|b| *b);
            let ended = t.ended.lock().ok().and_then(|e| *e);
            if let Some(b) = begun {
                tr.embed_queue_us = trace::us(b.saturating_duration_since(t.submitted));
                if let Some(e) = ended {
                    tr.embed_run_us = trace::us(e.saturating_duration_since(b));
                    tr.embed_done_at_us = Some(at(e));
                }
            }
        }
        ctx.engine.put_recall_trace(tr);
    }
    Ok(o)
}
