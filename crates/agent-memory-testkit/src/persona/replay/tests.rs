use super::*;

fn step(id: &str, method: &'static str, input: Value, probe: bool) -> Step {
    Step {
        at_ms: 1_735_689_600_000,
        session: "authored-session".into(),
        id: id.into(),
        method,
        input,
        probe,
    }
}

#[test]
fn identity_edits_can_be_returned_as_factual_memories() {
    let history = History {
        preload: 0,
        steps: vec![
            step(
                "purpose",
                "IdentityEdit",
                json!({"facet":"purpose","text":"Help the volunteer archivists prepare the traveling exhibition."}),
                false,
            ),
            step(
                "query",
                "Recall",
                json!({"query":"volunteer archivists traveling exhibition"}),
                true,
            ),
        ],
    };
    let observed = replay(&history, &RunOptions::new(BackendKind::Memory), Mode::Settled).unwrap();
    assert_eq!(observed[0].execution, Execution::Completed);
    assert!(observed[0].ranked.iter().any(|id| id == "purpose"), "{observed:?}");
}

#[test]
fn replay_binds_real_refs_and_episode_sequences_after_sqlite_reopen() {
    let history = History {
        preload: 0,
        steps: vec![
            step(
                "ledger",
                "Remember",
                json!({"text": "The weekly ledger uses copper dividers."}),
                false,
            ),
            step(
                "conversation",
                "Capture",
                json!({"events": [{"episode": {"messages": [
                    {"role": "user", "text": "The garden grows hydrangeas."},
                    {"role": "user", "text": "The stage has chrysanthemum garlands."}
                ]}}]}),
                false,
            ),
            step("get-ledger", "Get", json!({"refs": [{"$ref": "ledger"}]}), true),
            step(
                "find-message",
                "Recall",
                json!({"query": "chrysanthemum garlands", "max_tokens": 1000}),
                true,
            ),
        ],
    };
    for (backend, mode) in [(BackendKind::Memory, Mode::Settled), (BackendKind::SqliteNormal, Mode::Reopened)] {
        let observations = replay(&history, &RunOptions::new(backend), mode).unwrap();
        assert_eq!(observations[0].execution, Execution::Completed, "{observations:?}");
        assert_eq!(observations[0].ranked, ["ledger"]);
        let recall = &observations[1];
        assert_eq!(recall.execution, Execution::Completed, "{recall:?}");
        assert!(recall.snippets.contains(&"conversation#1".to_owned()), "{recall:?}");
        assert!(recall
            .surfaces
            .iter()
            .any(|(path, text)| path == "rendered" && text.contains("chrysanthemum garlands")));
        assert!(!recall.surfaces.iter().any(|(_, text)| text.contains("conversation#1")));
    }
}

#[test]
fn failed_setup_and_unavailable_reopen_still_report_each_case() {
    let history = History {
        preload: 0,
        steps: vec![
            step("broken", "Remember", json!({"text": "x"}), false),
            step("read", "Recall", json!({"query": "the ledger"}), true),
            step(
                "future-feature",
                "Unsupported",
                json!({"reason": "knowledge revision is unavailable"}),
                true,
            ),
        ],
    };
    let options = RunOptions::new(BackendKind::Memory);
    let observations = replay(&history, &options, Mode::Immediate).unwrap();
    assert!(matches!(&observations[0].execution, Execution::Blocked(why) if why.contains("broken")));
    assert_eq!(observations[0].elapsed_us, 0);
    assert!(matches!(&observations[1].execution, Execution::Unsupported(why) if why.contains("knowledge revision")));
    let reopened = replay(&history, &options, Mode::Reopened).unwrap();
    assert!(reopened.iter().all(|out| matches!(out.execution, Execution::Unsupported(_))));
}

#[test]
fn hooks_require_the_server_without_blocking_independent_capacity_probes() {
    let payload = json!({
        "session_id": "host-session", "cwd": "/home/dev/workshop", "hook_event_name": "PostToolUse",
        "tool_name": "Bash", "tool_input": {"command": "cargo test -p workshop && echo 'unrelated message'"},
        "tool_response": {"stdout": "unrelated message", "stderr": "", "interrupted": false}
    });
    let history = History {
        preload: 0,
        steps: vec![
            step(
                "hook",
                "Capture",
                json!({"hook": {"harness": "claude-code", "format": "claude-code/1", "payload": payload.to_string()}}),
                false,
            ),
            step("hook-text", "Get", json!({"refs": [{"$ref": "hook"}]}), true),
            step("hook-relevance", "Recall", json!({"query": "the hook outcome"}), true),
            step(
                "capacity",
                "Capacity",
                json!({"events": [{"episode": {"messages": [
                    {"role": "user", "text": "Independent capture."}
                ]}}]}),
                true,
            ),
        ],
    };
    let observations = replay(&history, &RunOptions::new(BackendKind::Memory), Mode::Immediate).unwrap();
    assert!(observations[..2]
        .iter()
        .all(|out| matches!(&out.execution, Execution::Unsupported(why) if why.contains("hook"))));
    assert_eq!(observations[2].execution, Execution::Completed);
    assert!(observations[2].surfaces.contains(&("capacity".into(), "intact".into())));

    let mut options = RunOptions::new(BackendKind::Memory);
    options.server = true;
    let observations = replay(&history, &options, Mode::Settled).unwrap();
    assert_eq!(observations[0].execution, Execution::Completed, "{observations:?}");
    assert_eq!(observations[0].ranked, ["hook"]);
    assert!(observations[0]
        .surfaces
        .iter()
        .any(|(_, text)| text.contains("cargo test -p workshop")));
    assert!(!observations[0].surfaces.iter().any(|(_, text)| text.contains("unrelated message")));
}

#[test]
fn erasure_race_scores_the_old_lease_and_the_independent_control() {
    let mut steps = Vec::new();
    let mut gold = Vec::new();
    super::super::continuity::append(&mut steps, &mut gold, 1_735_689_600_000, super::super::types::Split::Fit);
    steps.retain(|step| step.id == "c-erasure-stale-job");
    let history = History { preload: 0, steps };
    let gold = gold.into_iter().find(|row| row.id == "c-erasure-stale-job").unwrap();
    for (backend, mode, server) in [
        (BackendKind::Memory, Mode::Immediate, false),
        (BackendKind::Memory, Mode::Settled, true),
        (BackendKind::SqliteNormal, Mode::Reopened, false),
        (BackendKind::SqliteNormal, Mode::Reopened, true),
    ] {
        let mut options = RunOptions::new(backend);
        options.server = server;
        let observations = replay(&history, &options, mode).unwrap();
        let out = &observations[0];
        assert_eq!(out.execution, Execution::Completed, "{backend:?} {mode:?} server={server}: {out:?}");
        let score = super::super::score::score(&gold, out, 10);
        assert!(
            score.violations.is_empty(),
            "{backend:?} {mode:?} server={server}: {score:?}, {out:?}"
        );
    }
}

#[test]
fn capacity_compares_persisted_messages_and_the_final_marker() {
    let marker = "Marker!";
    let exact = 262_144 - marker.len();
    let text = "é".repeat(exact / 2) + "x";
    assert_eq!(text.len(), exact);
    let capture = |text: String| {
        json!({"events": [{"episode": {"messages": [
            {"role": "user", "text": text}, {"role": "user", "text": marker}
        ]}}]})
    };
    let history = History {
        preload: 0,
        steps: vec![
            step("boundary", "Capacity", capture(text.clone()), true),
            step("overflow", "Capacity", capture(text + "x"), true),
        ],
    };
    let observations = replay(&history, &RunOptions::new(BackendKind::Memory), Mode::Immediate).unwrap();
    assert!(observations.iter().all(|o| o.execution == Execution::Completed), "{observations:?}");
    assert!(observations[0].surfaces.contains(&("capacity".into(), "intact".into())));
    let overflow = observations[1].surfaces.iter().find(|(path, _)| path == "capacity").unwrap();
    assert!(matches!(overflow.1.as_str(), "partial" | "rejected"), "{observations:?}");
}

#[test]
fn unbound_replies_keep_rank_slots_and_report_where_binding_failed() {
    let mut out = Observation::default();
    Bindings::default().observe(
        "Recall",
        &json!({
            "memories": [{"ref": "m-0123456789", "text": "still returned"}],
            "evidence": [{"episode": "e-0123456789", "seq": 1, "text": "still returned"}]
        }),
        &mut out,
    );
    assert_eq!(out.ranked, [""]);
    assert_eq!(out.snippets, [""]);
    assert_eq!(
        out.diagnostics,
        ["unmapped reference at /memories/0", "unmapped episode message at /evidence/0"]
    );
    assert_eq!(strip_refs("- m-0123456789 (e-abcdef1234): café\nRULES"), "-  (): café\nRULES");
}
