//! Neural semantic verification orchestrator (`ports::Verifier`) plus clean offline fallback.
//! Replaces ~25k lines of hand-written English syntax verifiers with batched cross-encoder scoring
//! over already-authorized, privacy-filtered, entity-scoped candidates.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use super::plan::{Intent, Plan};
use super::projection::{Choice, Decision};
use super::scope::Scoped;
use super::{AbstainReason, Proof};
use crate::model::{
    enums::{Kind, Sensitivity, Status, Trust},
    feedback,
};
use crate::ports::{QueryIntent, SecondStageChecker, Verifier, VerifierScores};
use crate::read::{
    lexical::LexResult,
    recall::{
        episodes::{Snippet, Speakers},
        trace::{Operator, ReviewResult},
    },
};
use crate::storage::*;
use crate::text::fts;

/// Minimum calibrated `support` probability for a candidate to ground an answer.
const SUPPORT_FLOOR: f32 = 0.25;
/// Minimum calibrated `support` probability for a concatenated 2-hop bridge pair (kept stricter
/// than single-memory support so partner attributes do not false-transfer onto the anchor).
const HOP_SUPPORT_FLOOR: f32 = 0.50;
/// Minimum calibrated `support` probability for each member of an ambiguous alternative pair.
const AMBIGUOUS_FLOOR: f32 = 0.70;
/// Maximum support-score gap between two candidates to still treat them as tied alternatives.
const AMBIGUOUS_MAX_GAP: f32 = 0.18;
/// Minimum calibrated `contradict` probability between two candidates to emit `conflict`.
const CONTRADICT_PEAK_FLOOR: f32 = 0.58;
const CONTRADICT_BOTH_FLOOR: f32 = 0.30;
/// Maximum support-score spread from top candidate to stay in the verified answer set.
const TOP_MARGIN: f32 = 0.22;
/// Minimum calibrated `context_only` probability when no direct support exists.
const CONTEXT_FLOOR: f32 = 0.55;
/// Calibrated probability boundary for Stage-1/Stage-2 log-odds fusion (`fused_open_w050`:
/// `0.50 * logit(p1) + 0.50 * logit(p2) >= 0.0`, equivalently `fused_support(p1, p2) >= 0.50`).
const SECOND_STAGE_FLOOR: f32 = 0.50;
/// Log-odds weight on Stage-2 calibrated probability in `fused_open_w050`.
const SECOND_STAGE_LOGIT_WEIGHT: f32 = 0.50;
/// Minimum Stage-1 `support` probability for a candidate to be sent to Stage 2 under
/// `fused_open_w050` (`logit(0.001) = -6.91`, requiring `p2 >= 0.999` to flip). Skips Stage 2
/// on obvious Stage-1 abstentions to keep CPU latency well inside budget.
const SECOND_STAGE_MIN_P1: f32 = 0.001;
/// Symmetric upper-tail skip for Stage 2 under `fused_open_w050` (`logit(0.999) = +6.91`,
/// requiring `p2 <= 0.001` to flip). Skips Stage 2 on near-certain Stage-1 confirmations while
/// keeping borderline candidates in the same pool on the exact Stage-2 fusion path.
const SECOND_STAGE_MAX_P1: f32 = 0.999;
/// Probability clamp matching Python `_safe_logit(p, eps=1e-6)`.
const LOGIT_EPS: f64 = 1e-6;
/// Content terms that make a label a phrase: long enough to match by meaning, not only by words.
const PHRASE_TERMS: usize = 4;
/// Minimum `granite-r2` cosine for a phrase to match a memory by meaning when no verifier runs.
const SEMANTIC_LABEL_COSINE: f64 = 0.72;

fn safe_logit(p: f32) -> f64 {
    let pc = f64::from(p).clamp(LOGIT_EPS, 1.0 - LOGIT_EPS);
    (pc / (1.0 - pc)).ln()
}

/// 50/50 Stage-1 / Stage-2 log-odds fusion (`fused_open_w050`), computed in `f64` to avoid
/// `f32` `1.0 - 1e-6` rounding asymmetry at the clamp boundary.
fn fused_support(p1: f32, p2: f32) -> f32 {
    let w = f64::from(SECOND_STAGE_LOGIT_WEIGHT);
    let logit = (1.0 - w) * safe_logit(p1) + w * safe_logit(p2);
    (1.0 / (1.0 + (-logit).exp())) as f32
}

/// Formats a UTC date (`YYYY-MM-DD`) from millisecond epoch timestamp without chrono/time deps.
pub(super) fn iso_date(ms: i64) -> String {
    let days = ms.div_euclid(86_400_000);
    // Howard Hinnant's civil-from-days algorithm (Gregorian proleptic calendar).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

fn format_memory(m: &Memory, clock: i64) -> String {
    if m.kind() == Kind::Event {
        let days_ago = clock.div_euclid(86_400_000) - m.valid_from.div_euclid(86_400_000);
        let rel = match days_ago {
            0 => "today".to_string(),
            1 => "yesterday".to_string(),
            -1 => "tomorrow".to_string(),
            d if d > 1 => format!("{d} days ago"),
            d => format!("in {} days", -d),
        };
        format!(
            "[Event {} ({}) | Today {}] {}",
            rel,
            iso_date(m.valid_from),
            iso_date(clock),
            m.text
        )
    } else {
        m.text.clone()
    }
}

fn format_snippet(s: &Snippet) -> String {
    if let Some(author) = &s.author_name {
        format!("[Speaker: {author}] {}", s.text)
    } else {
        s.text.clone()
    }
}

fn content_terms(text: &str) -> HashSet<String> {
    fts::unicode61(text)
        .into_iter()
        .filter(|t| !feedback::STOP.contains(&t.text.as_str()))
        .map(|t| fts::stem(&t.text))
        .filter(|s| s.len() > 1 && !feedback::STOP.contains(&s.as_str()))
        .collect()
}

/// Whether the call has time left for the verifier.
pub(super) fn has_budget(budget_ms: u64, deadline: Option<Instant>) -> bool {
    deadline.is_none_or(|d| d.saturating_duration_since(Instant::now()) >= Duration::from_millis(budget_ms))
}

/// How long to wait for the verifier while it works for another call.
pub(super) fn max_wait(deadline: Option<Instant>) -> Duration {
    deadline
        .map(|d| d.saturating_duration_since(Instant::now()) / 3)
        .unwrap_or_else(|| Duration::from_millis(25))
        .clamp(Duration::from_millis(5), Duration::from_millis(25))
}

/// Evaluates authorized candidates using the local neural [`Verifier`] when available and within
/// the remaining call deadline; otherwise runs the clean high-recall offline fallback.
#[allow(clippy::too_many_arguments)]
pub(super) fn run(
    plan: Plan<'_>,
    clock: i64,
    scoped: &Scoped<'_>,
    v_hits: &[(MemRid, f64)],
    snippets: &[Snippet],
    speakers: &Speakers,
    lex: &LexResult,
    verifier: Option<&dyn Verifier>,
    second_stage: Option<&dyn SecondStageChecker>,
    verify_on_read: bool,
    verifier_top: usize,
    verifier_budget_ms: u64,
    second_stage_budget_ms: u64,
    deadline: Option<Instant>,
    degraded: &mut Vec<String>,
    operator: &mut Operator,
    proof: &mut Proof,
) -> Choice {
    if scoped.eligible.is_empty() && snippets.is_empty() {
        return Decision::Abstain(AbstainReason::EntityScopedEmpty).into();
    }

    // Short keyword/label queries (e.g. "kingfisher", "walnut bench") match directly by lexical
    // term coverage without spending neural verifier cycles, while still surfacing pre-computed
    // verified `Contradicts` conflicts in O(1) across any language. A longer phrase that shares no
    // words with memory goes on to the verifier like a question.
    let label = plan.intent == Intent::Label;
    if label {
        if let Some(decision) = label_match(plan.query, scoped, snippets, operator) {
            // Without a verifier even that it is a label is a guess from its length.
            let checked = verifier.is_some_and(|v| v.ready());
            return if checked { decision.into() } else { Choice::unchecked(decision) };
        }
    }

    // Check neural verifier readiness and remaining budget (or skip cleanly in async-only mode).
    let ready_verifier = match verifier {
        Some(v) if v.ready() => {
            if has_budget(verifier_budget_ms, deadline) {
                Some(v)
            } else {
                degraded.push("verifier_late".to_string());
                None
            }
        }
        _ => {
            if verify_on_read && (label || plan.question()) {
                degraded.push("verifier_unavailable".to_string());
            }
            None
        }
    };

    let fallback = |operator: &mut Operator| {
        if label {
            semantic_label(scoped, v_hits, operator)
        } else {
            offline_fallback(plan, scoped, snippets, lex, operator)
        }
    };
    let Some(v) = ready_verifier else {
        return Choice::unchecked(fallback(operator));
    };

    match neural_verify(
        plan,
        clock,
        scoped,
        snippets,
        speakers,
        v,
        second_stage,
        verifier_top,
        second_stage_budget_ms,
        deadline,
        degraded,
        operator,
        proof,
    ) {
        Ok(choice) => choice,
        Err(why) => {
            degraded.push(why.to_string());
            Choice::unchecked(fallback(operator))
        }
    }
}

/// Matches a label by its words. `None`: a phrase of at least [`PHRASE_TERMS`] content terms shares
/// too few of them with any candidate, so its meaning has to be judged some other way.
fn label_match(query: &str, scoped: &Scoped<'_>, snippets: &[Snippet], operator: &mut Operator) -> Option<Decision> {
    let q_terms = content_terms(query);
    if q_terms.is_empty() {
        return Some(Decision::Answerable);
    }
    let needed = q_terms.len().min(2);
    let mems: Vec<MemRid> = scoped
        .eligible
        .iter()
        .filter(|m| {
            let mut terms = content_terms(&m.text);
            if !m.search_extra.is_empty() {
                terms.extend(content_terms(&m.search_extra));
            }
            q_terms.iter().filter(|t| terms.contains(*t)).count() >= needed
        })
        .map(|m| m.rid)
        .collect();
    let snips: Vec<usize> = snippets
        .iter()
        .enumerate()
        .filter(|(_, s)| {
            let terms = content_terms(&s.text);
            q_terms.iter().filter(|t| terms.contains(*t)).count() >= needed
        })
        .map(|(i, _)| i)
        .collect();
    if mems.is_empty() && snips.is_empty() {
        return (q_terms.len() < PHRASE_TERMS).then_some(Decision::Abstain(AbstainReason::LabelLexicalMiss));
    }
    if mems.len() >= 2 && !scoped.explicit_conflicts.is_empty() {
        let matched: HashSet<MemRid> = mems.iter().copied().collect();
        if let Some(&(a, b)) = scoped
            .explicit_conflicts
            .iter()
            .find(|&&(a, b)| matched.contains(&a) && matched.contains(&b))
        {
            *operator = Operator::Conflict;
            return Some(Decision::Supported {
                memories: vec![a, b],
                snippets: vec![],
                conflict: true,
            });
        }
    }
    if q_terms.len() >= 2 {
        return Some(Decision::Answerable);
    }
    Some(Decision::selected(mems, snips))
}

/// A phrase without shared words and without a verifier: the closest memories by cosine, since the
/// caller judges them itself (`verify_on_read = false`). Nothing close enough abstains.
fn semantic_label(scoped: &Scoped<'_>, v_hits: &[(MemRid, f64)], operator: &mut Operator) -> Decision {
    let eligible: HashSet<MemRid> = scoped.eligible.iter().map(|m| m.rid).collect();
    let mut near: Vec<(MemRid, f64)> = v_hits
        .iter()
        .copied()
        .filter(|(rid, cos)| eligible.contains(rid) && *cos >= SEMANTIC_LABEL_COSINE)
        .collect();
    near.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let Some(&(_, best)) = near.first() else {
        return Decision::Abstain(AbstainReason::LabelLexicalMiss);
    };
    *operator = Operator::Observation;
    let picked = near
        .into_iter()
        .filter(|(_, c)| *c >= best - 0.06)
        .take(3)
        .map(|(r, _)| r)
        .collect();
    Decision::selected(picked, vec![])
}

/// High-recall delivery when no neural verifier is configured (e.g., offline CLI or frontier LLM
/// consumer mode). Enforces all deterministic entity-scoping and privacy invariants without
/// brittle English syntax vetoes.
fn offline_fallback(plan: Plan<'_>, scoped: &Scoped<'_>, snippets: &[Snippet], lex: &LexResult, operator: &mut Operator) -> Decision {
    if !plan.factual() {
        return Decision::Answerable;
    }
    *operator = Operator::Observation;
    if scoped.eligible.is_empty() && snippets.is_empty() {
        return Decision::Abstain(AbstainReason::EntityScopedEmpty);
    }
    // A conflict found earlier, in the background, is the answer only if the memory that fits the
    // question best is one of its sides. Otherwise it would hide that memory.
    if let Some(best) = scoped.eligible.first().filter(|_| !scoped.explicit_conflicts.is_empty()) {
        let top_ids: HashSet<MemRid> = scoped.eligible.iter().take(6).map(|m| m.rid).collect();
        let lex_ids: HashSet<MemRid> = lex.hits.iter().map(|(m, _)| m.rid).collect();
        if let Some(&(a, b)) = scoped
            .explicit_conflicts
            .iter()
            .filter(|&&(a, b)| a == best.rid || b == best.rid)
            .find(|&&(a, b)| top_ids.contains(&a) && top_ids.contains(&b) && (lex_ids.contains(&a) || lex_ids.contains(&b)))
        {
            *operator = Operator::Conflict;
            return Decision::Supported {
                memories: vec![a, b],
                snippets: vec![],
                conflict: true,
            };
        }
    }
    if !scoped.direct.is_empty() {
        let mut ids: Vec<MemRid> = scoped.eligible.iter().map(|m| m.rid).collect();
        ids.truncate(10);
        let snips: Vec<usize> = (0..snippets.len().min(4)).collect();
        return Decision::selected(ids, snips);
    }
    if lex.hits.is_empty() && scoped.eligible.is_empty() && snippets.is_empty() {
        return Decision::Abstain(AbstainReason::NoCandidates);
    }
    Decision::Answerable
}

fn ask(verifier: &dyn Verifier, pairs: &[(&str, &str)], max_wait: Duration) -> Result<Vec<VerifierScores>, &'static str> {
    match verifier.verify_within(pairs, max_wait) {
        Ok(Some(scores)) => Ok(scores),
        Ok(None) => Err("verifier_late"),
        Err(_) => Err("verifier_unavailable"),
    }
}

/// The two dated events that together answer a comparison such as "How many days passed between A
/// and B?", the earlier one first. Each pair of events goes to the verifier as one text.
fn compare<'m>(
    query: &str,
    clock: i64,
    candidates: &[&'m Memory],
    verifier: &dyn Verifier,
    max_wait: Duration,
) -> Result<Option<(&'m Memory, &'m Memory)>, &'static str> {
    let events: Vec<&Memory> = candidates.iter().copied().filter(|m| m.kind() == Kind::Event).take(4).collect();
    let mut both: Vec<(&Memory, &Memory)> = Vec::new();
    for (i, &a) in events.iter().enumerate() {
        both.extend(
            events[i + 1..]
                .iter()
                .map(|&b| if a.valid_from <= b.valid_from { (a, b) } else { (b, a) }),
        );
    }
    both.truncate(4);
    if both.is_empty() {
        return Ok(None);
    }
    let texts: Vec<String> = both
        .iter()
        .map(|(a, b)| format!("{} {}", format_memory(a, clock), format_memory(b, clock)))
        .collect();
    let pairs: Vec<(&str, &str)> = texts.iter().map(|text| (query, text.as_str())).collect();
    let scores = ask(verifier, &pairs, max_wait)?;
    Ok(both
        .into_iter()
        .zip(&scores)
        .filter(|(_, sc)| sc.support >= SUPPORT_FLOOR && sc.support >= sc.context_only)
        .max_by(|a, b| a.1.support.total_cmp(&b.1.support))
        .map(|(pair, _)| pair))
}

#[allow(clippy::too_many_arguments)]
fn neural_verify(
    plan: Plan<'_>,
    clock: i64,
    scoped: &Scoped<'_>,
    snippets: &[Snippet],
    speakers: &Speakers,
    verifier: &dyn Verifier,
    second_stage: Option<&dyn SecondStageChecker>,
    verifier_top: usize,
    second_stage_budget_ms: u64,
    deadline: Option<Instant>,
    degraded: &mut Vec<String>,
    operator: &mut Operator,
    proof: &mut Proof,
) -> Result<Choice, &'static str> {
    let wait = max_wait(deadline);
    let found = |decision: Decision| Ok(decision.with_related(&scoped.eligible));
    let max_mems = verifier_top.clamp(2, 16);
    let mem_cands: Vec<&Memory> = scoped.eligible.iter().copied().take(max_mems).collect();
    let snip_cands: Vec<(usize, &Snippet)> = snippets
        .iter()
        .enumerate()
        .filter(|&(i, _)| speakers.reviewable.get(i).copied().unwrap_or(true))
        .take(4)
        .collect();

    if mem_cands.is_empty() && snip_cands.is_empty() {
        return found(Decision::Abstain(AbstainReason::NoCandidates));
    }

    // Multi-hop bridge pairs sharing a graph bridge node (direct + bridged concatenated into one
    // cross-attention window so 2-hop chains are verified even when hop 2 doesn't repeat the anchor).
    let mut hop_pairs: Vec<(&Memory, &Memory)> = Vec::new();
    if !scoped.bridged.is_empty() {
        'outer: for a in mem_cands.iter().copied().filter(|m| scoped.direct.contains(&m.rid)) {
            let Some(na) = scoped.mem_nodes.get(&a.rid) else { continue };
            for b in mem_cands.iter().copied().filter(|m| scoped.bridged.contains(&m.rid)) {
                let Some(nb) = scoped.mem_nodes.get(&b.rid) else { continue };
                if na.iter().any(|n| nb.contains(n)) {
                    hop_pairs.push((a, b));
                    if hop_pairs.len() >= 4 {
                        break 'outer;
                    }
                }
            }
        }
    }

    let mut formatted: Vec<String> = Vec::with_capacity(mem_cands.len() + snip_cands.len() + hop_pairs.len());
    for m in &mem_cands {
        formatted.push(format_memory(m, clock));
    }
    for &(_, s) in &snip_cands {
        formatted.push(format_snippet(s));
    }
    for &(a, b) in &hop_pairs {
        formatted.push(format!("{} {}", format_memory(a, clock), format_memory(b, clock)));
    }

    let mut pairs: Vec<(&str, &str)> = formatted.iter().map(|text| (plan.query, text.as_str())).collect();
    proof.review.considered = pairs.len();
    // The batch rarely fills every thread, so what a marked query asks for is read along with it.
    let settles = plan.open && verifier.reads_intent();
    if settles {
        pairs.push((plan.query, QueryIntent::PAIR));
    }
    let mut scores = ask(verifier, &pairs, wait)?;
    let intent = match settles.then(|| scores.pop()).flatten() {
        Some(s) => QueryIntent::from_scores(&s, true),
        None => plan.intent,
    };
    proof.review.scored = scores.len();
    if settles && intent == Intent::Label {
        if let Some(decision) = label_match(plan.query, scoped, snippets, operator) {
            return Ok(decision.into());
        }
    }
    let best_cmp = match intent {
        // Too late for the pairs: what each event says on its own still counts.
        Intent::Comparison => compare(plan.query, clock, &mem_cands, verifier, wait).unwrap_or(None),
        _ => None,
    };

    let mut supported_mems: Vec<(&Memory, VerifierScores)> = Vec::new();
    let mut context_mems: Vec<(&Memory, f32)> = Vec::new();
    for (m, &sc) in mem_cands.iter().zip(&scores[..mem_cands.len()]) {
        if sc.support >= SUPPORT_FLOOR && sc.support >= sc.context_only {
            supported_mems.push((*m, sc));
            proof.review.above_floor += 1;
        } else if sc.context_only >= CONTEXT_FLOOR && sc.context_only > sc.absent {
            context_mems.push((*m, sc.context_only));
        }
    }

    let snip_start = mem_cands.len();
    let hop_start = snip_start + snip_cands.len();
    let mut supported_snips: Vec<(usize, &Snippet, VerifierScores)> = Vec::new();
    for (&(idx, s), &sc) in snip_cands.iter().zip(&scores[snip_start..hop_start]) {
        if sc.support >= SUPPORT_FLOOR && sc.support >= sc.context_only {
            supported_snips.push((idx, s, sc));
            proof.review.above_floor += 1;
        }
    }

    // Optional deeper 2nd-stage check (T-A678, `fused_open_w050`): fuses Stage-1 and Stage-2
    // log-odds (`0.50 * logit(p1) + 0.50 * logit(p2) >= 0.0`, i.e. `fused >= SECOND_STAGE_FLOOR`)
    // on the top 1–3 memory candidates (and top 1–2 snippet candidates when needed) with
    // `SECOND_STAGE_MIN_P1 <= p1 <= SECOND_STAGE_MAX_P1`. Candidates with `p1 > SECOND_STAGE_MAX_P1`
    // are symmetric upper-tail confirmations and skip Stage-2 inference directly. Skipped when
    // `best_cmp` already settled a temporal comparison pair. Running before `Conflict` /
    // `Alternatives` / `Corroborated` lets Stage 2 both reject Stage-1 near-miss false positives
    // AND rescue borderline Stage-1 false negatives without additive FN loss. Falls back cleanly
    // to unmodified Stage-1 scores on tight budget, saturation, non-finite outputs, or error.
    if let Some(s2) = second_stage.filter(|_| best_cmp.is_none()) {
        if !s2.ready() {
            degraded.push("second_stage_unavailable".to_string());
        } else if !has_budget(second_stage_budget_ms, deadline) {
            degraded.push("second_stage_late".to_string());
        } else {
            let mut s2_degraded = false;
            let mut mem_pool: Vec<(usize, &Memory, VerifierScores)> = mem_cands
                .iter()
                .enumerate()
                .zip(&scores[..mem_cands.len()])
                .filter(|(_, &sc)| sc.support >= SECOND_STAGE_MIN_P1)
                .map(|((ord, m), &sc)| (ord, *m, sc))
                .collect();
            mem_pool.sort_by(|a, b| b.2.support.total_cmp(&a.2.support).then(a.0.cmp(&b.0)));
            mem_pool.truncate(3);
            let has_mem_pool = !mem_pool.is_empty();
            let (mem_auto, mem_check): (Vec<_>, Vec<_>) = mem_pool.into_iter().partition(|(_, _, sc)| sc.support > SECOND_STAGE_MAX_P1);

            let build_snip_pool = || {
                let mut pool: Vec<(usize, usize, &Snippet, VerifierScores)> = snip_cands
                    .iter()
                    .enumerate()
                    .zip(&scores[snip_start..hop_start])
                    .filter(|(_, &sc)| sc.support >= SECOND_STAGE_MIN_P1)
                    .map(|((ord, &(idx, s)), &sc)| (ord, idx, s, sc))
                    .collect();
                pool.sort_by(|a, b| b.3.support.total_cmp(&a.3.support).then(a.0.cmp(&b.0)));
                pool.truncate(2);
                pool
            };

            fn finalize_mems<'a>(
                auto: Vec<(usize, &'a Memory, VerifierScores)>,
                checked: Vec<(usize, &'a Memory, VerifierScores)>,
                probs: &[f32],
            ) -> Vec<(&'a Memory, VerifierScores)> {
                let mut fused_mems = auto;
                for ((ord, m, mut sc), &p2) in checked.into_iter().zip(probs) {
                    let fused = fused_support(sc.support, p2);
                    if fused >= SECOND_STAGE_FLOOR {
                        sc.support = fused;
                        fused_mems.push((ord, m, sc));
                    }
                }
                fused_mems.sort_by(|a, b| b.2.support.total_cmp(&a.2.support).then(a.0.cmp(&b.0)));
                fused_mems.into_iter().map(|(_, m, sc)| (m, sc)).collect()
            }

            fn finalize_snips<'a>(
                auto: Vec<(usize, usize, &'a Snippet, VerifierScores)>,
                checked: Vec<(usize, usize, &'a Snippet, VerifierScores)>,
                probs: &[f32],
            ) -> Vec<(usize, &'a Snippet, VerifierScores)> {
                let mut fused_snips = auto;
                for ((ord, idx, s, mut sc), &p2) in checked.into_iter().zip(probs) {
                    let fused = fused_support(sc.support, p2);
                    if fused >= SECOND_STAGE_FLOOR {
                        sc.support = fused;
                        fused_snips.push((ord, idx, s, sc));
                    }
                }
                fused_snips.sort_by(|a, b| b.3.support.total_cmp(&a.3.support).then(a.0.cmp(&b.0)));
                fused_snips.into_iter().map(|(_, idx, s, sc)| (idx, s, sc)).collect()
            }

            // When Stage-1 snippets are already present, batch memory + snippet checks into a
            // single Stage-2 forward pass so `Decision::Corroborated` never pairs a Stage-2
            // memory with an unverified snippet and we avoid two separate encoder calls.
            if !supported_snips.is_empty() {
                let snip_pool = build_snip_pool();
                let has_snip_pool = !snip_pool.is_empty();
                let (snip_auto, snip_check): (Vec<_>, Vec<_>) =
                    snip_pool.into_iter().partition(|(_, _, _, sc)| sc.support > SECOND_STAGE_MAX_P1);

                let mem_check_len = mem_check.len();
                let total_check = mem_check_len + snip_check.len();
                if total_check == 0 {
                    if has_mem_pool {
                        supported_mems = finalize_mems(mem_auto, Vec::new(), &[]);
                    }
                    if has_snip_pool {
                        supported_snips = finalize_snips(snip_auto, Vec::new(), &[]);
                    }
                } else {
                    let mut s2_pairs: Vec<(&str, &str)> = Vec::with_capacity(total_check);
                    for (ord, _, _) in &mem_check {
                        s2_pairs.push((plan.query, formatted[*ord].as_str()));
                    }
                    for (ord, _, _, _) in &snip_check {
                        s2_pairs.push((plan.query, formatted[snip_start + *ord].as_str()));
                    }
                    match s2.check_within(&s2_pairs, max_wait(deadline)) {
                        Ok(Some(probs)) if probs.len() == s2_pairs.len() && probs.iter().all(|p| p.is_finite()) => {
                            let (mem_probs, snip_probs) = probs.split_at(mem_check_len);
                            if has_mem_pool {
                                supported_mems = finalize_mems(mem_auto, mem_check, mem_probs);
                            }
                            if has_snip_pool {
                                supported_snips = finalize_snips(snip_auto, snip_check, snip_probs);
                            }
                        }
                        Ok(None) => {
                            degraded.push("second_stage_late".to_string());
                        }
                        Ok(Some(_)) | Err(_) => {
                            degraded.push("second_stage_unavailable".to_string());
                        }
                    }
                }
            } else {
                if has_mem_pool {
                    if mem_check.is_empty() {
                        supported_mems = finalize_mems(mem_auto, Vec::new(), &[]);
                    } else {
                        let s2_pairs: Vec<(&str, &str)> =
                            mem_check.iter().map(|(ord, _, _)| (plan.query, formatted[*ord].as_str())).collect();
                        match s2.check_within(&s2_pairs, max_wait(deadline)) {
                            Ok(Some(probs)) if probs.len() == s2_pairs.len() && probs.iter().all(|p| p.is_finite()) => {
                                supported_mems = finalize_mems(mem_auto, mem_check, &probs);
                            }
                            Ok(None) => {
                                degraded.push("second_stage_late".to_string());
                                s2_degraded = true;
                            }
                            Ok(Some(_)) | Err(_) => {
                                degraded.push("second_stage_unavailable".to_string());
                                s2_degraded = true;
                            }
                        }
                    }
                }

                // Fuse snippets only when no memory survived Stage 2 (to rescue borderline snippets).
                if !s2_degraded && supported_mems.is_empty() {
                    let snip_pool = build_snip_pool();
                    if !snip_pool.is_empty() {
                        let (snip_auto, snip_check): (Vec<_>, Vec<_>) =
                            snip_pool.into_iter().partition(|(_, _, _, sc)| sc.support > SECOND_STAGE_MAX_P1);
                        if snip_check.is_empty() {
                            supported_snips = finalize_snips(snip_auto, Vec::new(), &[]);
                        } else if !has_budget(second_stage_budget_ms, deadline) {
                            degraded.push("second_stage_late".to_string());
                        } else {
                            let s2_pairs: Vec<(&str, &str)> = snip_check
                                .iter()
                                .map(|(ord, _, _, _)| (plan.query, formatted[snip_start + *ord].as_str()))
                                .collect();
                            match s2.check_within(&s2_pairs, max_wait(deadline)) {
                                Ok(Some(probs)) if probs.len() == s2_pairs.len() && probs.iter().all(|p| p.is_finite()) => {
                                    supported_snips = finalize_snips(snip_auto, snip_check, &probs);
                                }
                                Ok(None) => {
                                    degraded.push("second_stage_late".to_string());
                                }
                                Ok(Some(_)) | Err(_) => {
                                    degraded.push("second_stage_unavailable".to_string());
                                }
                            }
                        }
                    }
                }
            }
            proof.review.above_floor = supported_mems.len() + supported_snips.len();
        }
    }

    let best_hop = hop_pairs
        .iter()
        .zip(&scores[hop_start..])
        .filter(|(_, sc)| sc.support >= HOP_SUPPORT_FLOOR && sc.support >= sc.absent && sc.support >= sc.context_only)
        .max_by(|a, b| a.1.support.total_cmp(&b.1.support))
        .map(|(&(a, b), &sc)| (a, b, sc));

    supported_mems.sort_by(|a, b| b.1.support.total_cmp(&a.1.support));
    supported_snips.sort_by(|a, b| b.2.support.total_cmp(&a.2.support));

    // Verified temporal comparison / interval pair: two dated events verified jointly.
    if let Some((first, last)) = best_cmp {
        *operator = Operator::Time;
        proof.review.result = ReviewResult::Assertion;
        return found(Decision::Pair([first.rid, last.rid]));
    }

    // Verified 2-hop graph bridge chain: preferred when the joint chain answers what neither hop
    // alone answered, or when both hops individually support the query.
    if let Some((a, b, hop_sc)) = best_hop {
        let top_single = supported_mems.first().map(|(_, s)| s.support).unwrap_or(0.0);
        if supported_mems.is_empty() || hop_sc.support >= top_single - 0.05 {
            *operator = Operator::Linked;
            proof.review.result = ReviewResult::Assertion;
            return found(Decision::Linked([a.rid, b.rid]));
        }
    }

    // Nothing directly supported: surface qualified context only if strongly conversational,
    // otherwise cleanly abstain (preserving 0 unsupported returns).
    if supported_mems.is_empty() && supported_snips.is_empty() {
        if !context_mems.is_empty() {
            context_mems.sort_by(|a, b| b.1.total_cmp(&a.1));
            *operator = Operator::Context;
            proof.review.result = ReviewResult::Context;
            return found(Decision::Context(context_mems.into_iter().take(2).map(|(m, _)| m.rid).collect()));
        }
        proof.review.result = ReviewResult::NoWitness;
        return found(Decision::Abstain(AbstainReason::VerifierAbstain));
    }

    // Corroborated first-person authored snippet + matching memory fact packed atomically.
    if let Some(&(ep_idx, snip, _)) = supported_snips.first() {
        if let Some(author) = snip.hit.author {
            if let Some(&(fact, _)) = supported_mems.iter().find(|(m, _)| {
                !m.stale
                    && m.status == Status::Active
                    && m.sensitivity == Sensitivity::Normal
                    && m.trust != Trust::External
                    && scoped.mem_nodes.get(&m.rid).is_some_and(|ns| ns.contains(&author))
            }) {
                *operator = Operator::Observation;
                proof.review.result = ReviewResult::Corroborated;
                return found(Decision::Corroborated(fact.rid, ep_idx));
            }
        }
    }

    // Multi-hop bridge pair: one direct memory + one bridged memory both supporting the query.
    if supported_mems.len() >= 2 && !scoped.bridged.is_empty() {
        let hop1 = supported_mems.iter().find(|(m, _)| scoped.direct.contains(&m.rid));
        let hop2 = supported_mems.iter().find(|(m, _)| scoped.bridged.contains(&m.rid));
        if let (Some((a, _)), Some((b, _))) = (hop1, hop2) {
            *operator = Operator::Linked;
            proof.review.result = ReviewResult::Assertion;
            return found(Decision::Linked([a.rid, b.rid]));
        }
    }

    // Temporal comparison / interval pair: only for explicit comparison/ordering queries.
    if intent == Intent::Comparison {
        let events: Vec<&Memory> = supported_mems
            .iter()
            .map(|(m, _)| *m)
            .filter(|m| m.kind() == Kind::Event)
            .take(2)
            .collect();
        if events.len() == 2 && events[0].rid != events[1].rid {
            let (first, last) = if events[0].valid_from <= events[1].valid_from {
                (events[0].rid, events[1].rid)
            } else {
                (events[1].rid, events[0].rid)
            };
            *operator = Operator::Time;
            proof.review.result = ReviewResult::Assertion;
            return found(Decision::Pair([first, last]));
        }
    }

    // Keep only candidates within the top support margin before conflict/ambiguity checks so a
    // weak rank-#4/#5 distractor never overrides a high-confidence rank-#1 direct answer.
    let top_sup = supported_mems.first().map(|(_, s)| s.support).unwrap_or(0.0);
    let top_mems: Vec<(&Memory, VerifierScores)> = supported_mems
        .into_iter()
        .filter(|(_, s)| s.support >= (top_sup - TOP_MARGIN).max(SUPPORT_FLOOR))
        .collect();

    // Fast O(1) check for pre-computed write-time / async-background `Contradicts` edges ONLY
    // between top-margin candidates that actually support this query (and involving the top
    // supporting candidate or a near-tie within 0.03 so an unrelated same-entity conflict never
    // overrides a stronger direct answer).
    if top_mems.len() >= 2 && !scoped.explicit_conflicts.is_empty() {
        let top_rid = top_mems[0].0.rid;
        let near_top: HashSet<MemRid> = top_mems
            .iter()
            .filter(|(_, s)| s.support >= top_sup - 0.03)
            .map(|(m, _)| m.rid)
            .collect();
        let sup_ids: HashSet<MemRid> = top_mems.iter().map(|(m, _)| m.rid).collect();
        if let Some(&(a, b)) = scoped.explicit_conflicts.iter().find(|&&(a, b)| {
            sup_ids.contains(&a)
                && sup_ids.contains(&b)
                && (a == top_rid || b == top_rid || (near_top.contains(&a) && near_top.contains(&b)))
        }) {
            *operator = Operator::Conflict;
            proof.review.result = ReviewResult::Competing;
            return found(Decision::Supported {
                memories: vec![a, b],
                snippets: vec![],
                conflict: true,
            });
        }
    }

    // Pairwise contradiction & ambiguity check on the top 2 top-margin supporting memories.
    if top_mems.len() >= 2 {
        let (a, sa) = top_mems[0];
        let (b, sb) = top_mems[1];
        let distinct_day_events = a.kind() == Kind::Event && b.kind() == Kind::Event && a.valid_from != b.valid_from;
        let same_triple_slot = a.triple.as_ref().map(|t| crate::model::predicates::canonical(&t.predicate))
            == b.triple.as_ref().map(|t| crate::model::predicates::canonical(&t.predicate));
        if a.rid != b.rid && !distinct_day_events && same_triple_slot {
            let pair_scores = verifier
                .verify_within(&[(&a.text, &b.text), (&b.text, &a.text)], wait)
                .ok()
                .flatten()
                .unwrap_or_default();
            let max_contra = pair_scores.iter().map(|s| s.contradict).fold(0.0f32, f32::max);
            let min_contra = pair_scores.iter().map(|s| s.contradict).fold(1.0f32, f32::min);
            let max_entail = pair_scores.iter().map(|s| s.support).fold(0.0f32, f32::max);
            if max_contra >= CONTRADICT_PEAK_FLOOR && min_contra >= CONTRADICT_BOTH_FLOOR {
                *operator = Operator::Conflict;
                proof.review.result = ReviewResult::Competing;
                return found(Decision::Supported {
                    memories: vec![a.rid, b.rid],
                    snippets: vec![],
                    conflict: true,
                });
            }
            if max_entail < 0.55
                && sa.support >= AMBIGUOUS_FLOOR
                && sb.support >= AMBIGUOUS_FLOOR
                && (sa.support - sb.support).abs() <= AMBIGUOUS_MAX_GAP
                && a.kind() == b.kind()
            {
                *operator = Operator::Observation;
                proof.review.result = ReviewResult::Competing;
                return found(Decision::Alternatives([a.rid, b.rid]));
            }
        }
    }

    // Standard grounded answer: keep the top-margin supporting memory(s) and/or snippet(s).
    let mems: Vec<&Memory> = top_mems.into_iter().take(3).map(|(m, _)| m).collect();
    let snips: Vec<(usize, &Snippet)> = if mems.is_empty() {
        supported_snips.into_iter().take(2).map(|(i, s, _)| (i, s)).collect()
    } else {
        vec![]
    };

    *operator = Operator::Observation;
    proof.review.result = if mems.is_empty() {
        ReviewResult::Message
    } else {
        ReviewResult::Assertion
    };
    found(Decision::selected(
        mems.into_iter().map(|m| m.rid).collect(),
        snips.into_iter().map(|(i, _)| i).collect(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_date_formats_known_epochs() {
        assert_eq!(iso_date(0), "1970-01-01");
        assert_eq!(iso_date(1_735_689_600_000), "2025-01-01");
    }

    #[test]
    fn fused_support_matches_open_w050_log_odds_symmetry() {
        // Equal complementary probabilities cancel to exactly 0.50 (logit = 0.0),
        // including at the 0.0 / 1.0 clamp boundaries (no f32 1.0 - 1e-6 rounding asymmetry).
        assert!((fused_support(0.80, 0.20) - 0.50).abs() < 1e-6);
        assert!((fused_support(0.10, 0.90) - 0.50).abs() < 1e-6);
        assert!((fused_support(0.0, 1.0) - 0.50).abs() < 1e-6);
        assert!((fused_support(1.0, 0.0) - 0.50).abs() < 1e-6);
        // Strong Stage 1 + mild Stage 2 uncertainty stays above 0.50 (prevents additive FNs).
        assert!(fused_support(0.95, 0.35) > 0.75);
        // Strong Stage 2 rescues a Stage-1 false negative.
        assert!(fused_support(0.20, 0.92) > 0.60);
        // Confident Stage 2 rejects a Stage-1 false positive.
        assert!(fused_support(0.85, 0.08) < 0.45);
    }
}
