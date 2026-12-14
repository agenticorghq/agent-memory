//! `recall` (interfaces §8.2, recall §3): relevant memories for a question or a task step.
//!
//! Seeds: explicit (`about`, 1.0), spotted in the query (0.7) and touched
//! (`touched.entities`, 0.5). Rules: those whose target or `applies_to` is one of these seeds, or
//! whose target the conflict walk from them reaches (never from weak or vector-seeded entities,
//! AM-ADR-56), with the walk's conflicts. Generators: lexical L (frequent-term shape, storage
//! §10.3), vector V (the resident code index; off with `as_of` or without a ready embedder, listed
//! in `meta.degraded`) and graph G (spreading activation from the seeds and the entities of the
//! top 5 of L ∪ V); weighted RRF, the P1a factors, collapse, then packing within `k` and
//! `max_tokens`. Episodes, relationship memories, reminders and anchors arrive with P1b.

mod chronology;
pub mod dates;
mod decision;
pub mod episodes;
pub mod focus;
pub mod graph;
mod history;
pub mod pack;
pub mod rank;
pub mod rated;
pub mod rerank;
mod seeds;
pub mod sources;
pub mod temporal;
pub mod trace;
pub mod tuning;
mod vector;

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use agent_memory_proto::time::timestamp_ms;
use agent_memory_proto::v1::{RecallInput, RecallOutput};

use crate::dispatch::{decode_input, Ctx, Output};
use crate::error::ApiError;
use crate::model::enums::{Kind, RuleScope, Status, Trust};
use crate::model::memory_to_wire;
use crate::read::lexical;
use crate::read::walk::{self, Key};
use crate::storage::*;
use graph::Seed;
use seeds::SeedSet;
use vector::{begin_vector, embedded, vector_search, Embedded, VectorBranch};

/// Candidates per generator (recall §3.1).
pub const GENERATOR_SIZE: usize = 50;
pub const DEFAULT_MAX_TOKENS: u32 = 1_000;
pub const MAX_MAX_TOKENS: u32 = 32_000;
pub const DEFAULT_K: u32 = 20;
pub const MAX_K: u32 = 200;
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
    handle_attempt(ctx, input, true, None)
}

fn checkout_recall<'s>(
    store: &'s dyn Store,
    remaining: &mut Duration,
    hard: Option<Instant>,
) -> Result<(Box<dyn ReadTxn + 's>, bool), ApiError> {
    let started = Instant::now();
    let deadline_error = || {
        ApiError::new(
            agent_memory_proto::v1::ErrorCode::DeadlineExceeded,
            "recall could not acquire its evidence snapshot by the call's deadline",
        )
    };
    if hard.is_some_and(|h| started >= h) {
        return Err(deadline_error());
    }
    let wait = hard.map_or(*remaining, |h| (*remaining).min(h.saturating_duration_since(started)));
    let result = store.read_recall_with_wait(wait);
    let acquired = Instant::now();
    *remaining = remaining.saturating_sub(acquired.duration_since(started));
    if hard.is_some_and(|h| acquired >= h) {
        return Err(deadline_error());
    }
    Ok(result?)
}

fn handle_attempt(ctx: &mut Ctx, input_bytes: &[u8], retry: bool, split_budget: Option<Duration>) -> Result<Output, ApiError> {
    let input: RecallInput = decode_input(input_bytes)?;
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
        return Err(ApiError::invalid("max_tokens", "max_tokens is 1 to 32,000"));
    }
    let k = input.k.unwrap_or(DEFAULT_K);
    if k == 0 || k > MAX_K {
        return Err(ApiError::invalid("k", "k is 1 to 200"));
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
    let vector_as_of = input.known_at_revision.is_some() || as_of.is_some();
    let can_prepare = gens.vector && !vector_as_of && !query.trim().is_empty() && ctx.engine.embedder.is_some();
    let rc = ctx.engine.recall_config();
    // The deadline (recall §3.5): `D` is the call's `deadline_ms`, else `recall.deadline_ms`; the
    // cut-off is `D − R`. An explicit deadline that L or G misses answers `deadline_exceeded`.
    let d_ms = ctx.meta.deadline_ms.map(u64::from).unwrap_or(rc.deadline_ms).max(1);
    let cutoff = ctx.started + Duration::from_millis(d_ms.saturating_sub(rc.fusion_reserve_ms));
    let hard = ctx.meta.deadline_ms.map(|d| ctx.started + Duration::from_millis(u64::from(d)));
    let tracing = ctx.engine.recall_trace_on();
    let mut tr = trace::RecallTrace::default();
    let mut degraded: Vec<String> = Vec::new();
    let mut vb = VectorBranch::off();
    let mut vb_started = false;
    let mut prepared = None;
    let mut admitted_epoch = None;
    let mut split = split_budget.is_some();
    let mut remaining = split_budget.unwrap_or(READER_WAIT);
    let checkout = tracing.then(Instant::now);
    let (mut snapshot, pressured) = if can_prepare || split {
        checkout_recall(store.as_ref(), &mut remaining, hard)?
    } else {
        (store.read_recall()?, false)
    };
    let mut acquired = tracing.then(Instant::now);
    if let (Some(checkout), Some(acquired)) = (checkout, acquired) {
        tr.reader_wait_us = trace::us(acquired.duration_since(checkout));
    }
    if pressured && can_prepare && Instant::now() < cutoff {
        let epoch = crate::model::forget::privacy_epoch(snapshot.as_ref())?;
        vb = begin_vector(ctx, true, false, &query, epoch, ctx.query_cache_ticket.as_ref(), &mut degraded)?;
        vb_started = true;
        tr.pre_embed_us = trace::us(ctx.started.elapsed());
        if vb.submitted() {
            // The first snapshot admitted only the query job. Wait up to the original cutoff
            // outside it, then collect all evidence from the next snapshot.
            drop(snapshot);
            split = true;
            let released = Instant::now();
            if let Some(acquired) = acquired {
                tr.reader_hold_us = trace::us(released.duration_since(acquired));
            }
            match vb.wait_for_preparation(cutoff) {
                Embedded::NotYet => {
                    vb.abandon();
                    degraded.push("vector_late".to_string());
                    tr.late = true;
                }
                outcome => prepared = Some(outcome),
            }
            let checkout = Instant::now();
            tr.wait_us = trace::us(checkout.duration_since(released));
            snapshot = match checkout_recall(store.as_ref(), &mut remaining, hard) {
                Ok((snapshot, _)) => snapshot,
                Err(error) => {
                    vb.abandon();
                    return Err(error);
                }
            };
            acquired = tracing.then(Instant::now);
            if let Some(acquired) = acquired {
                tr.reader_wait_us += trace::us(acquired.duration_since(checkout));
            }
            admitted_epoch = Some(epoch);
        }
    }
    let txn = snapshot.as_ref();
    let latest = txn.knowledge_revision()?;
    let knowledge = input.known_at_revision.map(Revision).unwrap_or(latest);
    if knowledge > latest || (knowledge != latest && knowledge < txn.knowledge_cutover()?) {
        return Err(ApiError::invalid(
            "known_at_revision",
            "knowledge revision is unavailable for this store",
        ));
    }
    // Pin the generator set as well as the data. A later unrelated commit
    // must not change an explicit revision query from hybrid to lexical.
    let historical = input.known_at_revision.is_some();
    let privacy = crate::read::privacy::Privacy::load(txn)?;
    if admitted_epoch.is_some_and(|epoch| privacy.epoch() != epoch) {
        drop(snapshot);
        vb.abandon();
        drop(prepared);
        if retry {
            return handle_attempt(ctx, input_bytes, false, Some(remaining));
        }
        return Err(ApiError::busy_because("privacy state changed during recall", 100));
    }
    let scope = EpisodeEvidenceScope {
        effective_at: t,
        knowledge_revision: knowledge,
        include_untrusted: inc.untrusted == Some(true),
    };
    if historical {
        degraded.push("historical_assertions".into());
    }
    // Experiment (`recall.embed_first`): the embedding is queued before spotting and the rules.
    if rc.embed_first && !vb_started {
        vb = begin_vector(
            ctx,
            gens.vector,
            vector_as_of,
            &query,
            privacy.epoch(),
            ctx.query_cache_ticket.as_ref(),
            &mut degraded,
        )?;
        vb_started = true;
        tr.pre_embed_us = trace::us(ctx.started.elapsed());
    }

    let spot_started = Instant::now();
    // `.` is the session's workspace repository (recall §2.2); without a workspace it seeds nothing.
    let workspace = ctx
        .meta
        .workspace
        .as_deref()
        .map(|w| focus::workspace_node(txn, w))
        .transpose()?
        .flatten();
    let explicit_workspace = workspace.as_ref().filter(|_| input.about.iter().any(|name| name == ".")).cloned();
    let touched = input.touched.as_ref().map_or(&[][..], |t| t.entities.as_slice());
    let set = SeedSet::resolve(txn, &query, &input.about, touched, explicit_workspace, &privacy)?;
    let scoped_privacy = privacy.with_hidden_nodes(&set.excluded);
    let rule_seeds: Vec<NodeRid> = set.seeds.iter().map(|(n, _)| n.rid).collect();
    // Weak seeds (recall §2.3): the workspace repository at 0.2 and the session's focus, up to 0.3.
    // They rank through the graph generator and never deliver rules.
    let mut weak: Vec<(NodeRid, f64)> = Vec::new();
    if let Some(n) = workspace {
        weak.push((n.rid, focus::WORKSPACE_WEIGHT));
    }
    if let Some(sid) = ctx.session_id() {
        weak.extend(ctx.engine.focus.seeds(ctx.agent()?, &sid));
    }
    weak.retain(|w| !rule_seeds.contains(&w.0) && !scoped_privacy.hides_node(w.0));

    tr.spot_us = trace::us(spot_started.elapsed());
    // Rules and conflicts by the walk from the seeds.
    let walk_started = Instant::now();
    // Current policy survives a historical fact query. Unversioned graph paths cannot
    // authorize historical evidence. Direct and mandatory policy remain available.
    let mut rules = privacy.filter_rules(txn, walk::rules_at(txn, ctx.now)?)?;
    set.retain_rules(txn, &mut rules, &scoped_privacy)?;
    let starts: Vec<(Key, String)> = set.seeds.iter().map(|(n, _)| (Key::Node(n.rid), n.name.clone())).collect();
    let mut walk_filter = MemoryFilter::current(ctx.now);
    walk_filter.at = filter.at;
    walk_filter.min_trust = filter.min_trust;
    let w = walk::walk_scoped(txn, &walk_filter, &starts, &[], if historical { 0 } else { 3 }, &scoped_privacy)?;
    let mut delivered = walk::deliver(&rules, &rule_seeds, &w);
    for rule in &rules {
        if rule.rule.rule_scope == Some(RuleScope::Always)
            && rule.rule.status == Status::Active
            && !delivered.iter().any(|d| d.rule.rule.rid == rule.rule.rid)
        {
            delivered.push(walk::Delivery {
                rule: rule.clone(),
                via: agent_memory_proto::v1::RuleVia::Always,
                path: vec![],
            });
        }
    }
    tr.walk_us = trace::us(walk_started.elapsed());
    let conflicts = if inc_conflicts { walk::conflicts(&rules, &w) } else { vec![] };
    let mut warnings = Vec::new();
    if walk::contradiction(&delivered) {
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
    // A call that asks for more memories than 50 gets as many from the vector generator (round 47).
    let vsize = tuning.vector_size(gsize, k as usize);
    // Everything starts at once: the query embedding is queued before L runs.
    if !vb_started {
        vb = begin_vector(
            ctx,
            gens.vector,
            vector_as_of,
            &query,
            privacy.epoch(),
            ctx.query_cache_ticket.as_ref(),
            &mut degraded,
        )?;
        tr.pre_embed_us = trace::us(ctx.started.elapsed());
    }
    tr.cut_us = vb.cut_us;
    let lex_started = Instant::now();
    let mut past = history::Subjects::default();
    let mut lex = if historical {
        past = history::Subjects::from_request(txn, &input.about, &privacy)?;
        history::search(txn, &filter, scope, &query, &mut past, &kinds, gsize)?
    } else if gens.lexical && !query.trim().is_empty() {
        let mut lc = ctx.engine.lexical_config();
        if let Some(n) = rc.lexical_max_terms {
            lc.max_terms = n.clamp(1, lexical::MAX_TERMS);
        }
        lexical::search(txn, &filter, &query, gsize as u32, &lc)?
    } else {
        lexical::LexResult::default()
    };
    let (named, ambiguous, scoped_privacy) = if historical {
        (&past.named, past.ambiguous, std::borrow::Cow::Borrowed(&privacy))
    } else {
        (&set.named, set.ambiguous, scoped_privacy)
    };
    // Never let an inaccessible lexical head become a graph seed.
    if !scoped_privacy.is_empty() {
        let rids: Vec<_> = lex.hits.iter().map(|(m, _)| m.rid).collect();
        let hidden = scoped_privacy.hidden_memories(txn, &rids)?;
        let before = lex.hits.len();
        lex.hits
            .retain(|(m, _)| !hidden.contains(&m.rid) && !scoped_privacy.hides_memory_endpoints(m) && !scoped_privacy.hides_text(&m.text));
        if before > 0 && lex.hits.is_empty() {
            lex.unmatched = lexical::query_terms(&query).into_iter().map(|t| t.written).collect();
        }
    }
    tr.lexical_us = trace::us(lex_started.elapsed());
    if lex.windowed {
        warnings.push(if historical { "knowledge_window" } else { "lexical_window" }.to_string());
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
        match prepared.unwrap_or_else(|| embedded(&vb, until)) {
            Embedded::Ready(v) => {
                tr.embed_ready_after_l = true;
                let t = Instant::now();
                match vector_search(ctx, txn, &filter, &vb.space, &v, input.deep, (gsize, vsize))? {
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
    let mut support = graph::Support::default();
    if gens.graph && !historical && !ambiguous {
        let mut seeds: Vec<Seed> = set.seeds.iter().map(|(n, w)| Seed { node: n.rid, weight: *w }).collect();
        for (node, w) in &weak {
            match seeds.iter_mut().find(|s| s.node == *node) {
                Some(s) => s.weight = s.weight.max(*w),
                None => seeds.push(Seed { node: *node, weight: *w }),
            }
        }
        // Vector-seeded entities: those mentioned by the top 5 of L ∪ V, at 0.3 (they rank only).
        let head = &v_list[..v_list.len().min(gsize)];
        let fused = rank::rrf(&[(&l_list, 1.0), (head, 1.0)], &ctx.engine.fusion_config());
        let mut top: Vec<(MemRid, f64)> = fused.into_iter().collect();
        top.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        let mut top: Vec<MemRid> = top.into_iter().take(5).map(|x| x.0).collect();
        let hidden = scoped_privacy.hidden_memories(txn, &top)?;
        top.retain(|rid| !hidden.contains(rid));
        let mut extra: Vec<NodeRid> = txn.mentions_in(&top)?.into_iter().map(|m| m.node).collect();
        extra.sort();
        extra.dedup();
        for n in extra {
            if !seeds.iter().any(|s| s.node == n) {
                seeds.push(Seed { node: n, weight: 0.3 });
            }
        }
        seeds.retain(|s| !scoped_privacy.hides_node(s.node));
        support = graph::support(txn, &filter, &rule_seeds, &query, &lex.hits, &kinds, &scoped_privacy, scope)?;
        g_list = graph::spread_scoped(txn, &filter, &seeds, gsize, &scoped_privacy)?
            .into_iter()
            .map(|x| x.0)
            .collect();
    }
    tr.graph_us = trace::us(graph_started.elapsed());
    check_deadline(hard)?;
    // The vector branch still running: wait for it until the cut-off, then leave it out. The
    // embedding itself goes on and can fill the cache while its generation is current.
    let wait_started = Instant::now();
    let v_before_wait = tr.v_search_us;
    if vb.active() {
        match embedded(&vb, cutoff) {
            Embedded::Ready(v) => {
                let t = Instant::now();
                match vector_search(ctx, txn, &filter, &vb.space, &v, input.deep, (gsize, vsize))? {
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
                vb.abandon();
                degraded.push("vector_late".to_string());
                tr.late = true;
            }
        }
    }
    tr.wait_us += trace::us(wait_started.elapsed()).saturating_sub(tr.v_search_us - v_before_wait);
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
    // A deep call (round 47): the vector hits past the generators' size join as a tail, and the whole
    // list is fused again at `vector_extra` of its weight. A call of 50 or fewer fuses as before.
    let extra = if vsize > gsize { tuning.vector_extra } else { 0.0 };
    let mut fused = rank::rrf_deep(&l_list, &v_list, &g_list, gsize, extra, &cfg);
    support.add_candidates(&mut rows, &mut fused, g_list.len(), &cfg);
    // `R` reads the activation columns of the candidates only (one query).
    let mut acts: HashMap<MemRid, crate::model::activation::Activation> = if historical {
        HashMap::new()
    } else {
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
    let closeness = rank::closeness(&lex_scores, &v_hits[..v_hits.len().min(gsize)]);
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
    if !historical && tuning.neighbours.top > 0 {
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
    let extracted: Vec<_> = scored
        .iter()
        .filter(|(m, _)| matches!(m.origin, Origin::Extracted | Origin::Capture | Origin::Reflection))
        .map(|(m, _)| m.clone())
        .collect();
    if !extracted.is_empty() {
        let unsupported = crate::read::trace::unsupported_memories(txn, &extracted, scope, &privacy)?;
        scored.retain(|(m, _)| !unsupported.contains(&m.rid));
    }
    if !scoped_privacy.is_empty() {
        let rids: Vec<_> = scored.iter().map(|(m, _)| m.rid).collect();
        let hidden = scoped_privacy.hidden_memories(txn, &rids)?;
        scored
            .retain(|(m, _)| !hidden.contains(&m.rid) && !scoped_privacy.hides_memory_endpoints(m) && !scoped_privacy.hides_text(&m.text));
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
    // The factors the cross-encoder must not undo (recall §3.7): `U` (C2), the feedback demotion
    // (F1) and `S` (a suspect lesson, C3), kept by memory and applied again to the reordered scores.
    let mut rescaled: HashMap<MemRid, f64> = HashMap::new();
    if !historical {
        rated::utility(txn, &mut scored, &mut rescaled)?;
    }
    rated::status(&scored, &mut rescaled);
    let marked = if historical {
        HashMap::new()
    } else {
        rated::feedback(txn, &mut scored, &query, t, &mut rescaled)?
    };
    let mut notes: HashMap<MemRid, String> = marked.iter().map(|(r, m)| (*r, crate::model::feedback::note(m))).collect();
    let mut ranked = tuning::diversify(rank::collapse_with_support(scored, &support), &tuning.diversity);
    // The cross-encoder (recall §3.7): the top `rerank_top` reordered by the best model whose
    // budget fits before the call's deadline (without one, the server's deadline but at least the
    // 99 ms end-to-end target), else by the fast one.
    let (fast_top, best_top) = match tuning.rerank_top {
        Some(n) => (n, n),
        None => (rc.rerank_top, rc.rerank_best_top),
    };
    if fast_top.max(best_top) > 0 {
        let deadline = hard.unwrap_or(ctx.started + Duration::from_millis(d_ms.max(RECALL_TARGET_MS)));
        let choices = rerank::choices(
            ctx.engine.reranker_best.as_deref(),
            ctx.engine.reranker.as_deref(),
            &rc,
            best_top,
            fast_top,
        );
        let rr_started = Instant::now();
        let outcome = rerank::apply(&choices, &query, &mut ranked, |m: &Memory| m.text.as_str(), Some(deadline));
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
    support.prioritize(&mut ranked, k as usize, &marked);
    if rc.source_tag && !historical {
        sources::tag(txn, &ranked, k as usize, ctx.session_id().as_deref(), &mut notes)?;
    }
    // REMINDERS: watchpoints on the seeds (explicit, spotted, touched) and the touched files and
    // tools (recall §14).
    let (files, tools) = input
        .touched
        .as_ref()
        .map(|t| (t.files.clone(), t.tools.clone()))
        .unwrap_or_default();
    let reminders = if historical {
        Vec::new()
    } else {
        crate::read::reminders::scoped_lines(txn, &rule_seeds, &files, &tools, &scoped_privacy)?
    };
    // The episode generator E is kept apart from the fusion (recall §3.1): its snippets get their
    // own share of the budget in the packer.
    let mut snippets = if inc.episodes.unwrap_or(true) && !query.trim().is_empty() && !ambiguous {
        let (snippets, exhausted) = episodes::generate(
            txn,
            &query,
            if historical { &past.named } else { &rule_seeds },
            scope,
            &scoped_privacy,
        )?;
        if exhausted {
            degraded.push("episode_candidates_exhausted".into());
        }
        snippets
    } else {
        vec![]
    };
    // A sole spotted identity can bind a question. Never use session
    // focus, touched resources or a current alias to bind a past snapshot.
    let named = if named.is_empty()
        && input.about.is_empty()
        && !historical
        && (query.trim_end().ends_with(['?', '？', '.']) || ranked.iter().take(24).any(|(m, _)| m.kind() == Kind::Event))
    {
        set.mentioned.as_slice()
    } else {
        named.as_slice()
    };
    // A suppressed output cannot constitute evidence or a visible exposure.
    if !inc_memories && !ctx.render_text() {
        ranked.clear();
    }
    let mut proof = decision::Proof::default();
    let choice = decision::decide(
        txn,
        &query,
        named,
        &input.about,
        ambiguous,
        historical,
        t,
        &kinds,
        &mut proof,
        &ranked,
        &snippets,
        &v_hits,
        &lex,
        (gens.graph && !vector_as_of).then_some(scoped_privacy.as_ref()),
    )?;
    proof.annotate(&mut notes);
    let (decision, mut comparison) = choice.apply(&mut ranked, &mut snippets, &mut notes);
    if ambiguous {
        ranked.clear();
        snippets.clear();
    }
    // RELATIONSHIP lines (recall §10 step 3): the relationship core memory of each spotted person or
    // agent, at most 2; they appear only in the text.
    let mut relationship: Vec<String> = Vec::new();
    for (n, _) in &set.seeds {
        if !historical
            && as_of.is_none()
            && !ambiguous
            && decision != "abstain"
            && relationship.len() < 2
            && matches!(n.kind.as_str(), "person" | "agent")
        {
            if let Some(c) = txn.relationship(n.rid)? {
                let w = crate::identity::wire::core_to_wire(txn, &c)?;
                if privacy.hides_text(&w.text) {
                    continue;
                }
                relationship.push(format!("- {} {}", c.r#ref, crate::sanitize::for_render(&w.text)));
            }
        }
    }
    let mut packed = pack::pack(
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
    let mut withheld_reports = false;
    if let Some(required) = comparison
        .as_ref()
        .map(|c| c.required())
        .filter(|&n| n != packed.memories.len() + packed.evidence.len())
    {
        // Never show only one side of a comparison or selected disagreement.
        // Repack before recording exposure and keep mandatory content.
        withheld_reports = matches!(decision, "conflict" | "ambiguous");
        comparison = None;
        packed = pack::pack(
            &delivered,
            &conflicts,
            &reminders,
            vec![],
            &lex.unmatched,
            k as usize,
            max_tokens,
            &[],
            &[],
            t,
            &notes,
        );
        packed.truncated = true;
        packed.dropped = u32::try_from(required).unwrap_or(u32::MAX);
    }
    if packed.rules_over_budget {
        warnings.push("rules_over_budget".to_string());
    }
    let status = if packed.memories.is_empty() && packed.evidence.is_empty() && !ambiguous && !withheld_reports {
        "abstain"
    } else {
        decision
    };
    let mut out = RecallOutput {
        knowledge_revision: Some(knowledge.0),
        answer_status: Some(status.into()),
        event_span: comparison.and_then(|pair| pair.deliver(&mut warnings)).filter(|_| inc_memories),
        rules: delivered.iter().map(|d| d.to_wire()).collect(),
        conflicts,
        unmatched_terms: lex.unmatched.clone(),
        evidence: packed.evidence.iter().map(episodes::Snippet::to_wire).collect(),
        ..Default::default()
    };
    if inc_memories {
        for (m, score) in &packed.memories {
            let mut wm = memory_to_wire(m, txn, proof.details.remove(&m.rid))?;
            if historical {
                // Node names and alias bindings are current projections.
                wm.mentions.clear();
            }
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
    drop(snapshot);
    let released = tracing.then(Instant::now);
    let revision = privacy.validated_revision(store.as_ref());
    if split && hard.is_some_and(|h| Instant::now() > h) {
        return Err(ApiError::new(
            agent_memory_proto::v1::ErrorCode::DeadlineExceeded,
            "recall could not validate its evidence by the call's deadline",
        ));
    }
    let Some(revision) = revision? else {
        vb.abandon();
        if retry {
            return handle_attempt(ctx, input_bytes, false, split.then_some(remaining));
        }
        return Err(ApiError::busy_because("privacy state changed during recall", 100));
    };
    if let (Some(acquired), Some(released)) = (acquired, released) {
        tr.reader_hold_us += trace::us(released.duration_since(acquired));
        tr.validation_us = trace::us(released.elapsed());
    }
    if let Some(sid) = ctx.session_id().filter(|_| !historical) {
        ctx.engine.focus.touch(ctx.agent()?, &sid, &rule_seeds);
    }
    // Side effects (ingestion §3.8): what was shown, and a `recalled` event; written later, in the
    // lane, at the lowest priority. The answer never waits for them.
    {
        let scope = match (ctx.meta.trajectory.as_deref().filter(|t| !t.is_empty()), ctx.session_id()) {
            (Some(t), _) => Some(format!("t:{t}")),
            (None, Some(s)) => Some(format!("s:{s}")),
            (None, None) => None,
        };
        let mut effects: Vec<crate::runtime::side_effects::Effect> = Vec::new();
        if let Some(scope) = scope.filter(|_| !historical) {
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
    if ctx.render_text() {
        out.text = packed.text.clone();
    }
    let mut o = Output::new(&out);
    o.revision = Some(revision);
    o.text = Some(packed.text);
    o.tokens = Some(packed.tokens);
    o.truncated = packed.truncated;
    o.dropped = packed.dropped;
    o.degraded = degraded;
    o.warnings = warnings;
    if tracing {
        tr.fuse_pack_us = trace::us(fuse_started.elapsed());
        tr.total_us = trace::us(ctx.started.elapsed());
        tr.record_job(ctx.started, vb.timing.clone());
        ctx.engine.put_recall_trace(tr);
    }
    Ok(o)
}
