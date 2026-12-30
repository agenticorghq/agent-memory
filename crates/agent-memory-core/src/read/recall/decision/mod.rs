//! Clean Recall decision orchestration: deterministic entity/policy scoping + local neural
//! semantic verification (`ports::Verifier`). Replaces the legacy 25k-line rule-based verifiers.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use super::{
    abstain::AbstainReason,
    episodes::{Snippet, Speakers},
    trace::{Operator, ReviewTrace},
};
use crate::config::RecallConfig;
use crate::ports::{QueryIntent, SecondStageChecker, Verifier};
use crate::read::{
    lexical::LexResult,
    privacy::Privacy,
    setting::{settings, Setting},
};
use crate::storage::*;

mod plan;
mod projection;
mod scope;
mod verify;

pub(super) use plan::Plan;
use projection::Decision;
pub(super) use projection::{Applied, Choice};
pub(super) use verify::Clock;

/// Auxiliary trace and detail data carried from decision into packing.
#[derive(Default)]
pub(super) struct Proof {
    pub details: HashMap<MemRid, String>,
    pub review: ReviewTrace,
    pub settings: HashMap<MemRid, Setting>,
    /// Stored messages that only ask what the query asks, with those that told the answer then, if any.
    pub asks: HashMap<(EpisodeRid, u32), Vec<(EpisodeRid, u32)>>,
}

/// What the query asks for. Without a question mark it costs one short pair to find out.
pub(super) fn plan<'a>(query: &'a str, verifier: Option<&dyn Verifier>, rc: &RecallConfig, deadline: Option<Instant>) -> Plan<'a> {
    let reader = verifier.filter(|v| rc.verify_on_read && v.ready() && v.reads_intent());
    let mut unread = None;
    let mut plan = Plan::compile(query, |q| {
        let scores = match reader? {
            v if verify::has_budget(rc.verifier_budget_ms, deadline) => {
                verify::ask(v, &[(q, QueryIntent::PAIR)], verify::max_wait(deadline))
            }
            _ => Err("verifier_late"),
        };
        unread = scores.as_ref().err().copied();
        scores.ok()?.first().map(|s| QueryIntent::from_scores(s, false))
    });
    match plan.intent {
        // A mark inside the query says enough: `run` asks about the memories next.
        QueryIntent::Question => unread = None,
        // Keywords are settled by their words. A guess that these are keywords must not do that: it
        // would find an answer to a question, or nothing, by the words alone.
        QueryIntent::Label if unread.is_some() => plan.intent = QueryIntent::Question,
        _ => {}
    }
    Plan { unread, ..plan }
}

/// Decides which already-authorized candidates answer the query, conflict, are ambiguous, or
/// should be abstained.
#[allow(clippy::too_many_arguments)]
pub(super) fn decide(
    txn: &dyn ReadTxn,
    plan: Plan<'_>,
    operator: &mut Operator,
    named: &[NodeRid],
    requested: &[String],
    ambiguous: bool,
    historical: bool,
    reading: bool,
    k: usize,
    clock: Clock,
    proof: &mut Proof,
    rows: &[(Memory, f64)],
    v_hits: &[(MemRid, f64)],
    by_aside: &HashSet<MemRid>,
    snippets: &[Snippet],
    speakers: &Speakers,
    lex: &LexResult,
    link_scope: Option<&Privacy>,
    access: (EpisodeEvidenceScope, &Privacy),
    verifier: Option<&dyn Verifier>,
    second_stage: Option<&dyn SecondStageChecker>,
    rc: &RecallConfig,
    deadline: Option<Instant>,
    degraded: &mut Vec<String>,
) -> Result<Choice, StoreError> {
    if ambiguous {
        *operator = Operator::Identity;
        return Ok(Decision::Ambiguous.into());
    }
    if plan.query.trim().is_empty() {
        return Ok(Choice::unchecked(Decision::Answerable));
    }
    if rows.is_empty() && snippets.is_empty() {
        return Ok(Decision::Abstain(AbstainReason::NoCandidates).into());
    }

    // A large recall fills a reader's context: it gets every candidate in rank order, narrowed only
    // to what the caller asked about by name. Picking an answer from it would drop the evidence that
    // a count, a sum or an order of events needs.
    if reading && requested.is_empty() {
        return Ok(Choice::unchecked(Decision::Answerable));
    }

    let head_cap = match plan.intent {
        _ if reading => rows.len(),
        plan::Intent::Label => 64,
        _ => k.max(24),
    };
    let head = &rows[..rows.len().min(head_cap)];
    let Some(mut scoped) = scope::resolve(txn, plan.query, head, named, requested, historical, link_scope)? else {
        return Ok(Decision::Abstain(AbstainReason::EntityScopedEmpty).into());
    };

    if reading {
        if scoped.eligible.is_empty() && snippets.is_empty() {
            return Ok(Decision::Abstain(AbstainReason::EntityScopedEmpty).into());
        }
        let ids = scoped.eligible.iter().map(|m| m.rid).collect();
        return Ok(Choice::unchecked(Decision::selected(ids, (0..snippets.len()).collect())));
    }

    if !plan.factual() {
        degraded.extend(plan.unread.map(String::from));
        if !scoped.direct.is_empty() {
            let ids = scoped.eligible.iter().map(|m| m.rid).collect();
            return Ok(Choice::unchecked(Decision::selected(ids, (0..snippets.len()).collect())));
        }
        return Ok(Choice::unchecked(Decision::Answerable));
    }

    let verifier = verifier.filter(|_| rc.verify_on_read);
    if verifier.is_some_and(|v| v.ready()) && !historical {
        let read = verify::candidates(&scoped.eligible, v_hits, rc.verifier_top);
        scoped.settings = settings(txn, &read, access.0, access.1)?;
        let in_place = scoped.settings.iter().filter(|(rid, s)| by_aside.contains(rid) && s.has_before());
        scoped.in_place = in_place.map(|(rid, _)| *rid).collect();
    }
    let choice = verify::run(
        plan,
        clock,
        &scoped,
        v_hits,
        snippets,
        speakers,
        lex,
        verifier,
        if rc.verify_on_read && rc.second_stage_check {
            second_stage
        } else {
            None
        },
        rc.verify_on_read,
        rc.verifier_top,
        rc.verifier_budget_ms,
        rc.second_stage_budget_ms,
        deadline,
        degraded,
        operator,
        proof,
    );
    proof.settings = scoped.settings;
    Ok(choice)
}
