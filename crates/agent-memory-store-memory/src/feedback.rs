//! F1 on the memory backend: a memory's open feedback marks as one `kv` entry (`fbm:<rid>`), the
//! stand-in for the embedded schema's `feedback_marks` table.

use agent_memory_core::storage::*;

use crate::state::State;
use crate::txn::Txn;

/// F1: a memory's open feedback marks, one line each (`verdict any at terms`, terms in hex).
pub fn fbm_key(rid: MemRid) -> String {
    format!("fbm:{:020}", rid.0)
}

pub fn encode_marks(marks: &[FeedbackMark]) -> String {
    marks
        .iter()
        .map(|m| {
            let terms: Vec<String> = m.terms.iter().map(|t| format!("{t:016x}")).collect();
            format!("{} {} {} {}", m.verdict.to_i64(), u8::from(m.any), m.at, terms.join(","))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn decode_marks(rid: MemRid, v: &str) -> Vec<FeedbackMark> {
    v.lines()
        .filter_map(|l| {
            let mut p = l.splitn(4, ' ');
            let verdict = MarkVerdict::from_i64(p.next()?.parse().ok()?)?;
            let any = p.next()? == "1";
            let at = p.next()?.parse().ok()?;
            let terms = p
                .next()
                .unwrap_or("")
                .split(',')
                .filter(|s| !s.is_empty())
                .filter_map(|s| u64::from_str_radix(s, 16).ok())
                .collect();
            Some(FeedbackMark {
                memory: rid,
                verdict,
                any,
                terms,
                at,
            })
        })
        .collect()
}

/// F1: the open marks of the memories that exist, by memory, then `at`.
pub fn feedback_marks(st: &State, rids: &[MemRid]) -> Vec<FeedbackMark> {
    let mut sorted: Vec<MemRid> = rids.iter().copied().filter(|r| st.memories.contains_key(r)).collect();
    sorted.sort();
    sorted.dedup();
    let mut out = Vec::new();
    for r in sorted {
        if let Some(v) = st.kv.get(&fbm_key(r)) {
            let mut ms = decode_marks(r, v);
            ms.sort_by_key(|m| m.at);
            out.extend(ms);
        }
    }
    out
}

impl Txn<'_> {
    pub(crate) fn put_feedback_marks_impl(&mut self, m: &[FeedbackMark]) -> Result<(), StoreError> {
        for mark in m {
            if !self.st().memories.contains_key(&mark.memory) {
                continue;
            }
            let key = crate::feedback::fbm_key(mark.memory);
            let mut all = self
                .st()
                .kv
                .get(&key)
                .map(|v| crate::feedback::decode_marks(mark.memory, v))
                .unwrap_or_default();
            all.push(mark.clone());
            let v = crate::feedback::encode_marks(&all);
            self.log(|st| st.set_kv(key, Some(v)));
        }
        Ok(())
    }

    pub(crate) fn clear_feedback_marks_impl(&mut self, rids: &[MemRid]) -> Result<u64, StoreError> {
        let mut n = 0;
        for rid in rids {
            let key = crate::feedback::fbm_key(*rid);
            if let Some(v) = self.st().kv.get(&key) {
                n += crate::feedback::decode_marks(*rid, v).len() as u64;
                self.log(|st| st.set_kv(key, None));
            }
        }
        Ok(n)
    }

    pub(crate) fn drop_feedback_terms_impl(&mut self, terms: &[u64]) -> Result<u64, StoreError> {
        let rows: Vec<(String, String)> = self
            .st()
            .kv
            .range("fbm:".to_string().."fbm;".to_string())
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let mut n = 0;
        for (k, v) in rows {
            let Some(rid) = k.strip_prefix("fbm:").and_then(|r| r.parse().ok()).map(MemRid) else {
                continue;
            };
            let all = crate::feedback::decode_marks(rid, &v);
            let keep: Vec<FeedbackMark> = all
                .iter()
                .filter(|m| m.any || !m.terms.iter().any(|t| terms.contains(t)))
                .cloned()
                .collect();
            if keep.len() != all.len() {
                n += (all.len() - keep.len()) as u64;
                let nv = (!keep.is_empty()).then(|| crate::feedback::encode_marks(&keep));
                self.log(|st| st.set_kv(k, nv));
            }
        }
        Ok(n)
    }
}

/// C2: a memory's utility columns (`alpha beta obs wins`); absent means the prior.
pub fn ut_key(rid: MemRid) -> String {
    format!("ut:{:020}", rid.0)
}

fn decode_utility(v: &str) -> Option<Utility> {
    let mut p = v.split(' ');
    Some(Utility {
        alpha: p.next()?.parse().ok()?,
        beta: p.next()?.parse().ok()?,
        obs: p.next()?.parse().ok()?,
        wins: p.next()?.parse().ok()?,
    })
}

/// C2: the utility of the memories that exist, by memory.
pub fn utilities(st: &State, rids: &[MemRid]) -> Vec<(MemRid, Utility)> {
    let mut sorted: Vec<MemRid> = rids.iter().copied().filter(|r| st.memories.contains_key(r)).collect();
    sorted.sort();
    sorted.dedup();
    sorted
        .into_iter()
        .map(|r| (r, st.kv.get(&ut_key(r)).and_then(|v| decode_utility(v)).unwrap_or_default()))
        .collect()
}

impl Txn<'_> {
    pub(crate) fn put_utility_impl(&mut self, rid: MemRid, u: &Utility) -> Result<(), StoreError> {
        if !self.st().memories.contains_key(&rid) {
            return Err(StoreError::new(StoreErrorKind::NotFound, "unknown memory"));
        }
        let v = (!u.is_prior()).then(|| format!("{} {} {} {}", u.alpha, u.beta, u.obs, u.wins));
        self.log(|st| st.set_kv(ut_key(rid), v));
        Ok(())
    }
}
