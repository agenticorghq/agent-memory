//! Confirmed commitments use the engine clock and the same occurrence across Context and WatchList.
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::proto::{time::ms_timestamp, v1::*};
use agent_memory_core::{Caller, Engine, EngineConfig, Reply};
use agent_memory_store_memory::MemoryBackend;
use prost::Message;

const AGENT: &str = "agt_commitments";
const CREDENTIAL: &str = "dev_commitments";
const NOW: i64 = 1_772_355_600_000;

struct Fixture {
    engine: Engine,
    clock: Arc<VirtualClock>,
}

impl Fixture {
    fn new() -> Self {
        let clock = Arc::new(VirtualClock::new(NOW));
        let engine = Engine::open(
            EngineConfig {
                commit_threads: 2,
                ..Default::default()
            },
            Arc::new(MemoryBackend::new()),
            clock.clone(),
            Arc::new(SeqIds::new(41)),
        );
        let fixture = Self { engine, clock };
        let created = fixture.call_as(
            &Caller::admin("admin"),
            "AgentCreate",
            AgentCreateInput {
                agent_id: Some(AGENT.into()),
                display_name: "Scheduler".into(),
                ..Default::default()
            },
            RequestMeta::default(),
        );
        assert!(created.ok(), "{:?}", created.raw().error);
        fixture
    }

    fn call_as(&self, caller: &Caller, method: &str, input: impl Message, meta: RequestMeta) -> Reply {
        let mut bytes = Vec::new();
        prost::encoding::message::encode(1, &meta, &mut bytes);
        prost::encoding::message::encode(2, &input, &mut bytes);
        self.engine.handle(caller, method, &bytes)
    }

    fn call(&self, method: &str, input: impl Message) -> Reply {
        self.call_as(&Caller::agent(AGENT, CREDENTIAL), method, input, meta())
    }

    fn add(&self, input: WatchAddInput) -> Watchpoint {
        data::<WatchAddOutput>(&self.call("WatchAdd", input)).watchpoint.unwrap()
    }

    fn done(&self, input: WatchDoneInput) -> Watchpoint {
        data::<WatchDoneOutput>(&self.call("WatchDone", input)).watchpoint.unwrap()
    }

    fn context(&self, input: ContextInput) -> ContextOutput {
        data(&self.call("Context", input))
    }

    fn due(&self, after_ref: Option<String>, limit: u32) -> WatchListOutput {
        data(&self.call(
            "WatchList",
            WatchListInput {
                due_only: Some(true),
                after_ref,
                limit: Some(limit),
                ..Default::default()
            },
        ))
    }

    fn person(&self, identity: &str, name: &str, bind: bool) {
        let reply = self.call_as(
            &Caller::admin("admin"),
            "EntityLink",
            EntityLinkInput {
                identity: Some(identity.into()),
                name: Some(name.into()),
                kind: Some("person".into()),
                bind_credential: bind.then(|| CREDENTIAL.into()),
                ..Default::default()
            },
            meta(),
        );
        assert!(reply.ok(), "{:?}", reply.raw().error);
    }
}

fn meta() -> RequestMeta {
    RequestMeta {
        agent: AGENT.into(),
        ..Default::default()
    }
}

fn data<O: Message + Default>(reply: &Reply) -> O {
    assert!(reply.ok(), "{:?}", reply.raw().error);
    O::decode(reply.raw().data.unwrap_or_default().as_slice()).unwrap()
}

fn scheduled(text: &str, due_at: i64) -> WatchAddInput {
    WatchAddInput {
        text: text.into(),
        due_at: Some(ms_timestamp(due_at)),
        ..Default::default()
    }
}

fn action(watch: &Watchpoint, action: &str) -> WatchDoneInput {
    let require_key = matches!(action, "acknowledge" | "defer");
    WatchDoneInput {
        r#ref: watch.r#ref.clone(),
        action: Some(action.into()),
        delivery_key: require_key.then(|| watch.delivery_key.clone()).flatten(),
        ..Default::default()
    }
}

fn brief() -> ContextInput {
    ContextInput {
        brief: Some(true),
        ..Default::default()
    }
}

#[test]
fn deadline_acknowledgement_deferral_and_terminal_states() {
    let f = Fixture::new();
    let request = scheduled("Confirm the review", NOW + 100);
    let initial_meta = RequestMeta {
        idempotency_key: "review commitment".into(),
        ..meta()
    };
    let caller = Caller::agent(AGENT, CREDENTIAL);
    let first = data::<WatchAddOutput>(&f.call_as(&caller, "WatchAdd", request.clone(), initial_meta.clone()))
        .watchpoint
        .unwrap();
    assert_eq!(first.on_entity.as_deref(), Some("self"));
    assert_eq!(first.state.as_deref(), Some("scheduled"));
    assert_eq!(first.revision, Some(1));
    assert!(first.one_shot);
    assert!(first.delivery_key.is_some());

    let already = f.context(brief());
    assert_eq!(already.brief.as_ref().unwrap().next_due, first.due_at);
    assert!(f.due(None, 1).watchpoints.is_empty());
    assert_eq!(f.call("WatchDone", action(&first, "acknowledge")).code, Some(ErrorCode::Conflict));

    f.clock.advance(100).unwrap();
    let same_tag = f.context(ContextInput {
        if_etag: Some(already.pinned.unwrap().etag),
        ..brief()
    });
    assert!(same_tag.pinned.unwrap().unchanged);
    let delivered = same_tag
        .brief
        .unwrap()
        .entries
        .into_iter()
        .find(|e| e.r#ref == first.r#ref)
        .unwrap();
    assert_eq!(delivered.delivery_key, first.delivery_key);
    let listed = f.due(None, 1).watchpoints.pop().unwrap();
    assert_eq!(listed.state.as_deref(), Some("due"));
    assert_eq!(listed.delivery_key, delivered.delivery_key);
    let again = f.due(None, 1).watchpoints.pop().unwrap();
    assert_eq!(again, listed);
    let legacy = f.context(ContextInput {
        touched: Some(Touched {
            entities: vec!["self".into()],
            ..Default::default()
        }),
        ..Default::default()
    });
    assert!(legacy.reminders.is_none());

    let acknowledged = f.done(action(&first, "acknowledge"));
    assert_eq!(acknowledged.state.as_deref(), Some("acknowledged"));
    assert_eq!(acknowledged.delivery_key, first.delivery_key);
    assert_eq!(acknowledged.acknowledged_at, Some(ms_timestamp(NOW + 100)));
    assert!(acknowledged.done_at.is_none());
    f.clock.advance(1).unwrap();
    assert_eq!(f.done(action(&first, "acknowledge")), acknowledged);
    assert!(f.due(None, 1).watchpoints.is_empty());

    let defer = WatchDoneInput {
        defer_until: Some(ms_timestamp(NOW + 102)),
        ..action(&first, "defer")
    };
    let deferred = f.done(defer.clone());
    assert_eq!(deferred.r#ref, first.r#ref);
    assert_eq!(deferred.revision, Some(2));
    assert_eq!(deferred.state.as_deref(), Some("scheduled"));
    assert!(deferred.acknowledged_at.is_none());
    assert_ne!(deferred.delivery_key, first.delivery_key);
    assert_eq!(f.call("WatchDone", defer).code, Some(ErrorCode::Conflict));
    assert_eq!(f.call("WatchDone", action(&first, "acknowledge")).code, Some(ErrorCode::Conflict));
    assert_eq!(f.context(brief()).brief.unwrap().next_due, deferred.due_at);

    f.clock.advance(1).unwrap();
    assert_eq!(f.due(None, 1).watchpoints[0].delivery_key, deferred.delivery_key);
    let cancelled = f.done(action(&deferred, "cancel"));
    assert_eq!(cancelled.state.as_deref(), Some("cancelled"));
    assert!(cancelled.delivery_key.is_none());
    let replayed = data::<WatchAddOutput>(&f.call_as(&caller, "WatchAdd", request, initial_meta))
        .watchpoint
        .unwrap();
    assert_eq!(replayed, cancelled);
    assert_eq!(f.done(action(&deferred, "cancel")), cancelled);
    assert_eq!(
        f.call("WatchDone", action(&deferred, "acknowledge")).code,
        Some(ErrorCode::Conflict)
    );
    assert!(f.due(None, 1).watchpoints.is_empty());

    let second = f.add(scheduled("Close the issue", NOW + 200));
    let completed = f.done(WatchDoneInput {
        r#ref: second.r#ref,
        ..Default::default()
    });
    assert_eq!(completed.state.as_deref(), Some("completed"));
    assert!(completed.done_at.is_some());
    assert!(completed.delivery_key.is_none());
}

#[test]
fn due_and_touched_share_five_lines_and_acknowledgement_preserves_the_page_cursor() {
    let f = Fixture::new();
    let watches: Vec<_> = (0..6)
        .rev()
        .map(|n| f.add(scheduled(&format!("Commitment {n}"), NOW - n % 3)))
        .collect();
    let mut ordered: Vec<_> = watches.iter().collect();
    ordered.sort_by_key(|w| {
        let due = w.due_at.as_ref().unwrap();
        (due.seconds, due.nanos, w.r#ref.as_str())
    });
    let touches: Vec<_> = (0..3)
        .map(|n| {
            f.add(WatchAddInput {
                text: format!("Touch {n}"),
                on_tool: Some("deploy".into()),
                ..Default::default()
            })
        })
        .collect();
    let request = ContextInput {
        touched: Some(Touched {
            tools: vec!["deploy".into()],
            ..Default::default()
        }),
        ..brief()
    };
    let before = f.context(request.clone()).brief.unwrap();
    let refs = |result: &MemoryBrief| {
        result
            .entries
            .iter()
            .filter(|e| e.section == "reminder")
            .map(|e| e.r#ref.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(refs(&before), ordered.iter().take(5).map(|w| w.r#ref.clone()).collect::<Vec<_>>());
    assert_eq!((before.remaining_due, before.remaining_touched), (1, 3));

    let page = f.due(None, 2);
    assert!(page.next_ref.is_some());
    assert_eq!(
        page.watchpoints.iter().map(|w| &w.r#ref).collect::<Vec<_>>(),
        vec![&ordered[0].r#ref, &ordered[1].r#ref]
    );
    for w in &page.watchpoints {
        f.done(action(w, "acknowledge"));
    }
    let later = f.due(page.next_ref, 10);
    assert_eq!(
        later.watchpoints.iter().map(|w| &w.r#ref).collect::<Vec<_>>(),
        ordered[2..].iter().map(|w| &w.r#ref).collect::<Vec<_>>()
    );
    assert!(later.next_ref.is_none());
    let after = f.context(request).brief.unwrap();
    let mut expected = ordered[2..].iter().map(|w| w.r#ref.clone()).collect::<Vec<_>>();
    expected.push(touches[0].r#ref.clone());
    assert_eq!(refs(&after), expected);
    assert_eq!((after.remaining_due, after.remaining_touched), (0, 2));
}

#[test]
fn due_cursor_keeps_the_original_position_when_the_anchor_is_deferred() {
    let f = Fixture::new();
    let first = f.add(scheduled("First reminder", NOW - 3));
    let second = f.add(scheduled("Second reminder", NOW - 2));
    let third = f.add(scheduled("Third reminder", NOW - 1));
    let page = f.due(None, 1);
    assert_eq!(page.watchpoints, std::slice::from_ref(&first));
    let deferred = f.done(WatchDoneInput {
        defer_until: Some(ms_timestamp(NOW + 1)),
        ..action(&first, "defer")
    });
    f.clock.advance(1).unwrap();

    let next = f.due(page.next_ref, 2);
    assert_eq!(next.watchpoints, [second, third]);
    let final_page = f.due(next.next_ref, 2);
    assert_eq!(final_page.watchpoints.len(), 1);
    assert_eq!(final_page.watchpoints[0].r#ref, first.r#ref);
    assert_eq!(final_page.watchpoints[0].delivery_key, deferred.delivery_key);
    assert!(final_page.next_ref.is_none());
    for bad in ["w-0000000000", "d1:253402300800000:w-0000000000:1", "d1:0:w-0000000000:0"] {
        let reply = f.call(
            "WatchList",
            WatchListInput {
                due_only: Some(true),
                after_ref: Some(bad.into()),
                ..Default::default()
            },
        );
        assert_eq!(reply.code, Some(ErrorCode::InvalidInput));
    }
}

#[test]
fn automatic_commitments_respect_the_bound_person_and_forgetting_fences_all_operations() {
    let f = Fixture::new();
    let person = "people:reviewer";
    f.person(person, "Morgan Review", true);
    let private = WatchAddInput {
        on_entity: Some(person.into()),
        ..scheduled("Share the itinerary", NOW - 2)
    };
    let replay_meta = RequestMeta {
        idempotency_key: "private-watch".into(),
        ..meta()
    };
    let caller = Caller::agent(AGENT, CREDENTIAL);
    let private_watch = data::<WatchAddOutput>(&f.call_as(&caller, "WatchAdd", private.clone(), replay_meta.clone()))
        .watchpoint
        .unwrap();
    f.add(WatchAddInput {
        on_entity: Some(person.into()),
        ..scheduled("Send the notes", NOW + 1)
    });
    f.add(scheduled("Message Morgan Review", NOW - 1));
    let other_due = f.add(scheduled("Review the deployment", NOW));
    let public = f.add(scheduled("Check the build", NOW + 2));
    let early_page = f.due(None, 1);
    assert_eq!(early_page.watchpoints, std::slice::from_ref(&private_watch));
    assert!(early_page.next_ref.is_some());

    let unbound = f.context(brief()).brief.unwrap();
    assert!(!unbound.entries.iter().any(|e| e.r#ref == private_watch.r#ref));
    assert_eq!(unbound.next_due, public.due_at);
    let bound_request = ContextInput {
        bound_user: Some(person.into()),
        ..brief()
    };
    let bound = f.context(bound_request.clone()).brief.unwrap();
    assert_eq!(bound.user_status, "bound");
    assert!(bound.entries.iter().any(|e| e.r#ref == private_watch.r#ref));
    assert_eq!(bound.next_due, Some(ms_timestamp(NOW + 1)));

    let forgotten = f.call_as(
        &Caller::admin("admin"),
        "Forget",
        ForgetInput {
            target: Some(forget_input::Target::Person(ForgetPerson {
                person: person.into(),
                ..Default::default()
            })),
            ..Default::default()
        },
        meta(),
    );
    assert!(forgotten.ok(), "{:?}", forgotten.raw().error);
    assert_eq!(f.call_as(&caller, "WatchAdd", private, replay_meta).code, Some(ErrorCode::NotFound));
    assert_eq!(
        f.call("WatchDone", action(&private_watch, "acknowledge")).code,
        Some(ErrorCode::NotFound)
    );
    let due = f.due(early_page.next_ref, 1);
    assert_eq!(due.watchpoints, std::slice::from_ref(&other_due));
    assert!(due.next_ref.is_none());
    f.done(action(&other_due, "complete"));
    let rest: WatchListOutput = data(&f.call("WatchList", WatchListInput::default()));
    assert_eq!(rest.watchpoints, std::slice::from_ref(&public));
    let after = f.context(bound_request).brief.unwrap();
    assert!(!after.entries.iter().any(|e| e.section == "reminder"));
    assert_eq!(after.remaining_due, 0);
    assert_eq!(after.next_due, public.due_at);
}

#[test]
fn verified_surviving_person_inherits_merged_commitments_and_erasure_fences_the_group() {
    let f = Fixture::new();
    let duplicate = "people:duplicate-reviewer";
    f.person(duplicate, "Duplicate Reviewer", true);
    let due = f.add(WatchAddInput {
        on_entity: Some(duplicate.into()),
        ..scheduled("Review access", NOW)
    });
    let future = f.add(WatchAddInput {
        on_entity: Some(duplicate.into()),
        ..scheduled("Send a follow-up", NOW + 1)
    });
    let admin = |op, input: EntityLinkInput| f.call_as(&Caller::admin("admin"), op, input, meta());
    assert!(f
        .call(
            "Remember",
            RememberInput {
                text: "Canonical_Reviewer owns the invoice queue".into(),
                triple: Some(Triple {
                    subject: "Canonical_Reviewer".into(),
                    predicate: "OWNS".into(),
                    object: "Invoice_Queue".into(),
                }),
                ..Default::default()
            },
        )
        .ok());
    agent_memory_core::pipeline::run_pending(&f.engine, &AGENT.to_string(), true).unwrap();
    let canonical = data::<EntityLinkOutput>(&admin(
        "EntityLink",
        EntityLinkInput {
            entity: Some("Canonical_Reviewer".into()),
            kind: Some("person".into()),
            ..Default::default()
        },
    ))
    .node
    .unwrap();
    let merged = f.call_as(
        &Caller::admin("admin"),
        "EntityMerge",
        EntityMergeInput {
            from: duplicate.into(),
            into: canonical.r#ref.clone(),
            reason: "same reviewer".into(),
        },
        meta(),
    );
    assert!(merged.ok(), "{:?}", merged.raw().error);
    let request = ContextInput {
        bound_user: Some(canonical.r#ref.clone()),
        ..brief()
    };
    for brief in [f.context(brief()).brief.unwrap(), f.context(request.clone()).brief.unwrap()] {
        assert!(!brief.entries.iter().any(|e| e.section == "reminder"));
        assert_eq!(brief.remaining_due, 0);
        assert!(brief.next_due.is_none());
    }
    assert!(admin(
        "EntityLink",
        EntityLinkInput {
            entity: Some(canonical.r#ref.clone()),
            bind_credential: Some(CREDENTIAL.into()),
            ..Default::default()
        }
    )
    .ok());
    let bound = f.context(request.clone()).brief.unwrap();
    assert_eq!(bound.user_status, "bound");
    let reminder = bound.entries.iter().find(|e| e.r#ref == due.r#ref).unwrap();
    assert_eq!(reminder.delivery_key, due.delivery_key);
    assert_eq!(bound.next_due, future.due_at);

    let forgotten = f.call_as(
        &Caller::admin("admin"),
        "Forget",
        ForgetInput {
            target: Some(forget_input::Target::Person(ForgetPerson {
                person: canonical.r#ref,
                ..Default::default()
            })),
            ..Default::default()
        },
        meta(),
    );
    assert!(forgotten.ok(), "{:?}", forgotten.raw().error);
    let list: WatchListOutput = data(&f.call("WatchList", WatchListInput::default()));
    assert!(list.watchpoints.is_empty());
    assert_eq!(f.call("WatchDone", action(&due, "acknowledge")).code, Some(ErrorCode::NotFound));
    agent_memory_core::pipeline::run_pending(&f.engine, &AGENT.to_string(), true).unwrap();
    let after_cleanup: WatchListOutput = data(&f.call("WatchList", WatchListInput::default()));
    assert!(after_cleanup.watchpoints.is_empty());
    assert_eq!(f.call("WatchDone", action(&due, "acknowledge")).code, Some(ErrorCode::NotFound));
    let after = f.context(request).brief.unwrap();
    assert!(!after.entries.iter().any(|e| e.section == "reminder"));
    assert!(after.next_due.is_none());
}

#[test]
fn untrusted_and_malformed_confirmation_writes_are_refused() {
    let f = Fixture::new();
    let invalid = [
        WatchAddInput {
            on_tool: Some("deploy".into()),
            ..scheduled("Check the build", NOW)
        },
        WatchAddInput {
            one_shot: Some(false),
            ..scheduled("Check the build", NOW)
        },
        WatchAddInput {
            due_at: Some(prost_types::Timestamp {
                seconds: i64::MAX,
                nanos: 0,
            }),
            ..scheduled("Check the build", NOW)
        },
    ];
    for input in invalid {
        assert_eq!(f.call("WatchAdd", input).code, Some(ErrorCode::InvalidInput));
    }
    let untrusted = f.call_as(
        &Caller::admin("admin"),
        "WatchAdd",
        scheduled("Check the build", NOW),
        RequestMeta {
            content_trust: Some(Trust::External as i32),
            ..meta()
        },
    );
    assert_eq!(untrusted.code, Some(ErrorCode::Forbidden));
    let confirmed = f.call_as(&Caller::admin("admin"), "WatchAdd", scheduled("Check the build", NOW), meta());
    let confirmed = data::<WatchAddOutput>(&confirmed).watchpoint.unwrap();
    assert_eq!(f.call("WatchDone", action(&confirmed, "cancel")).code, Some(ErrorCode::Forbidden));
    assert_eq!(f.due(None, 1).watchpoints, [confirmed]);
}
