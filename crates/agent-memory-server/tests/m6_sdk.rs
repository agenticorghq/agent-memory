//! The typed host lifecycle over AMP against a running daemon.
#![forbid(unsafe_code)]

mod support;

use std::time::Duration;

use agent_memory_cli::sdk::{v1, CallError, Client, ClientOptions, Error, Refusal, Response};
use agent_memory_cli::{identity, Env};
use agent_memory_proto::time::ms_timestamp;
use support::{Opts, World};

fn open(env: Env, agent: Option<&str>, id: &str, options: ClientOptions) -> Client {
    Client::open(
        env,
        agent,
        v1::Session {
            id: id.into(),
            ..Default::default()
        },
        options,
    )
    .unwrap()
}

fn client(w: &World, id: &str) -> Client {
    open(w.env.clone(), Some("demo"), id, ClientOptions::default())
}

fn assert_refusal<T>(result: Result<Response<T>, Error>, code: v1::ErrorCode) -> Box<Refusal> {
    let Error::Refused(refused) = result.unwrap_err() else {
        panic!("expected a structured refusal containing {code:?}");
    };
    assert_eq!(refused.error.code, code as i32);
    refused
}

fn assertion(room: &str) -> v1::RememberInput {
    v1::RememberInput {
        text: format!("The orchid ledger is kept in {room}."),
        triple: Some(v1::Triple {
            subject: "Orchid Ledger".into(),
            predicate: "LOCATED_IN".into(),
            object: room.into(),
        }),
        ..Default::default()
    }
}

fn episode() -> v1::CaptureInput {
    v1::CaptureInput {
        events: vec![
            v1::CaptureEvent {
                event: Some(v1::capture_event::Event::Episode(v1::EpisodeEvent {
                    messages: vec![
                        v1::CapturedMessage {
                            role: "user".into(),
                            author: Some(v1::Author {
                                name: "Demo operator".into(),
                                kind: "person".into(),
                                identity: None,
                            }),
                            text: "Please check the orchid ledger location.".into(),
                            ..Default::default()
                        },
                        v1::CapturedMessage {
                            role: "assistant".into(),
                            text: "I will verify the cabinet label.".into(),
                            ..Default::default()
                        },
                    ],
                })),
                at: None,
            },
            v1::CaptureEvent {
                event: Some(v1::capture_event::Event::Observation(v1::ObservationEvent {
                    text: "Opened the stockroom inventory.".into(),
                    ..Default::default()
                })),
                at: None,
            },
        ],
        hook: None,
    }
}

fn stage_note(w: &World, session: &str, text: &str) {
    let note = w.cli(&["--session", session, "note", "set", text, "--scope", "session", "--section", "turn"]);
    assert_eq!(note.code, 0, "{}", note.all());
}

#[test]
fn sdk_context_reuses_pinned_rules_and_delivers_fresh_scoped_fields() {
    let w = World::start(Opts {
        virtual_clock: true,
        ..Opts::default()
    });
    w.init_agent("demo");
    let rule = w.cli(&[
        "--agent",
        "demo",
        "rule",
        "add",
        "--input-json",
        r#"{"rule":{"text":"Verify labels before moving inventory.","target":"Inventory","polarity":"require","scope":"always"}}"#,
    ]);
    assert_eq!(rule.code, 0, "{}", rule.all());

    let a = client(&w, "sdk-helper-a");
    let b = open(w.tls_env(&w.repo), Some("demo"), "sdk-helper-b", ClientOptions::default());
    let input = v1::ContextInput {
        brief: Some(true),
        max_tokens: Some(768),
        ..Default::default()
    };
    let first = a.context(input.clone()).unwrap();
    let pinned = first.data.pinned.unwrap();
    assert!(!pinned.unchanged);
    assert!(pinned.text.unwrap().contains("Verify labels before moving inventory"));
    assert_eq!(pinned.rules.len(), 1);
    assert_eq!(first.server.server_id, w.server_id);
    assert!(first.data.brief.unwrap().entries.iter().all(|e| e.delivery_key.is_none()));

    stage_note(&w, "sdk-helper-a", "First helper checks the cabinet label.");
    stage_note(&w, "sdk-helper-b", "Second helper checks the stockroom register.");
    let watch = a
        .watch_add(
            v1::WatchAddInput {
                text: "Recheck the orchid ledger labels.".into(),
                due_at: Some(ms_timestamp(w.clock.now_ms())),
                ..Default::default()
            },
            "sdk-watch",
        )
        .unwrap()
        .data
        .watchpoint
        .unwrap();

    let second = a
        .context(v1::ContextInput {
            if_etag: Some(pinned.etag.clone()),
            ..input.clone()
        })
        .unwrap();
    let second_pinned = second.data.pinned.unwrap();
    assert!(second_pinned.unchanged);
    assert_eq!(second_pinned.etag, pinned.etag);
    assert!(second_pinned.text.is_none() && second_pinned.rules.is_empty());
    let brief = second.data.brief.unwrap();
    assert!(brief.dynamic_text.contains("First helper"));
    assert!(!brief.dynamic_text.contains("Second helper"));
    let occurrence = brief.entries.iter().find(|e| e.r#ref == watch.r#ref).unwrap();
    let delivery_key = occurrence.delivery_key.clone().unwrap();

    let other = b.context(input).unwrap();
    assert_eq!(other.server.agent_id, first.server.agent_id);
    assert!(!other.data.pinned.unwrap().unchanged);
    let brief = other.data.brief.unwrap();
    assert!(brief.dynamic_text.contains("Second helper"));
    assert!(!brief.dynamic_text.contains("First helper"));

    let due = v1::WatchListInput {
        due_only: Some(true),
        ..Default::default()
    };
    assert_eq!(
        a.watch_list(due.clone()).unwrap().data.watchpoints[0].delivery_key.as_deref(),
        Some(delivery_key.as_str())
    );
    let acked = a
        .watch_done(
            v1::WatchDoneInput {
                r#ref: watch.r#ref,
                action: Some("acknowledge".into()),
                delivery_key: Some(delivery_key),
                ..Default::default()
            },
            "sdk-watch-ack",
        )
        .unwrap()
        .data
        .watchpoint
        .unwrap();
    assert_eq!(acked.state.as_deref(), Some("acknowledged"));
    assert!(acked.done_at.is_none());
    assert!(a.watch_list(due).unwrap().data.watchpoints.is_empty());
}

#[test]
fn sdk_captures_ordered_events_and_replays_identical_writes_after_restart() {
    let mut w = World::start(Opts {
        backend: agent_memory_server::BackendChoice::Sqlite,
        virtual_clock: true,
        tls: false,
        ..Opts::default()
    });
    w.init_agent("demo");
    let sdk = client(&w, "sdk-journal");
    let first = sdk.remember(assertion("Cairo"), "sdk-original").unwrap();
    let original = first.data.written[0].r#ref.clone();
    let first_capture = sdk.capture(episode(), "sdk-capture").unwrap();
    assert!(first_capture.data.need_file.is_none());
    let accepted = &first_capture.data.accepted;
    assert_eq!(accepted.len(), 2);
    assert_eq!(accepted[0].event, 0);
    assert!(accepted[0].episode.is_some());
    assert_eq!(accepted[1].event, 1);
    assert!(accepted[1].r#ref.is_some());

    w.stop();
    assert!(matches!(
        sdk.remember(assertion("Cairo"), "sdk-original"),
        Err(Error::Transport(CallError::Offline(_)))
    ));
    assert!(matches!(
        sdk.remember(assertion("Cairo"), " "),
        Err(Error::InvalidInput {
            field: "meta.idempotency_key",
            ..
        })
    ));
    assert!(!w.env.state_dir.join("spool/new").exists());
    w.restart();
    let replayed = sdk.remember(assertion("Cairo"), "sdk-original").unwrap();
    assert_eq!(replayed.data, first.data);
    let replayed = sdk.capture(episode(), "sdk-capture").unwrap();
    assert_eq!(replayed.data, first_capture.data);
    let conflict = assert_refusal(sdk.remember(assertion("Tunis"), "sdk-original"), v1::ErrorCode::Conflict);
    assert_eq!(conflict.error.field.as_deref(), Some("meta.idempotency_key"));

    let query = v1::RecallInput {
        query: Some("Where is the Orchid Ledger kept?".into()),
        about: vec!["Orchid Ledger".into()],
        ..Default::default()
    };
    let before = sdk.recall(query.clone()).unwrap();
    let revision = before.data.knowledge_revision.expect("knowledge revision");
    assert!(before.data.memories.iter().any(|m| m.r#ref == original));

    w.virtual_clock.as_ref().unwrap().advance(1_000).unwrap();
    let correction = sdk
        .remember(
            v1::RememberInput {
                replaces: Some(original.clone()),
                ..assertion("Tunis")
            },
            "sdk-replacement",
        )
        .unwrap();
    assert!(correction.data.superseded.contains(&original));
    let historical = sdk
        .recall(v1::RecallInput {
            known_at_revision: Some(revision),
            ..query
        })
        .unwrap();
    assert_eq!(historical.data.knowledge_revision, Some(revision));
    assert!(historical.data.memories.iter().any(|m| m.r#ref == original));
    assert!(!historical.data.memories.iter().any(|m| m.r#ref == correction.data.written[0].r#ref));
    // No verifier is installed here, so nobody checked whether they answer.
    assert_eq!(historical.data.answer_status, None);
    assert_ne!(historical.meta.revision, 0);
}

#[test]
fn sdk_host_tokens_keep_agent_and_user_binding_and_expiry() {
    let w = World::start(Opts {
        virtual_clock: true,
        tls: false,
        ..Opts::default()
    });
    w.init_agent("demo");
    let identity = identity::find_all(&w.repo).remove(0).1.unwrap();
    let issued = w
        .running()
        .gateway
        .auth
        .issue_to_agent(&identity.agent_id, 10, "sdk-host", "sdk-fixture")
        .unwrap();
    let mut env = w.env.clone();
    env.set("AGENT_MEMORY_TOKEN", &issued.token);
    env.set("AGENT_MEMORY_SERVER_ID", &w.server_id);
    let sdk = open(env.clone(), None, "sdk-token", ClientOptions::default());
    assert!(!format!("{sdk:?}").contains(&issued.token));

    let link = w.cli(&[
        "--agent",
        "demo",
        "entity",
        "link",
        "--input-json",
        &format!(
            r#"{{"name":"Demo Person","identity":"demo:person","kind":"person","bind_credential":"{}"}}"#,
            issued.credential_id
        ),
    ]);
    assert_eq!(link.code, 0, "{}", link.all());
    let request = v1::ContextInput {
        brief: Some(true),
        bound_user: Some("demo:person".into()),
        ..Default::default()
    };
    let allowed = sdk.context(request.clone()).unwrap();
    assert_eq!(allowed.server.agent_id.as_deref(), Some(identity.agent_id.as_str()));
    assert_eq!(allowed.data.brief.unwrap().user_status, "bound");
    let unbound = client(&w, "sdk-unbound").context(request).unwrap();
    assert_eq!(unbound.data.brief.unwrap().user_status, "unavailable");

    let other = open(env, Some("agt_other"), "sdk-token", ClientOptions::default());
    assert_refusal(
        other.recall(v1::RecallInput {
            query: Some("ledger".into()),
            ..Default::default()
        }),
        v1::ErrorCode::NotFound,
    );
    w.virtual_clock.as_ref().unwrap().advance(11_000).unwrap();
    let err = sdk.context(v1::ContextInput::default()).unwrap_err();
    assert!(!format!("{err:?}").contains(&issued.token));
    let Error::Refused(refused) = err else {
        panic!("expected credential expiry refusal")
    };
    assert_eq!(refused.error.code, v1::ErrorCode::Unauthenticated as i32);
}

#[test]
fn sdk_deadline_is_sent_to_the_daemon() {
    let w = World::start(Opts {
        delay: Some(Duration::from_millis(150)),
        tls: false,
        ..Opts::default()
    });
    w.init_agent("demo");
    let sdk = open(
        w.env.clone(),
        Some("demo"),
        "sdk-deadline",
        ClientOptions {
            deadline_ms: 20,
            ..Default::default()
        },
    );
    let refused = assert_refusal(sdk.context(v1::ContextInput::default()), v1::ErrorCode::DeadlineExceeded);
    assert!(refused.meta.is_some());
}
