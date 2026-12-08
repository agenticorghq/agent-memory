//! Stage appraise and the `reappraise` job (ingestion §6, model §4): gathers a memory's signals,
//! calibrates the agent's self-report (once), combines the channels into salience, valence,
//! surprise and the emotion labels, tags the same trajectory's neighbours of a salient event, and
//! writes the appraisal with an `appraised` event. The signal log stays append-only: a late outcome
//! adds signals and a `reappraise` job recomputes from the whole log.

use agent_memory_proto::v1::EventKind;

use crate::appraisal::combine::{combine, Combined};
use crate::appraisal::{calibrate, CALIBRATED, SELF_REPORT};
use crate::engine::Engine;
use crate::error::ApiError;
use crate::model::enums::{Stage, Trust};
use crate::model::query::MemoryFilter;
use crate::runtime::lanes::Priority;
use crate::storage::*;

use super::{jobs, StageCtx};

/// The model label of the statistics a self-report without a `model:` tag calibrates against: the
/// unlabelled ones. An admin connection's `meta.session.model` labels its self-reports (model §4.3).
pub const MODEL_LABEL: &str = "";
/// `S` at which a salient memory tags its trajectory's neighbours (model §4.4).
pub const TAG_AT: f64 = 0.6;
/// The tag window around the event, and the decay constant of its signal.
pub const TAG_BEFORE_MS: i64 = 30 * 60_000;
pub const TAG_AFTER_MS: i64 = 10 * 60_000;
pub const TAG_TAU_MS: f64 = 30.0 * 60_000.0;
/// Priority of the backfill's jobs (below every stage job: ingestion §3.5 gives 100 and up).
pub const BACKFILL_PRIORITY: i64 = 1;
/// `store_meta` key of the backfill's cursor (decision D6).
pub const BACKFILL_KEY: &str = "appraisal_backfill";
/// Memories queued per backfill step.
pub const BACKFILL_BATCH: u32 = 200;

/// The dimensions a self-report updates: `intensity`, and each `felt:<label>` it names.
fn dimensions(s: &SignalWrite) -> Vec<String> {
    let mut d = vec!["intensity".to_string()];
    d.extend(s.tags.iter().filter(|t| t.starts_with("felt:")).cloned());
    d
}

/// Calibrates the memory's raw self-report once: updates the statistics and appends the calibrated
/// signal that every later appraisal reads.
fn calibrate_self_report(txn: &mut dyn WriteTxn, m: &Memory, sigs: &mut Vec<SignalWrite>, now: Millis) -> Result<(), ApiError> {
    if sigs.iter().any(|s| s.source_kind == CALIBRATED) {
        return Ok(());
    }
    let raws: Vec<SignalWrite> = sigs.iter().filter(|s| s.source_kind == SELF_REPORT).cloned().collect();
    for raw in raws {
        let mut best: f64 = 0.0;
        let label = raw
            .tags
            .iter()
            .find_map(|t| t.strip_prefix(crate::write::intake::MODEL_TAG))
            .unwrap_or(MODEL_LABEL)
            .to_string();
        for dim in dimensions(&raw) {
            let stat = txn.self_report_stats(&label, &dim)?;
            let r = f64::from(raw.value).clamp(0.0, 1.0);
            best = best.max(calibrate::x_self(r, stat.as_ref()));
            txn.put_self_report_stats(&label, &dim, &calibrate::update(stat.as_ref(), r, now))?;
        }
        let cal = SignalWrite {
            memory: m.rid,
            value: best as f32,
            source_kind: CALIBRATED.into(),
            source_trust: Trust::Agent,
            at: now,
            ..raw
        };
        txn.put_signals(std::slice::from_ref(&cal))?;
        sigs.push(cal);
    }
    Ok(())
}

fn event_data(c: &Combined, extra: &[(&str, &str)]) -> Vec<(String, String)> {
    let a = &c.appraisal;
    let mut d = vec![
        ("salience".to_string(), format!("{:.3}", a.salience)),
        ("valence".to_string(), format!("{:.3}", a.valence)),
        ("surprise".to_string(), format!("{:.3}", a.surprise)),
        ("emotion".to_string(), crate::model::emotion_word(a.emotion.max(1)).to_string()),
        (
            "emotion2".to_string(),
            if a.emotion2 > 1 {
                crate::model::emotion_word(a.emotion2).to_string()
            } else {
                String::new()
            },
        ),
    ];
    d.extend(extra.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())));
    d
}

/// The appraise stage: Encoded → Appraised.
pub fn run(txn: &mut dyn WriteTxn, lease: &Lease, ctx: &StageCtx) -> Result<(), ApiError> {
    let Some(m) = jobs::target_memory(txn, lease)? else { return Ok(()) };
    if m.stage >= Stage::Appraised {
        return Ok(());
    }
    let now = ctx.now;
    let mut sigs = txn.signals_in(&[m.rid])?;
    calibrate_self_report(txn, &m, &mut sigs, now)?;
    let c = combine(&sigs);
    txn.update_memories(&[MemoryChange {
        rid: m.rid,
        appraisal: Some(c.appraisal),
        ..Default::default()
    }])?;
    let fresh = Memory {
        appraisal: c.appraisal,
        ..m.clone()
    };
    tag_neighbours(txn, &fresh, &sigs, now)?;
    let data = event_data(&c, &[]);
    jobs::advance_with(txn, &fresh, Stage::Appraised, now, data)
}

/// The `reappraise` job: recomputes from the whole signal log; an unchanged appraisal writes
/// nothing. A memory that has not been appraised yet is left to its own stage, which gathers
/// every signal there is.
pub fn reappraise(txn: &mut dyn WriteTxn, lease: &Lease, ctx: &StageCtx) -> Result<(), ApiError> {
    let Some(m) = jobs::target_memory(txn, lease)? else { return Ok(()) };
    if m.stage < Stage::Appraised {
        return Ok(());
    }
    let now = ctx.now;
    let mut sigs = txn.signals_in(&[m.rid])?;
    calibrate_self_report(txn, &m, &mut sigs, now)?;
    first_success(txn, &m, &mut sigs, now)?;
    let c = combine(&sigs);
    if same(&m.appraisal, &c.appraisal) {
        return Ok(());
    }
    txn.update_memories(&[MemoryChange {
        rid: m.rid,
        appraisal: Some(c.appraisal),
        ..Default::default()
    }])?;
    let fresh = Memory {
        appraisal: c.appraisal,
        ..m.clone()
    };
    tag_neighbours(txn, &fresh, &sigs, now)?;
    txn.append_events(&[NewEvent {
        at: now,
        kind: EventKind::Appraised as i32,
        subject: format!("m:{}", m.id.hyphenated()),
        session: m.session.clone(),
        data: [
            vec![("ref".to_string(), m.r#ref.clone())],
            event_data(&c, &[("reason", "reappraised")]),
        ]
        .concat(),
    }])?;
    Ok(())
}

fn same(a: &crate::model::memory::Appraisal, b: &crate::model::memory::Appraisal) -> bool {
    (a.salience - b.salience).abs() < 1e-6
        && (a.valence - b.valence).abs() < 1e-6
        && (a.surprise - b.surprise).abs() < 1e-6
        && a.emotion == b.emotion
        && a.emotion2 == b.emotion2
}

/// The outcome row "first success after two or more failures in the trajectory" (model §4.2):
/// 0.6, valence +0.8, tag `success`, with surprise 0.5, added once to a success the host reported
/// (capture writes the plain default, 0.3 and +0.5) when two earlier memories of the trajectory
/// carry a failure outcome.
fn first_success(txn: &mut dyn WriteTxn, m: &Memory, sigs: &mut Vec<SignalWrite>, now: Millis) -> Result<(), ApiError> {
    let Some(traj) = &m.trajectory else { return Ok(()) };
    let has = |t: &str, s: &SignalWrite| s.tags.iter().any(|x| x == t || x == &format!("outcome:{t}"));
    if sigs.iter().any(|s| s.tags.iter().any(|t| t == "first_success")) {
        return Ok(());
    }
    let Some(base) = sigs
        .iter()
        .find(|s| s.channel == "outcome" && has("success", s) && s.source_kind != SELF_REPORT)
        .cloned()
    else {
        return Ok(());
    };
    let earlier: Vec<MemRid> = txn
        .trajectory_window(traj, 0, m.recorded_at, 500)?
        .into_iter()
        .filter(|r| *r != m.rid)
        .collect();
    let failed = txn
        .signals_in(&earlier)?
        .iter()
        .filter(|s| s.channel == "outcome" && has("failure", s))
        .map(|s| s.memory)
        .collect::<std::collections::HashSet<_>>()
        .len();
    if failed < 2 {
        return Ok(());
    }
    let add = [
        SignalWrite {
            value: 0.6,
            valence: Some(0.8),
            tags: vec!["success".into(), "first_success".into()],
            at: now,
            ..base.clone()
        },
        SignalWrite {
            channel: "surprise".into(),
            value: 0.5,
            valence: None,
            tags: vec!["first_success".into()],
            source_kind: "engine".into(),
            source_trust: m.trust,
            at: now,
            ..base
        },
    ];
    txn.put_signals(&add)?;
    sigs.extend(add);
    Ok(())
}

/// Behavioural tagging (model §4.4): a memory whose own evidence reaches `S ≥ 0.6` gives the memories
/// of its trajectory recorded within 30 minutes before or 10 after a `tag` signal
/// `x = S · e^{−|Δt|/30 min}`, and queues their re-appraisal. Tag signals themselves never tag.
fn tag_neighbours(txn: &mut dyn WriteTxn, m: &Memory, sigs: &[SignalWrite], now: Millis) -> Result<(), ApiError> {
    let Some(trajectory) = &m.trajectory else { return Ok(()) };
    let own: Vec<SignalWrite> = sigs.iter().filter(|s| s.channel != "tag").cloned().collect();
    let base = f64::from(combine(&own).appraisal.salience);
    if base < TAG_AT {
        return Ok(());
    }
    let near = txn.trajectory_window(trajectory, m.recorded_at - TAG_BEFORE_MS, m.recorded_at + TAG_AFTER_MS, 200)?;
    let rids: Vec<MemRid> = near.into_iter().filter(|r| *r != m.rid).collect();
    let mut signals = Vec::new();
    let mut jobs_out = Vec::new();
    for n in txn.memories(&rids)? {
        let dt = (n.recorded_at - m.recorded_at).abs() as f64;
        let x = base * (-dt / TAG_TAU_MS).exp();
        if x <= 0.01 {
            continue;
        }
        signals.push(SignalWrite {
            memory: n.rid,
            channel: "tag".into(),
            value: x as f32,
            valence: None,
            tags: vec![],
            source_kind: "engine".into(),
            source_trust: n.trust,
            at: now,
        });
        if n.stage >= Stage::Appraised {
            jobs_out.push(jobs::new_job_for(JobKind::Reappraise, &n, now));
        }
    }
    if !signals.is_empty() {
        txn.put_signals(&signals)?;
        txn.enqueue(&jobs_out)?;
    }
    Ok(())
}

/// Queues the re-appraisal of memories (a late outcome, feedback, a link that added signals).
pub fn request(txn: &mut dyn WriteTxn, rids: &[MemRid], now: Millis) -> Result<(), ApiError> {
    let jobs_out: Vec<NewJob> = txn
        .memories(rids)?
        .iter()
        .filter(|m| m.stage >= Stage::Appraised)
        .map(|m| jobs::new_job_for(JobKind::Reappraise, m, now))
        .collect();
    txn.enqueue(&jobs_out)?;
    Ok(())
}

/// One step of the backfill for stores written before appraisal existed (decision D6): queues
/// `reappraise` jobs at the lowest priority for the next batch of memories after the cursor, and
/// records `done` when none is left. Returns whether the backfill is finished.
pub fn backfill_step(txn: &mut dyn WriteTxn, now: Millis) -> Result<bool, ApiError> {
    let state = txn.meta_value(BACKFILL_KEY)?;
    if state.as_deref() == Some("done") {
        return Ok(true);
    }
    let cursor: u64 = state.as_deref().and_then(|s| s.parse().ok()).unwrap_or(0);
    let rids = txn.export_rids(ExportTable::Memory, cursor, BACKFILL_BATCH)?;
    let Some(last) = rids.last().copied() else {
        txn.set_meta_value(BACKFILL_KEY, "done")?;
        return Ok(true);
    };
    let mems: Vec<MemRid> = rids.iter().map(|r| MemRid(*r)).collect();
    let queued: Vec<NewJob> = txn
        .memories(&mems)?
        .iter()
        .filter(|m| m.stage >= Stage::Appraised && !m.is_rule())
        .map(|m| NewJob {
            priority: BACKFILL_PRIORITY,
            ..jobs::new_job(JobKind::Reappraise, m.rid, now)
        })
        .collect();
    txn.enqueue(&queued)?;
    // Memories written before activation existed start theirs here (creation at `recorded_at`).
    for m in txn.memories(&mems)? {
        if m.stage >= Stage::Consolidated {
            super::consolidate::init_activation(txn, &m, now)?;
        }
    }
    txn.set_meta_value(BACKFILL_KEY, &last.to_string())?;
    Ok(false)
}

/// Runs the backfill of one agent's store to its end, a batch per lane operation (the sleep
/// cycle's slot; the lane yields between batches). Returns how many batches ran.
pub fn backfill_agent(engine: &Engine, agent: &AgentId) -> Result<u32, ApiError> {
    let Some((_, store)) = engine.stores.active(agent)? else {
        return Ok(0);
    };
    let mut batches = 0;
    loop {
        let now = engine.now();
        let (done, _) = engine
            .lanes
            .submit(agent, store.clone(), Priority::Maintenance, move |txn| backfill_step(txn, now))?;
        batches += 1;
        if done {
            return Ok(batches);
        }
    }
}

/// Whether the memory has appraisal evidence behind it: before the first appraisal, and for a
/// store written before P1b until its backfill reaches it, `I` is 1 (decision D6).
pub fn is_appraised(m: &Memory) -> bool {
    m.stage >= Stage::Appraised && (m.appraisal.salience > 0.0 || m.appraisal.emotion > 0 || m.appraisal.surprise > 0.0)
}

#[allow(dead_code)]
fn _filter_is_used(_: &MemoryFilter) {}
