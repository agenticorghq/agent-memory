//! The LongMemEval-S dataset as the adapter reads it (fixtures/external/longmemeval.md §1): the
//! cleaned release at the pinned Hugging Face revision, checked by size and blake3 (the blake3 of
//! the file whose sha256 the spike `spikes/lme-baseline` pins), sessions sorted by parsed date
//! (211 of the 500 S histories are not in date order in the file), the official retrieval corpus
//! (user turns only, `<session>_<1-based index among all turns>`, `answer` renamed `noans` for
//! turns without `has_answer` in evidence sessions) in the official order, and the splitting of
//! long turns into memories of at most 2,000 bytes (model §3.2, G1).

use std::path::Path;

use agent_memory_core::proto::time::days_from_civil;
use serde_json::Value;

/// The S file under the data directory.
pub const S_FILE: &str = "raw/lme/longmemeval_s_cleaned.json";
/// Hugging Face `xiaowu0162/longmemeval-cleaned` at this revision (the spike's pin).
pub const HF_REVISION: &str = "98d7416c24c778c2fee6e6f3006e7a073259d48f";
pub const S_BYTES: u64 = 277_383_467;
/// The spike's pin (checked there with sha256; recorded here for the report).
pub const S_SHA256: &str = "d6f21ea9d60a0d56f34a05b609c79c88a451d2ae03597821ea3d5a9678c3a442";
/// blake3 of the same file (the workspace has blake3, not sha256).
pub const S_BLAKE3: &str = "cd766d50fe982186db24cea5d73ffaccdda7e0fc1e6eac52bc1318898b4ad7f2";

/// The largest gist `remember` stores whole (model §3.2): longer turns are split.
pub const CHUNK_MAX: usize = 2_000;
/// The shortest text `remember` accepts (interfaces §8.1).
pub const TEXT_MIN: usize = 8;

/// One user turn: its 1-based index among all turns of its session, its text and its label.
#[derive(Debug, Clone)]
pub struct Turn {
    pub index: u32,
    pub text: String,
    pub has_answer: bool,
}

/// One message of a session as the dataset has it (user or assistant), for episodes.
#[derive(Debug, Clone)]
pub struct Message {
    pub role: String,
    pub text: String,
}

/// One session of a history.
#[derive(Debug, Clone)]
pub struct Session {
    pub id: String,
    /// `haystack_dates[i]` as written, and read as UTC.
    pub date: String,
    pub date_ms: i64,
    /// Its position in the file's haystack (the official corpus order).
    pub pos: usize,
    pub user_turns: Vec<Turn>,
    /// Every turn in order (the session as an episode, improvement cycle I2).
    pub messages: Vec<Message>,
}

/// One question with its history, sessions in chronological order (ties in file order).
#[derive(Debug, Clone)]
pub struct Question {
    pub id: String,
    pub qtype: String,
    pub question: String,
    pub question_date: String,
    pub question_date_ms: i64,
    pub sessions: Vec<Session>,
    pub unsorted_in_file: bool,
}

impl Question {
    /// Abstention questions (`_abs`) are skipped by the official retrieval scoring.
    pub fn is_abs(&self) -> bool {
        self.id.contains("_abs")
    }

    /// Whether a user turn carries `has_answer` (official: questions without one are skipped).
    pub fn has_user_target(&self) -> bool {
        self.sessions.iter().any(|s| s.user_turns.iter().any(|t| t.has_answer))
    }

    /// Scored by the official retrieval protocol.
    pub fn scored(&self) -> bool {
        !self.is_abs() && self.has_user_target()
    }

    /// The official turn corpus in the official order (haystack position, then turn): `(session
    /// index in self.sessions, turn index in that session's user_turns, corpus id)`.
    pub fn corpus(&self) -> Vec<(usize, usize, String)> {
        let mut by_pos: Vec<usize> = (0..self.sessions.len()).collect();
        by_pos.sort_by_key(|&i| self.sessions[i].pos);
        let mut out = Vec::new();
        for si in by_pos {
            let s = &self.sessions[si];
            for (ti, t) in s.user_turns.iter().enumerate() {
                out.push((si, ti, official_turn_id(&s.id, t)));
            }
        }
        out
    }
}

/// `run_retrieval.process_item_flat_index` (turn): `<sid>_<index>`, and in an evidence session a
/// turn without `has_answer` has every `answer` replaced by `noans` (Python's `str.replace`).
pub fn official_turn_id(sid: &str, t: &Turn) -> String {
    let id = format!("{sid}_{}", t.index);
    if sid.contains("answer") && !t.has_answer {
        id.replace("answer", "noans")
    } else {
        id
    }
}

/// `2023/05/20 (Sat) 02:21` read as UTC (no time zone in the data; G6), weekday checked.
pub fn parse_date(s: &str) -> Result<i64, String> {
    let b = s.as_bytes();
    let bad = || format!("unexpected date {s:?}");
    if b.len() != 22 || b[4] != b'/' || b[7] != b'/' || &b[10..12] != b" (" || &b[15..17] != b") " || b[19] != b':' {
        return Err(bad());
    }
    let num = |r: std::ops::Range<usize>| s[r].parse::<i64>().map_err(|_| bad());
    let (y, mo, d, h, mi) = (num(0..4)?, num(5..7)?, num(8..10)?, num(17..19)?, num(20..22)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 {
        return Err(bad());
    }
    let days = days_from_civil(y, mo as u32, d as u32);
    const WEEK: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    if WEEK[days.rem_euclid(7) as usize] != &s[12..15] {
        return Err(format!("weekday mismatch in {s:?}"));
    }
    Ok(days * 86_400_000 + (h * 60 + mi) * 60_000)
}

/// What the loader checked about the file.
#[derive(Debug, Clone)]
pub struct FileCheck {
    pub bytes: u64,
    pub blake3: String,
    pub pinned: bool,
}

fn str_of<'a>(v: &'a Value, key: &str) -> Result<&'a str, String> {
    v.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("missing string field {key}"))
}

/// Loads the S file: checks it, parses it, sorts every history by date, keeps user turns only.
pub fn load(data: &Path) -> Result<(Vec<Question>, FileCheck), String> {
    let path = data.join(S_FILE);
    let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let check = FileCheck {
        bytes: bytes.len() as u64,
        blake3: blake3::hash(&bytes).to_hex().to_string(),
        pinned: false,
    };
    let check = FileCheck {
        pinned: check.bytes == S_BYTES && check.blake3 == S_BLAKE3,
        ..check
    };
    let root: Value = serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    drop(bytes);
    let items = root.as_array().ok_or("the S file is not a JSON array")?;
    let mut out = Vec::with_capacity(items.len());
    for q in items {
        let id = str_of(q, "question_id")?.to_string();
        let dates = q.get("haystack_dates").and_then(Value::as_array).ok_or("haystack_dates")?;
        let ids = q
            .get("haystack_session_ids")
            .and_then(Value::as_array)
            .ok_or("haystack_session_ids")?;
        let sessions = q.get("haystack_sessions").and_then(Value::as_array).ok_or("haystack_sessions")?;
        if dates.len() != ids.len() || ids.len() != sessions.len() {
            return Err(format!("{id}: haystack lengths differ"));
        }
        let mut ss = Vec::with_capacity(sessions.len());
        for (pos, ((d, sid), sess)) in dates.iter().zip(ids).zip(sessions).enumerate() {
            let date = d.as_str().ok_or("date")?.to_string();
            let mut user_turns = Vec::new();
            let mut messages = Vec::new();
            for (i, t) in sess.as_array().ok_or("session")?.iter().enumerate() {
                messages.push(Message {
                    role: str_of(t, "role")?.to_string(),
                    text: str_of(t, "content")?.to_string(),
                });
                if str_of(t, "role")? != "user" {
                    continue;
                }
                user_turns.push(Turn {
                    index: i as u32 + 1,
                    text: str_of(t, "content")?.to_string(),
                    has_answer: t.get("has_answer").and_then(Value::as_bool).unwrap_or(false),
                });
            }
            ss.push(Session {
                id: sid.as_str().ok_or("session id")?.to_string(),
                date_ms: parse_date(&date).map_err(|e| format!("{id}: {e}"))?,
                date,
                pos,
                user_turns,
                messages,
            });
        }
        let unsorted_in_file = ss.windows(2).any(|w| w[0].date_ms > w[1].date_ms);
        // Chronological, ties in file order (a stable sort).
        ss.sort_by_key(|s| s.date_ms);
        let question_date = str_of(q, "question_date")?.to_string();
        out.push(Question {
            question_date_ms: parse_date(&question_date).map_err(|e| format!("{id}: {e}"))?,
            question_date,
            qtype: str_of(q, "question_type")?.to_string(),
            question: str_of(q, "question")?.to_string(),
            id,
            sessions: ss,
            unsorted_in_file,
        });
    }
    Ok((out, check))
}

/// Byte offsets where `text[start..]` may be cut within `max` bytes: the last paragraph break,
/// else the last sentence end (`.`, `!`, `?` then whitespace), else the last whitespace, each only
/// when it leaves at least half of `max`; else the last character boundary.
fn cut_point(text: &str, start: usize, max: usize) -> usize {
    let mut end = start + max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let window = &text[start..end];
    let half = max / 2;
    let after = |i: usize| i >= half;
    if let Some(i) = window.rfind('\n').filter(|&i| after(i)) {
        return start + i + 1;
    }
    let b = window.as_bytes();
    if let Some(i) = (half..b.len().saturating_sub(1))
        .rev()
        .find(|&i| matches!(b[i], b'.' | b'!' | b'?') && b[i + 1].is_ascii_whitespace())
    {
        return start + i + 1;
    }
    if let Some(i) = window.rfind(char::is_whitespace).filter(|&i| after(i)) {
        return start + i;
    }
    end
}

/// Splits a turn into memories of at most [`CHUNK_MAX`] bytes, at paragraph, then sentence, then
/// word boundaries (model §3.2: one memory per idea or paragraph, a shared tag). A turn within the
/// limit is one memory with its text unchanged. Pieces shorter than [`TEXT_MIN`] bytes after
/// trimming are dropped (`remember` refuses them); the second value counts them.
pub fn chunks(text: &str) -> (Vec<String>, usize) {
    if text.len() <= CHUNK_MAX {
        return (vec![text.to_string()], 0);
    }
    let mut out = Vec::new();
    let mut dropped = 0;
    let mut start = 0;
    while start < text.len() {
        let cut = if text.len() - start <= CHUNK_MAX {
            text.len()
        } else {
            cut_point(text, start, CHUNK_MAX)
        };
        let piece = text[start..cut].trim();
        if piece.len() >= TEXT_MIN {
            out.push(piece.to_string());
        } else if !piece.is_empty() {
            dropped += 1;
        }
        start = cut;
    }
    (out, dropped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_parse_as_utc_with_the_weekday_checked() {
        assert_eq!(parse_date("2023/05/20 (Sat) 02:21").unwrap(), 1_684_549_260_000);
        assert!(parse_date("2023/05/20 (Sun) 02:21").is_err());
        assert!(parse_date("2023-05-20 (Sat) 02:21").is_err());
    }

    #[test]
    fn official_ids_rename_answer_for_unlabelled_turns() {
        let t = |index, has_answer| Turn {
            index,
            text: String::new(),
            has_answer,
        };
        assert_eq!(official_turn_id("answer_4be1b6b4_2", &t(3, true)), "answer_4be1b6b4_2_3");
        assert_eq!(official_turn_id("answer_4be1b6b4_2", &t(5, false)), "noans_4be1b6b4_2_5");
        assert_eq!(official_turn_id("sharegpt_x_0", &t(1, false)), "sharegpt_x_0_1");
    }

    #[test]
    fn long_turns_split_at_boundaries_within_the_limit() {
        let short = "A short turn.";
        assert_eq!(chunks(short).0, vec![short.to_string()]);
        let para = format!("{}\n{}", "First paragraph sentence. ".repeat(50), "Second one here. ".repeat(80));
        let (c, d) = chunks(&para);
        assert_eq!(d, 0);
        assert!(c.len() >= 2 && c.iter().all(|x| x.len() <= CHUNK_MAX && x.len() >= TEXT_MIN));
        assert!(c[0].ends_with('.'), "cut at the paragraph break or a sentence end");
        let words = "word ".repeat(1000);
        assert!(chunks(&words).0.iter().all(|x| x.len() <= CHUNK_MAX && !x.ends_with(' ')));
        let nospace = "é".repeat(1500);
        let (c, _) = chunks(&nospace);
        assert_eq!(c.concat(), nospace, "a hard cut keeps every character");
    }
}
