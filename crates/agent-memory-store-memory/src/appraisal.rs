//! P1b-B2: calibration statistics and the tag window on the memory backend (model §4.3-§4.4).

use agent_memory_core::storage::*;

use crate::state::State;

/// The `kv` entry of one calibration row: `srs:<model>\0<dimension>` → `n mean m2 updated_at`.
pub fn stat_entry(model: &str, dimension: &str, s: &SelfReportStat) -> (String, String) {
    (
        format!("srs:{model}\u{0}{dimension}"),
        format!("{} {:e} {:e} {}", s.n, s.mean, s.m2, s.updated_at),
    )
}

pub fn self_report_stats(st: &State, model: &str, dimension: &str) -> Option<SelfReportStat> {
    let (k, _) = stat_entry(
        model,
        dimension,
        &SelfReportStat {
            n: 0,
            mean: 0.0,
            m2: 0.0,
            updated_at: 0,
        },
    );
    let v = st.kv.get(&k)?;
    let mut it = v.split(' ');
    Some(SelfReportStat {
        n: it.next()?.parse().ok()?,
        mean: it.next()?.parse().ok()?,
        m2: it.next()?.parse().ok()?,
        updated_at: it.next()?.parse().ok()?,
    })
}

/// C2: staged memories, of one trajectory or of all, by row id.
pub fn staged(st: &State, trajectory: Option<&str>, limit: u32) -> Vec<MemRid> {
    let mut v: Vec<MemRid> = st
        .memories
        .values()
        .filter(|m| m.status == agent_memory_core::model::enums::Status::Staged)
        .filter(|m| trajectory.is_none_or(|t| m.trajectory.as_deref() == Some(t)))
        .map(|m| m.rid)
        .collect();
    v.sort();
    v.truncate(limit as usize);
    v
}

pub fn trajectory_window(st: &State, trajectory: &str, from: Millis, to: Millis, limit: u32) -> Vec<MemRid> {
    let mut v: Vec<(Millis, MemRid)> = st
        .memories
        .values()
        .filter(|m| m.trajectory.as_deref() == Some(trajectory) && m.recorded_at >= from && m.recorded_at <= to)
        .map(|m| (m.recorded_at, m.rid))
        .collect();
    v.sort();
    v.into_iter().take(limit as usize).map(|x| x.1).collect()
}
