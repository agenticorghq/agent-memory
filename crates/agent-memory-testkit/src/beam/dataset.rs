//! BEAM dataset loader, date parsing, and retrieval scoring helpers.

use std::collections::HashSet;
use std::path::Path;

use serde_json::Value;

#[derive(Debug, Clone)]
pub struct ChatMessage {
    pub id: i64,
    pub role: String,
    pub content: String,
    pub time_anchor_ms: i64,
}

#[derive(Debug, Clone)]
pub struct ProbingQuestion {
    pub category: String,
    pub index: usize,
    pub question: String,
    pub source_chat_ids: Vec<i64>,
    pub is_abstention: bool,
}

#[derive(Debug, Clone)]
pub struct BeamChat {
    pub tier: String,
    pub chat_id: String,
    pub messages: Vec<ChatMessage>,
    pub questions: Vec<ProbingQuestion>,
}

pub(crate) fn msg_tag(id: i64) -> String {
    let letters: String = blake3::hash(format!("beam-msg-{id}").as_bytes()).as_bytes()[..16]
        .iter()
        .map(|b| char::from(b'a' + b % 26))
        .collect();
    format!("beamm:{letters}")
}

pub(crate) fn exch_tag(first_id: i64, last_id: i64) -> String {
    let letters: String = blake3::hash(format!("beam-exch-{first_id}-{last_id}").as_bytes()).as_bytes()[..16]
        .iter()
        .map(|b| char::from(b'a' + b % 26))
        .collect();
    format!("beame:{letters}")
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

pub fn load_chats(data: &Path, tiers: &[String], limit_chats: Option<usize>) -> Result<Vec<BeamChat>, String> {
    let chats_root = if data.join("chats").is_dir() { data.join("chats") } else { data.to_path_buf() };
    let mut out = Vec::new();
    for tier in tiers {
        let tdir = chats_root.join(tier);
        if !tdir.is_dir() {
            return Err(format!("BEAM tier directory not found: {}", tdir.display()));
        }
        let mut ids: Vec<String> = std::fs::read_dir(&tdir)
            .map_err(|e| format!("{}: {e}", tdir.display()))?
            .filter_map(|e| e.ok())
            .filter(|e| e.path().is_dir())
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        ids.sort_by_key(|s| s.parse::<u64>().unwrap_or(u64::MAX));
        if let Some(lim) = limit_chats {
            ids.truncate(lim);
        }
        for cid in ids {
            let cdir = tdir.join(&cid);
            let chat_path = cdir.join("chat.json");
            let pq_path = cdir.join("probing_questions").join("probing_questions.json");
            if !chat_path.is_file() || !pq_path.is_file() {
                continue;
            }
            let chat_val: Value = serde_json::from_str(
                &std::fs::read_to_string(&chat_path).map_err(|e| format!("{}: {e}", chat_path.display()))?,
            )
            .map_err(|e| format!("{}: {e}", chat_path.display()))?;
            let pq_val: Value = serde_json::from_str(
                &std::fs::read_to_string(&pq_path).map_err(|e| format!("{}: {e}", pq_path.display()))?,
            )
            .map_err(|e| format!("{}: {e}", pq_path.display()))?;
            let mut messages = Vec::new();
            collect_messages(&chat_val, &mut messages);
            messages.sort_by_key(|m| m.id);
            let questions = parse_questions(&pq_val);
            out.push(BeamChat {
                tier: tier.clone(),
                chat_id: cid,
                messages,
                questions,
            });
        }
    }
    Ok(out)
}

fn collect_messages(v: &Value, out: &mut Vec<ChatMessage>) {
    match v {
        Value::Array(arr) => {
            for item in arr {
                collect_messages(item, out);
            }
        }
        Value::Object(map) => {
            if let (Some(role), Some(content), Some(id)) = (
                map.get("role").and_then(Value::as_str),
                map.get("content").and_then(Value::as_str),
                map.get("id").and_then(Value::as_i64),
            ) {
                let anchor = map.get("time_anchor").and_then(Value::as_str).unwrap_or("");
                out.push(ChatMessage {
                    id,
                    role: role.to_string(),
                    content: content.to_string(),
                    time_anchor_ms: parse_time_anchor(anchor),
                });
                return;
            }
            for val in map.values() {
                collect_messages(val, out);
            }
        }
        _ => {}
    }
}

fn parse_questions(v: &Value) -> Vec<ProbingQuestion> {
    let mut out = Vec::new();
    let Some(map) = v.as_object() else {
        return out;
    };
    for (cat, arr) in map {
        let Some(qs) = arr.as_array() else {
            continue;
        };
        for (idx, q) in qs.iter().enumerate() {
            let Some(text) = q.get("question").and_then(Value::as_str) else {
                continue;
            };
            let mut ids = Vec::new();
            if let Some(src) = q.get("source_chat_ids") {
                flatten_i64s(src, &mut ids);
            }
            ids.sort_unstable();
            ids.dedup();
            out.push(ProbingQuestion {
                category: cat.clone(),
                index: idx,
                question: text.to_string(),
                source_chat_ids: ids,
                is_abstention: cat == "abstention",
            });
        }
    }
    out
}

fn flatten_i64s(v: &Value, out: &mut Vec<i64>) {
    match v {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                out.push(i);
            }
        }
        Value::Array(arr) => {
            for x in arr {
                flatten_i64s(x, out);
            }
        }
        Value::Object(map) => {
            for val in map.values() {
                flatten_i64s(val, out);
            }
        }
        _ => {}
    }
}

/// Parses BEAM's `Month-DD-YYYY` (e.g. `March-15-2024`) or `YYYY-MM-DD` to UTC epoch ms.
pub fn parse_time_anchor(s: &str) -> i64 {
    let parts: Vec<&str> = s.trim().split('-').collect();
    if parts.len() == 3 {
        if let (Ok(y), Ok(m), Ok(d)) = (parts[0].parse::<i64>(), parts[1].parse::<u32>(), parts[2].parse::<u32>()) {
            return ymd_to_ms(y, m, d);
        }
        if let (Some(m), Ok(d), Ok(y)) = (month_num(parts[0]), parts[1].parse::<u32>(), parts[2].parse::<i64>()) {
            return ymd_to_ms(y, m, d);
        }
    }
    1_704_067_200_000
}

fn month_num(name: &str) -> Option<u32> {
    match name.to_ascii_lowercase().as_str() {
        "january" | "jan" => Some(1),
        "february" | "feb" => Some(2),
        "march" | "mar" => Some(3),
        "april" | "apr" => Some(4),
        "may" => Some(5),
        "june" | "jun" => Some(6),
        "july" | "jul" => Some(7),
        "august" | "aug" => Some(8),
        "september" | "sep" | "sept" => Some(9),
        "october" | "oct" => Some(10),
        "november" | "nov" => Some(11),
        "december" | "dec" => Some(12),
        _ => None,
    }
}

fn ymd_to_ms(y: i64, m: u32, d: u32) -> i64 {
    // Howard Hinnant's civil-from-days algorithm (inverse).
    let yr = if m <= 2 { y - 1 } else { y };
    let era = yr.div_euclid(400);
    let yoe = (yr - era * 400) as u64;
    let mp = if m > 2 { m - 3 } else { m + 9 } as u64;
    let doy = (153 * mp + 2) / 5 + (d.saturating_sub(1)) as u64;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe as i64 - 719_468;
    days * 86_400_000
}

pub(crate) fn any_in(ranked: &[i64], truth: &HashSet<i64>, k: usize) -> bool {
    ranked.iter().take(k).any(|id| truth.contains(id))
}

pub(crate) fn all_in(ranked: &[i64], truth: &HashSet<i64>, k: usize) -> bool {
    if truth.is_empty() {
        return false;
    }
    let top: HashSet<i64> = ranked.iter().take(k).copied().collect();
    truth.iter().all(|id| top.contains(id))
}

pub(crate) fn ndcg_at(ranked: &[i64], truth: &HashSet<i64>, k: usize) -> f64 {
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
    fn parses_time_anchor_formats() {
        assert_eq!(parse_time_anchor("2024-03-15"), parse_time_anchor("March-15-2024"));
        assert!(parse_time_anchor("March-15-2024") > parse_time_anchor("January-05-2024"));
    }

    #[test]
    fn flattens_nested_source_chat_ids() {
        let v = json!({"first_statement": [58, 60], "second_statement": [24]});
        let mut ids = Vec::new();
        flatten_i64s(&v, &mut ids);
        ids.sort_unstable();
        assert_eq!(ids, vec![24, 58, 60]);
    }

    #[test]
    fn computes_ndcg_exact() {
        let truth: HashSet<i64> = [10, 20].into_iter().collect();
        assert!((ndcg_at(&[10, 20, 30], &truth, 10) - 1.0).abs() < 1e-9);
        assert!(ndcg_at(&[99, 10, 20], &truth, 10) < 1.0);
        assert_eq!(ndcg_at(&[99, 98], &truth, 10), 0.0);
    }
}
