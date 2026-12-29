//! Memora dataset loader, evidence extraction, and FAMA scoring helpers.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde_json::Value;

#[derive(Debug, Clone)]
pub struct MemoraTurn {
    pub session_id: u64,
    pub date_ms: i64,
    pub turn_num: u64,
    pub role: String,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct EvidenceItem {
    pub session_id: Option<u64>,
    pub value: Option<String>,
}

#[derive(Debug, Clone)]
pub struct MemoraQuestion {
    pub task_type: String,
    pub question_id: String,
    pub question: String,
    pub question_date_ms: i64,
    pub mem_items: Vec<EvidenceItem>,
    pub fgt_items: Vec<EvidenceItem>,
}

#[derive(Debug, Clone)]
pub struct PersonaRun {
    pub period: String,
    pub persona: String,
    pub sessions: usize,
    pub turns: Vec<MemoraTurn>,
    pub questions: Vec<MemoraQuestion>,
}

/// Computes retrieval-level MPA, FAA, and FAMA (`max(0, MPA - lambda * (1 - FAA))`).
pub fn score_retrieval_fama(
    mem_items: &[EvidenceItem],
    fgt_items: &[EvidenceItem],
    recalled_sids: &[u64],
    recalled_text_lower: &str,
) -> (f64, Option<f64>, f64) {
    let sid_set: HashSet<u64> = recalled_sids.iter().copied().collect();
    let matches = |it: &EvidenceItem| -> bool {
        if let Some(sid) = it.session_id {
            if sid_set.contains(&sid) {
                return true;
            }
        }
        if let Some(val) = &it.value {
            let norm = val.trim().to_ascii_lowercase();
            if norm.len() >= 3 && recalled_text_lower.contains(&norm) {
                return true;
            }
        }
        false
    };
    let n_p = mem_items.len();
    let n_f = fgt_items.len();
    let p_ok = mem_items.iter().filter(|it| matches(it)).count();
    let f_ok = fgt_items.iter().filter(|it| !matches(it)).count();
    let mpa = if n_p == 0 { 0.0 } else { p_ok as f64 / n_p as f64 };
    let faa = if n_f == 0 { None } else { Some(f_ok as f64 / n_f as f64) };
    let fama = fama_formula(p_ok, n_p, f_ok, n_f);
    (mpa, faa, fama)
}

/// Exact Memora §4.2 FAMA formula (`FAMA = max(0, MPA - lambda * (1 - FAA))`).
pub fn fama_formula(mem_ok: usize, mem_total: usize, fgt_ok: usize, fgt_total: usize) -> f64 {
    if mem_total == 0 && fgt_total == 0 {
        return 0.0;
    }
    let mpa = if mem_total > 0 { mem_ok as f64 / mem_total as f64 } else { 0.0 };
    if fgt_total == 0 {
        return mpa;
    }
    let faa = fgt_ok as f64 / fgt_total as f64;
    let lambda = fgt_total as f64 / (mem_total + fgt_total) as f64;
    (mpa - lambda * (1.0 - faa)).max(0.0)
}

pub(crate) fn sess_tag(sid: u64) -> String {
    let letters: String = blake3::hash(format!("memora-sess-{sid}").as_bytes()).as_bytes()[..16]
        .iter()
        .map(|b| char::from(b'a' + b % 26))
        .collect();
    format!("mems:{letters}")
}

pub(crate) fn split_utf8(s: &str, max_bytes: usize) -> Vec<String> {
    if s.len() <= max_bytes {
        return vec![s.to_string()];
    }
    let mut out = Vec::new();
    let mut start = 0;
    while start < s.len() {
        let mut end = (start + max_bytes).min(s.len());
        while end > start && !s.is_char_boundary(end) {
            end -= 1;
        }
        if end < s.len() {
            if let Some(sp) = s[start..end].rfind(char::is_whitespace) {
                if sp > max_bytes / 2 {
                    end = start + sp;
                }
            }
        }
        let piece = s[start..end].trim();
        if !piece.is_empty() {
            out.push(piece.to_string());
        }
        start = end;
        while start < s.len() && s.as_bytes()[start].is_ascii_whitespace() {
            start += 1;
        }
    }
    out
}

pub fn load_personas(data: &Path, periods: &[String], limit_personas: Option<usize>) -> Result<Vec<PersonaRun>, String> {
    let root = if data.join("data").is_dir() { data.join("data") } else { data.to_path_buf() };
    let mut out = Vec::new();
    for period in periods {
        let pdir = root.join(period);
        if !pdir.is_dir() {
            return Err(format!("Memora period directory not found: {}", pdir.display()));
        }
        let mut personas: Vec<String> = std::fs::read_dir(&pdir)
            .map_err(|e| format!("{}: {e}", pdir.display()))?
            .filter_map(|e| e.ok())
            .filter(|e| e.path().is_dir())
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        personas.sort();
        if let Some(lim) = limit_personas {
            personas.truncate(lim);
        }
        for persona in personas {
            let dir = pdir.join(&persona);
            let conv_dir = dir.join("conversations");
            let eq_path = dir.join(format!("evaluation_questions_{persona}.json"));
            if !conv_dir.is_dir() || !eq_path.is_file() {
                continue;
            }
            let mut sfiles: Vec<PathBuf> = std::fs::read_dir(&conv_dir)
                .map_err(|e| format!("{}: {e}", conv_dir.display()))?
                .filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("json"))
                .collect();
            sfiles.sort();
            let mut turns = Vec::new();
            for sf in &sfiles {
                let sv: Value = serde_json::from_str(
                    &std::fs::read_to_string(sf).map_err(|e| format!("{}: {e}", sf.display()))?,
                )
                .map_err(|e| format!("{}: {e}", sf.display()))?;
                let sid = sv.get("session_id").and_then(Value::as_u64).unwrap_or(0);
                let date_ms = parse_ymd(sv.get("date").and_then(Value::as_str).unwrap_or("2025-06-01"));
                if let Some(conv) = sv.get("conversation").and_then(Value::as_array) {
                    for t in conv {
                        let speaker = t.get("speaker").and_then(Value::as_str).unwrap_or("");
                        let role = if speaker == "user_agent" || speaker == "user" {
                            "user"
                        } else {
                            "assistant"
                        };
                        if let Some(msg) = t.get("message").and_then(Value::as_str) {
                            if !msg.trim().is_empty() {
                                turns.push(MemoraTurn {
                                    session_id: sid,
                                    date_ms,
                                    turn_num: t.get("turn").and_then(Value::as_u64).unwrap_or(0),
                                    role: role.to_string(),
                                    text: msg.to_string(),
                                });
                            }
                        }
                    }
                }
            }
            let eqv: Value = serde_json::from_str(
                &std::fs::read_to_string(&eq_path).map_err(|e| format!("{}: {e}", eq_path.display()))?,
            )
            .map_err(|e| format!("{}: {e}", eq_path.display()))?;
            let questions = parse_eval_questions(&eqv);
            out.push(PersonaRun {
                period: period.clone(),
                persona,
                sessions: sfiles.len(),
                turns,
                questions,
            });
        }
    }
    Ok(out)
}

fn parse_eval_questions(eqv: &Value) -> Vec<MemoraQuestion> {
    let mut out = Vec::new();
    let Some(qmap) = eqv.get("questions").and_then(Value::as_object) else {
        return out;
    };
    for (tt, arr) in qmap {
        let Some(qs) = arr.as_array() else {
            continue;
        };
        for q in qs {
            let Some(text) = q.get("question").and_then(Value::as_str) else {
                continue;
            };
            let qid = q.get("question_id").and_then(Value::as_str).unwrap_or("").to_string();
            let qdate = parse_ymd(q.get("question_date").and_then(Value::as_str).unwrap_or("2025-06-07"));
            let mut mem_items = Vec::new();
            if let Some(ev) = q.get("memory_evidence") {
                extract_evidence_items(ev, &mut mem_items);
            }
            let mut fgt_items = Vec::new();
            if let Some(ev) = q.get("forgetting_evidence") {
                extract_evidence_items(ev, &mut fgt_items);
            }
            out.push(MemoraQuestion {
                task_type: tt.to_ascii_lowercase(),
                question_id: qid,
                question: text.to_string(),
                question_date_ms: qdate,
                mem_items,
                fgt_items,
            });
        }
    }
    out
}

fn extract_evidence_items(v: &Value, out: &mut Vec<EvidenceItem>) {
    match v {
        Value::Array(arr) => {
            for item in arr {
                extract_evidence_items(item, out);
            }
        }
        Value::Object(map) => {
            if let Some(sid) = map.get("session_id").and_then(Value::as_u64) {
                let val = map
                    .get("value")
                    .or_else(|| map.get("item"))
                    .or_else(|| map.get("expense_type"))
                    .and_then(Value::as_str)
                    .map(str::to_string);
                out.push(EvidenceItem {
                    session_id: Some(sid),
                    value: val,
                });
                return;
            }
            // Content-type evidence (project proposals, meeting notes, email writeups) carries
            // string fields without session_id; extract the identifying title/purpose strings.
            for key in ["project_title", "meeting_title", "email_purpose", "title", "name"] {
                if let Some(s) = map.get(key).and_then(Value::as_str) {
                    if s.len() >= 4 {
                        out.push(EvidenceItem {
                            session_id: None,
                            value: Some(s.to_string()),
                        });
                    }
                }
            }
            for val in map.values() {
                extract_evidence_items(val, out);
            }
        }
        _ => {}
    }
}

fn parse_ymd(s: &str) -> i64 {
    let parts: Vec<&str> = s.trim().split('-').collect();
    if parts.len() == 3 {
        if let (Ok(y), Ok(m), Ok(d)) = (parts[0].parse::<i64>(), parts[1].parse::<u32>(), parts[2].parse::<u32>()) {
            let yr = if m <= 2 { y - 1 } else { y };
            let era = yr.div_euclid(400);
            let yoe = (yr - era * 400) as u64;
            let mp = if m > 2 { m - 3 } else { m + 9 } as u64;
            let doy = (153 * mp + 2) / 5 + (d.saturating_sub(1)) as u64;
            let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
            let days = era * 146_097 + doe as i64 - 719_468;
            return days * 86_400_000;
        }
    }
    1_748_736_000_000
}

pub(crate) fn ndcg_at_u64(ranked: &[u64], truth: &HashSet<u64>, k: usize) -> f64 {
    if truth.is_empty() {
        return 0.0;
    }
    let dcg: f64 = ranked
        .iter()
        .take(k)
        .enumerate()
        .filter(|(_, id)| truth.contains(id))
        .map(|(i, _)| 1.0 / ((i + 2) as f64).log2())
        .sum();
    let ideal_n = truth.len().min(k);
    let idcg: f64 = (0..ideal_n).map(|i| 1.0 / ((i + 2) as f64).log2()).sum();
    if idcg == 0.0 { 0.0 } else { dcg / idcg }
}

pub(crate) fn percentiles(vals: &[f64]) -> (f64, f64) {
    if vals.is_empty() {
        return (0.0, 0.0);
    }
    let mut v = vals.to_vec();
    v.sort_by(|a, b| a.total_cmp(b));
    let at = |p: f64| v[((v.len() as f64 * p) as usize).min(v.len() - 1)];
    (at(0.50), at(0.95))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn fama_formula_matches_paper() {
        assert!((fama_formula(4, 5, 0, 0) - 0.8).abs() < 1e-9);
        assert!((fama_formula(5, 5, 5, 5) - 1.0).abs() < 1e-9);
        assert!((fama_formula(5, 5, 0, 5) - 0.5).abs() < 1e-9);
        assert_eq!(fama_formula(1, 5, 0, 5), 0.0);
    }

    #[test]
    fn extracts_session_and_content_evidence() {
        let ev = json!({
            "remaining_tasks": [{"value": "Plan schedule", "session_id": 10}],
            "content_data": {"project_title": "Federated Learning"}
        });
        let mut items = Vec::new();
        extract_evidence_items(&ev, &mut items);
        assert_eq!(items.len(), 2);
        assert!(items.iter().any(|i| i.session_id == Some(10)));
        assert!(items.iter().any(|i| i.value.as_deref() == Some("Federated Learning")));
    }
}
