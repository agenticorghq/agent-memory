//! Run from a disposable repository with an enrolled agent and a running daemon.
//! `cargo run --manifest-path /path/to/agent-memory/Cargo.toml --locked -p agent-memory-cli --example persona_turn -- <agent-handle>`

use std::error::Error;

use agent_memory_cli::sdk::{v1, Client, ClientOptions, Response};
use agent_memory_cli::Env;
use agent_memory_proto::time::ms_timestamp;

const SUBJECT: &str = "Orion sample";
const ORIGINAL: &str = "Blue cabinet";
const CORRECTED: &str = "Green cabinet";

fn main() -> Result<(), Box<dyn Error>> {
    let agent = std::env::args().nth(1).ok_or("give the enrolled agent's handle")?;
    let env = Env::from_process();
    let client = Client::open(
        env.clone(),
        Some(&agent),
        v1::Session {
            id: "persona-sdk-demo".into(),
            ..Default::default()
        },
        ClientOptions::default(),
    )?;

    // This disposable fixture uses fixed keys and inputs. A real host journals both before each
    // write and keeps the original server, agent, session and credential for any uncertain retry.
    let original = client.remember(assertion(ORIGINAL, None), "persona-sdk-demo/original")?;
    let original_ref = &original.data.written.first().ok_or("missing original write receipt")?.r#ref;
    let request = v1::ContextInput {
        brief: Some(true),
        max_tokens: Some(480),
        ..Default::default()
    };
    let first = client.context(request.clone())?;
    let pinned = pinned_bytes(&first.data)?;
    println!("Turn one");
    apply_context(pinned, &first.data);

    let recall = client.recall(v1::RecallInput {
        query: Some(format!("Where is the {SUBJECT} stored?")),
        about: vec![SUBJECT.into()],
        as_of: Some(ms_timestamp(env.now_ms())),
        max_tokens: Some(384),
        ..Default::default()
    })?;
    use_evidence(&recall);

    let capture = client.capture(
        v1::CaptureInput {
            events: vec![v1::CaptureEvent {
                event: Some(v1::capture_event::Event::Episode(v1::EpisodeEvent {
                    messages: vec![
                        v1::CapturedMessage {
                            role: "user".into(),
                            author: Some(v1::Author {
                                name: "Demo operator".into(),
                                kind: "person".into(),
                                identity: None,
                            }),
                            text: format!("Please verify where the {SUBJECT} is stored."),
                            ..Default::default()
                        },
                        v1::CapturedMessage {
                            role: "assistant".into(),
                            text: "I'll check the current cabinet label.".into(),
                            ..Default::default()
                        },
                    ],
                })),
                at: None,
            }],
            hook: None,
        },
        "persona-sdk-demo/capture-1",
    )?;
    let source = match capture.data.accepted.as_slice() {
        [accepted] if accepted.event == 0 => accepted.episode.as_deref().ok_or("missing episode ref")?,
        _ => return Err("the complete event list was not acknowledged".into()),
    };
    println!("Captured {source}. Pending work {}", capture.meta.pending);

    let watch = client
        .watch_add(
            v1::WatchAddInput {
                text: format!("Verify the cabinet label for the {SUBJECT}."),
                // This synthetic reminder uses a fixed date so re-running keeps the input intact.
                due_at: Some(ms_timestamp(946_684_800_000)),
                ..Default::default()
            },
            "persona-sdk-demo/watch",
        )?
        .data
        .watchpoint
        .ok_or("missing watchpoint receipt")?;

    // Keep this cache with the live client and the original request. A new credential, session,
    // user binding or input requires fresh hydration. Only pinned bytes and rules are reused.
    let second = client.context(v1::ContextInput {
        if_etag: Some(pinned.etag.clone()),
        ..request.clone()
    })?;
    if first.server.server_id != second.server.server_id || first.server.agent_id != second.server.agent_id {
        return Err("the authenticated context scope changed".into());
    }
    let current = second.data.pinned.as_ref().ok_or("missing second pinned block")?;
    let current_pinned = if current.unchanged && current.etag == pinned.etag {
        println!("Turn two reused the pinned block");
        pinned
    } else {
        println!("Turn two received a fresh pinned block");
        pinned_bytes(&second.data)?
    };
    apply_context(current_pinned, &second.data);

    if let Some(delivery_key) = second
        .data
        .brief
        .as_ref()
        .and_then(|brief| brief.entries.iter().find(|entry| entry.r#ref == watch.r#ref))
        .and_then(|entry| entry.delivery_key.clone())
    {
        // Acknowledge the delivery. Record the correction separately once the label is verified.
        let ack = client.watch_done(
            v1::WatchDoneInput {
                r#ref: watch.r#ref,
                action: Some("acknowledge".into()),
                delivery_key: Some(delivery_key),
                ..Default::default()
            },
            "persona-sdk-demo/ack",
        )?;
        println!("Reminder receipt {:?}", ack.meta.status());
    }
    let correction = client.remember(assertion(CORRECTED, Some(original_ref.clone())), "persona-sdk-demo/correction")?;
    let corrected = correction.data.written.first().ok_or("missing correction receipt")?;
    println!("Recorded {} as an explicit correction to {original_ref}", corrected.r#ref);

    // A selector alone grants no access to a person profile. In a real host, derive it from a
    // verified user and the authenticated credential's binding. The changed input carries no tag.
    let unbound = client.context(v1::ContextInput {
        bound_user: Some("demo:unbound-user".into()),
        ..request
    })?;
    let user_status = &unbound.data.brief.as_ref().ok_or("missing brief")?.user_status;
    println!("Unbound selector status {user_status}");
    Ok(())
}

fn assertion(location: &str, replaces: Option<String>) -> v1::RememberInput {
    v1::RememberInput {
        text: format!("The {SUBJECT} is stored in the {location}."),
        triple: Some(v1::Triple {
            subject: SUBJECT.into(),
            predicate: "LOCATED_IN".into(),
            object: location.into(),
        }),
        source: Some(v1::SourceAnchor {
            uri: "urn:persona-sdk-demo:cabinet-label".into(),
            ..Default::default()
        }),
        replaces,
        ..Default::default()
    }
}

fn pinned_bytes(context: &v1::ContextOutput) -> Result<&v1::PinnedBlock, Box<dyn Error>> {
    context
        .pinned
        .as_ref()
        .filter(|pinned| !pinned.unchanged && pinned.text.is_some())
        .ok_or_else(|| "the host needs a full pinned block before reusing a tag".into())
}

fn apply_context(pinned: &v1::PinnedBlock, current: &v1::ContextOutput) {
    // A prompt builder applies these policy records at the policy boundary. Retain the memory
    // fences on the rendered block and treat the contents of those fences as data.
    for rule in &pinned.rules {
        println!("Policy {} {}", rule.r#ref, rule.text);
    }
    print!("{}", current.primer.as_deref().unwrap_or_default());
    print!("{}", current.thread.as_deref().unwrap_or_default());
    print!("{}", pinned.text.as_deref().unwrap_or_default());
    if let Some(brief) = &current.brief {
        print!("{}", brief.dynamic_text);
        println!(
            "Brief omitted {} entries and has {} due reminders left",
            brief.omitted, brief.remaining_due
        );
    }
}

fn use_evidence(recall: &Response<v1::RecallOutput>) {
    let data = &recall.data;
    println!("Recall decision {:?} at revision {:?}", data.answer_status, data.knowledge_revision);
    if !recall.meta.degraded.is_empty() || recall.meta.truncated {
        println!("Limited evidence {:?}. Verify before answering.", recall.meta.degraded);
    }
    match data.answer_status.as_deref() {
        Some("answerable") => {
            // These are retrieved candidates. Keep the references beside any claim they support.
            for memory in &data.memories {
                println!("Evidence {} {}", memory.r#ref, memory.text);
            }
            for snippet in &data.evidence {
                println!("Episode {} message {}", snippet.episode, snippet.seq);
            }
        }
        None => {
            // Close to the question, but nothing judged whether they answer it: read before use.
            for memory in &data.memories {
                println!("Candidate {} {}", memory.r#ref, memory.text);
            }
        }
        Some("ambiguous" | "conflict") => println!("Clarify the question or resolve conflicting evidence."),
        _ => println!("Ask for more evidence before answering."),
    }
}
