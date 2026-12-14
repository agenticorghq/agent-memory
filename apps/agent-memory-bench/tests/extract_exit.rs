//! A missing response must be visible to automation as well as in the report.
#![forbid(unsafe_code)]

use std::{fs, path::Path, process::Command, sync::Arc};

use agent_memory_extract::{prompt::Profile, Error, Extractor, RecordedExtractor, Request, Response, Usage};
use agent_memory_testkit::{
    backends::TempDir,
    longmemeval::{data, episodes},
};
use serde_json::{json, Value};

struct Empty;

impl Extractor for Empty {
    fn id(&self) -> (String, String) {
        ("offline".into(), "1".into())
    }

    fn extract(&self, _: &Request<'_>) -> Result<Response, Error> {
        let (model, version) = self.id();
        Ok(Response {
            model,
            version,
            payload: json!({"entities":[],"memories":[],"rule_proposals":[],"feedback":[],"opinion_updates":[],"watchpoints":[]})
                .to_string(),
            usage: Usage::default(),
        })
    }
}

fn record(dir: &Path) {
    let (questions, _) = data::load(dir).unwrap();
    let sessions = episodes::unique_by_id(&[&questions[0]]);
    let recorder = RecordedExtractor::record(dir.join("cache"), Arc::new(Empty));
    let (recorded, _) = episodes::extract_sessions(&sessions, Arc::new(recorder), 1, Profile::Agent, true).unwrap();
    assert_eq!(recorded.stats.failed, 0);
}

#[test]
fn replay_keeps_the_report_and_only_fails_on_a_miss() {
    let dir = TempDir::new("am-replay-exit").unwrap();
    let data = dir.path.join(data::S_FILE);
    fs::create_dir_all(data.parent().unwrap()).unwrap();
    let input = json!([{
        "question_id": "sample", "question_type": "single-session-user",
        "question_date": "2025/03/04 (Tue) 12:00", "question": "Which colour?",
        "haystack_session_ids": ["answer_sample"],
        "haystack_dates": ["2025/03/03 (Mon) 10:00"],
        "haystack_sessions": [[{"role": "user", "content": "My favourite colour is green.", "has_answer": true}]]
    }]);
    fs::write(data, input.to_string()).unwrap();
    for missing in [true, false] {
        if !missing {
            record(&dir.path);
        }
        for (mode, field) in [(&[][..], "failed"), (&["--all"][..], "failed_jobs")] {
            let path = dir.path.join(format!("{field}-{missing}.json"));
            let result = Command::new(env!("CARGO_BIN_EXE_agent-memory-bench"))
                .current_dir(&dir.path)
                .args([
                    "extract-sessions",
                    "--data",
                    ".",
                    "--cache",
                    "cache",
                    "--provider",
                    "replay",
                    "--half",
                    "all",
                ])
                .args(mode)
                .arg("--report")
                .arg(&path)
                .output()
                .unwrap();
            assert_eq!(result.status.code(), Some(i32::from(missing)), "{result:?}");
            let report: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
            assert_eq!(report[field], u64::from(missing), "{report}");
            if mode.is_empty() {
                assert_eq!(serde_json::from_slice::<Value>(&result.stdout).unwrap(), report);
            } else {
                assert_eq!(report["complete"], !missing);
                assert!(!String::from_utf8_lossy(&result.stderr).contains("retrying"));
            }
        }
    }
}
