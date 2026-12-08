//! Golden payloads per adapter version (`tests/golden/hooks/<harness>-<n>/`): each `*.json` is a
//! payload written from the harness's documented hook format, each `*.expected` what the adapter
//! makes of it. A harness changing its payload changes these files and the adapter's version,
//! never one without the other.

use agent_memory_proto::v1::capture_event::Event;

use super::*;

const GOLDEN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/hooks");

fn read(path: &str) -> String {
    std::fs::read_to_string(format!("{GOLDEN}/{path}")).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn render(a: &Adapted) -> String {
    let mut out = format!("session {}\n", a.session.as_deref().unwrap_or("-"));
    if a.events.is_empty() {
        out.push_str("nothing\n");
    }
    for e in &a.events {
        match e.event.as_ref().unwrap() {
            Event::Outcome(o) => {
                let word = wire::Outcome::try_from(o.outcome)
                    .unwrap()
                    .as_str_name()
                    .trim_start_matches("OUTCOME_")
                    .to_ascii_lowercase();
                out.push_str(&format!("outcome {} {word}: {}\n", o.source_kind, o.summary));
            }
            Event::Episode(ep) => {
                out.push_str("episode\n");
                for m in &ep.messages {
                    out.push_str(&format!("  {}: {}\n", m.role, m.text));
                }
            }
            other => panic!("{other:?}"),
        }
    }
    out
}

fn local(uid: u32) -> Transcript {
    Transcript { local: true, uid }
}

fn uid() -> u32 {
    agent_memory_platform::effective_uid()
}

fn parse_claude(name: &str, t: &Transcript) -> Result<Step, ApiError> {
    claude_code::parse(&read(&format!("claude-code-1/{name}.json")), None, t)
}

fn done(s: Step) -> Adapted {
    match s {
        Step::Done(a) => a,
        Step::NeedFile(p) => panic!("need_file {p}"),
    }
}

#[test]
fn claude_code_1_tool_hooks_match_their_golden_outcomes() {
    for name in [
        "post_tool_use_test_pass",
        "post_tool_use_failure_test",
        "post_tool_use_not_a_test",
        "post_tool_use_non_bash",
    ] {
        let got = render(&done(parse_claude(name, &local(uid())).unwrap()));
        assert_eq!(got, read(&format!("claude-code-1/{name}.expected")), "{name}");
    }
}

/// A transcript copied under a temporary directory, and the Stop payload that names it.
fn stop_payload(dir: &std::path::Path) -> (String, std::path::PathBuf) {
    let t = dir.join("sess-41.jsonl");
    std::fs::copy(format!("{GOLDEN}/claude-code-1/transcript.jsonl"), &t).unwrap();
    (read("claude-code-1/stop.json").replace("{{TRANSCRIPT}}", &t.to_string_lossy()), t)
}

fn temp() -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!(
        "am-hooks-{}-{}",
        std::process::id(),
        std::thread::current().name().unwrap_or("t").replace("::", "-")
    ));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn a_stop_hook_reads_the_transcript_when_the_server_is_local() {
    let dir = temp();
    let (payload, _) = stop_payload(&dir);
    let a = done(claude_code::parse(&payload, None, &local(uid())).unwrap());
    assert_eq!(render(&a), read("claude-code-1/stop.expected"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_remote_server_asks_for_the_file_and_then_takes_the_bytes() {
    let remote = Transcript { local: false, uid: uid() };
    let payload = read("claude-code-1/stop.json");
    match claude_code::parse(&payload, None, &remote).unwrap() {
        Step::NeedFile(p) => assert_eq!(p, "{{TRANSCRIPT}}"),
        _ => panic!("a remote server cannot read the file"),
    }
    let bytes = std::fs::read(format!("{GOLDEN}/claude-code-1/transcript.jsonl")).unwrap();
    let a = done(claude_code::parse(&payload, Some(&bytes), &remote).unwrap());
    assert_eq!(render(&a), read("claude-code-1/stop.expected"));
}

#[test]
fn the_path_validator_refuses_what_is_not_the_users_transcript() {
    let dir = temp();
    let (_, t) = stop_payload(&dir);
    assert!(validate_path(&t.to_string_lossy(), uid()).is_ok());
    // relative, `..`, missing, wrong extension, a directory, someone else's file
    assert!(validate_path("sess.jsonl", uid()).is_err());
    assert!(validate_path(&format!("{}/../{}", dir.display(), "x.jsonl"), uid()).is_err());
    assert!(validate_path(&format!("{}/nope.jsonl", dir.display()), uid()).is_err());
    let txt = dir.join("notes.txt");
    std::fs::write(&txt, "x").unwrap();
    assert!(validate_path(&txt.to_string_lossy(), uid()).is_err());
    assert!(validate_path(&dir.to_string_lossy(), uid()).is_err());
    assert!(validate_path(&t.to_string_lossy(), uid().wrapping_add(1)).is_err());
    // A symbolic link is followed to its target, which must itself pass.
    #[cfg(unix)]
    {
        let link = dir.join("link.jsonl");
        std::os::unix::fs::symlink("/etc/passwd", &link).unwrap();
        assert!(validate_path(&link.to_string_lossy(), uid()).is_err(), "/etc/passwd is no .jsonl");
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn only_the_last_256_kib_of_a_big_transcript_is_read_and_its_first_line_is_whole() {
    let dir = temp();
    let t = dir.join("big.jsonl");
    let mut text = String::new();
    for i in 0..4000 {
        text.push_str(&format!(
            "{{\"type\":\"assistant\",\"message\":{{\"role\":\"assistant\",\"content\":[{{\"type\":\"text\",\"text\":\"line {i} {}\"}}]}}}}\n",
            "x".repeat(100)
        ));
    }
    std::fs::write(&t, &text).unwrap();
    let got = read_tail(&t.to_string_lossy(), uid()).unwrap();
    assert!(got.len() as u64 <= MAX_TRANSCRIPT);
    assert!(got.starts_with(b"{\"type\""), "no partial first line");
    assert!(got.ends_with(b"\n"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn unknown_payloads_are_refused_with_the_reason() {
    let t = local(uid());
    let e = parse_claude("unknown_event", &t).err().unwrap();
    assert!(e.message.contains("PreToolUse"), "{}", e.message);
    assert_eq!(e.field.as_deref(), Some("hook.payload"));
    assert!(claude_code::parse("not json", None, &t).is_err());
    assert!(claude_code::parse("{\"hello\":1}", None, &t)
        .unwrap_err()
        .message
        .contains("hook_event_name"));
    assert!(codex::parse(&read("codex-1/unknown_type.json"))
        .unwrap_err()
        .message
        .contains("approval-requested"));
    assert!(codex::parse("{\"x\":1}").is_err());
    assert!(adapter("cursor", "").is_err());
    assert!(adapter("claude-code", "claude-code/2")
        .unwrap_err()
        .message
        .contains("claude-code/1"));
    assert!(adapter("codex", "codex/1").is_ok() && adapter("codex", "").is_ok());
}

#[test]
fn codex_1_turn_complete_matches_its_golden_episode() {
    let got = render(&done(codex::parse(&read("codex-1/agent_turn_complete.json")).unwrap()));
    assert_eq!(got, read("codex-1/agent_turn_complete.expected"));
}

#[test]
fn a_stop_hook_that_is_itself_a_stop_hook_loop_captures_nothing() {
    let p = r#"{"session_id":"s","hook_event_name":"Stop","stop_hook_active":true,"transcript_path":"/x.jsonl"}"#;
    assert!(done(claude_code::parse(p, None, &local(uid())).unwrap()).events.is_empty());
}

#[test]
fn an_interrupted_command_is_no_outcome() {
    let p = r#"{"session_id":"s","hook_event_name":"PostToolUse","tool_name":"Bash","tool_input":{"command":"cargo test"},"tool_response":{"interrupted":true}}"#;
    assert!(done(claude_code::parse(p, None, &local(uid())).unwrap()).events.is_empty());
}

#[test]
fn a_command_that_timed_out_is_a_timeout_not_a_failure_of_the_code() {
    let p = r#"{"session_id":"s","hook_event_name":"PostToolUseFailure","tool_name":"Bash","tool_input":{"command":"cargo test"},"error":"Command timed out after 120s"}"#;
    let a = done(claude_code::parse(p, None, &local(uid())).unwrap());
    assert!(render(&a).contains("outcome test timeout"), "{}", render(&a));
}
