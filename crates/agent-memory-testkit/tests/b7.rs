//! P1b B7 through the engine on both backends: forgetting a person (FP-1 to FP-10 of ingestion
//! §14.1, I-17). The person's names are scanned for in every stored text, in the store's files and
//! the registry's, and everything learned from them is still there under the placeholder.
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::proto::v1::forget_input::Target;
use agent_memory_core::proto::v1::*;
use agent_memory_core::storage::{Backend, TextKind};
use agent_memory_core::text::fold;
use agent_memory_core::{Caller, Engine, EngineConfig, Reply};
use agent_memory_testkit::BackendKind;
use prost::Message;

#[path = "b7/automatic.rs"]
mod automatic;

const A: &str = "agt_f";
const T0: i64 = 1_772_355_600_000;
const NAMES: [&str; 3] = ["ana ruiz", "anaruiz", "ana r"];

fn request<I: Message>(meta: RequestMeta, input: I) -> Vec<u8> {
    let mut b = Vec::new();
    prost::encoding::message::encode(1, &meta, &mut b);
    prost::encoding::message::encode(2, &input, &mut b);
    b
}

fn data<O: Message + Default>(r: &Reply) -> O {
    assert!(r.ok(), "{:?}", r.raw().error);
    O::decode(r.raw().data.unwrap_or_default().as_slice()).unwrap()
}

fn code(r: &Reply) -> i32 {
    r.raw().error.expect("an error").code
}

struct Fx {
    engine: Engine,
    backend: Arc<dyn Backend>,
    inst: agent_memory_testkit::backends::Instance,
    clock: Arc<VirtualClock>,
}

fn open(inst: &agent_memory_testkit::backends::Instance, clock: Arc<VirtualClock>) -> Engine {
    Engine::open(
        EngineConfig {
            backup_dir: inst.dir.as_ref().map(|d| d.path.join("backups")),
            ..Default::default()
        },
        inst.backend.clone(),
        clock,
        Arc::new(SeqIds::new(77)),
    )
}

fn fx(kind: BackendKind, agents: &[&str]) -> Fx {
    let inst = kind.make().unwrap();
    let clock = Arc::new(VirtualClock::new(T0));
    let f = Fx {
        engine: open(&inst, clock.clone()),
        backend: inst.backend.clone(),
        inst,
        clock,
    };
    for a in agents {
        let r = f.admin(
            "AgentCreate",
            "",
            AgentCreateInput {
                agent_id: Some((*a).into()),
                display_name: (*a).into(),
                ..Default::default()
            },
        );
        assert!(r.ok(), "{:?}", r.raw().error);
    }
    f
}

impl Fx {
    fn call<I: Message>(&self, c: &Caller, method: &str, meta: RequestMeta, input: I) -> Reply {
        self.engine.handle(c, method, &request(meta, input))
    }

    fn admin<I: Message>(&self, method: &str, agent: &str, input: I) -> Reply {
        let meta = RequestMeta {
            agent: agent.into(),
            ..Default::default()
        };
        self.call(&Caller::admin("adm"), method, meta, input)
    }

    fn agent<I: Message>(&self, agent: &str, method: &str, input: I) -> Reply {
        let meta = RequestMeta {
            agent: agent.into(),
            ..Default::default()
        };
        self.call(&Caller::agent(agent, format!("dev_{agent}")), method, meta, input)
    }

    fn settle(&self, agent: &str) {
        agent_memory_core::pipeline::run_pending(&self.engine, &agent.to_string(), true).unwrap();
    }

    fn remember(
        &self,
        agent: &str,
        text: &str,
        kind: MemoryKind,
        about: &[&str],
        detail: Option<&str>,
        triple: Option<(&str, &str, &str)>,
    ) {
        let r = self.agent(
            agent,
            "Remember",
            RememberInput {
                text: text.into(),
                kind: Some(kind as i32),
                about: about.iter().map(|s| s.to_string()).collect(),
                detail: detail.map(str::to_string),
                triple: triple.map(|(s, p, o)| Triple {
                    subject: s.into(),
                    predicate: p.into(),
                    object: o.into(),
                }),
                ..Default::default()
            },
        );
        assert!(r.ok(), "{:?}", r.raw().error);
    }

    /// Ana is linked in the agent's store and in the notes, memories, details, a relationship
    /// core memory, a watchpoint and a captured episode of that store.
    fn populate(&self, agent: &str) {
        let r = self.admin(
            "EntityLink",
            agent,
            EntityLinkInput {
                identity: Some("github:anaruiz".into()),
                name: Some("Ana Ruiz".into()),
                kind: Some("person".into()),
                aliases: vec!["Ana R".into()],
                ..Default::default()
            },
        );
        assert!(r.ok(), "{:?}", r.raw().error);
        let id = "github:anaruiz";
        self.remember(
            agent,
            "Ana Ruiz prefers small pull requests.",
            MemoryKind::Preference,
            &[id],
            None,
            None,
        );
        self.remember(
            agent,
            "Reviewed the plan with Ana Ruiz on Monday.",
            MemoryKind::Event,
            &[id],
            Some("Notes of the review: ANA RUIZ asked for a smaller first step; anaruiz will re-check."),
            None,
        );
        self.remember(
            agent,
            "Ana Ruiz leads Billing_Service.",
            MemoryKind::Fact,
            &[],
            None,
            Some(("Ana Ruiz", "LEADS", "Billing_Service")),
        );
        self.remember(
            agent,
            "Billing writes invoices as PDFs.",
            MemoryKind::Fact,
            &["Billing_Service"],
            None,
            None,
        );
        let r = self.admin(
            "IdentityEdit",
            agent,
            IdentityEditInput {
                facet: Facet::Relationship as i32,
                counterpart: Some(id.into()),
                text: Some("Ana Ruiz (lead): prefers small PRs; trusts test evidence.".into()),
                reason: "how to work with Ana R".into(),
                ..Default::default()
            },
        );
        assert!(r.ok(), "{:?}", r.raw().error);
        let r = self.agent(
            agent,
            "NoteAppend",
            NoteAppendInput {
                scope: Some(NoteScope::Agent as i32),
                section: "people".into(),
                text: "Ana Ruiz owns the billing review.".into(),
            },
        );
        assert!(r.ok(), "{:?}", r.raw().error);
        assert!(self.agent(agent, "NoteCommit", NoteCommitInput::default()).ok());
        let r = self.agent(
            agent,
            "WatchAdd",
            WatchAddInput {
                text: "Ping Ana Ruiz before the deploy.".into(),
                on_entity: Some(id.into()),
                ..Default::default()
            },
        );
        assert!(r.ok(), "{:?}", r.raw().error);
        let r = self.admin(
            "Capture",
            agent,
            CaptureInput {
                events: vec![CaptureEvent {
                    at: None,
                    event: Some(capture_event::Event::Episode(EpisodeEvent {
                        messages: vec![CapturedMessage {
                            role: "user".into(),
                            text: "anaruiz here: please keep the PRs small.".into(),
                            ..Default::default()
                        }],
                    })),
                }],
                ..Default::default()
            },
        );
        assert!(r.ok(), "{:?}", r.raw().error);
        self.settle(agent);
    }

    fn forget(&self, agent: &str, person: &str) -> Reply {
        self.admin(
            "Forget",
            agent,
            ForgetInput {
                target: Some(Target::Person(ForgetPerson {
                    person: person.into(),
                    ..Default::default()
                })),
                reason: "asked by Ana Ruiz".into(),
                ..Default::default()
            },
        )
    }

    fn total(&self, agent: &str) -> u64 {
        let o: ListOutput = data(&self.agent(agent, "List", ListInput::default()));
        o.total.max(o.memories.len() as u64)
    }

    fn residue(&self, agent: &str) -> Vec<String> {
        let store = self.engine.store(agent).unwrap().unwrap();
        let r = store.read().unwrap();
        let forms: Vec<String> = NAMES.iter().map(|n| fold(n)).collect();
        let mut found = Vec::new();
        for kind in TextKind::ALL {
            for row in r.texts_containing(&forms, kind, 0, 1000).unwrap() {
                found.push(format!("{kind:?} {}", row.rid));
            }
        }
        found
    }

    fn files_with_names(&self) -> Vec<String> {
        fn walk(p: &std::path::Path, out: &mut Vec<String>) {
            for e in std::fs::read_dir(p).into_iter().flatten().flatten() {
                let path = e.path();
                if path.is_dir() {
                    walk(&path, out);
                } else if let Ok(bytes) = std::fs::read(&path) {
                    let low = bytes.to_ascii_lowercase();
                    for n in NAMES {
                        if low.windows(n.len()).any(|w| w == n.as_bytes()) {
                            out.push(format!("{} holds {n:?}", path.display()));
                        }
                    }
                }
            }
        }
        let mut out = Vec::new();
        if let Some(d) = &self.inst.dir {
            walk(&d.path, &mut out);
        }
        out
    }
}

fn both(f: fn(BackendKind)) {
    f(BackendKind::Memory);
    f(BackendKind::Sqlite);
}

fn people(r: &Reply) -> Vec<PersonForgotten> {
    data::<ForgetOutput>(r).people
}

#[test]
fn a_person_is_pseudonymised_and_everything_learned_stays() {
    both(|k| {
        let f = fx(k, &[A]);
        f.populate(A);
        // A backup made before the job goes with it (storage rule 8).
        let backups = u32::from(f.inst.dir.is_some());
        if backups == 1 {
            let r = f.admin(
                "Maintain",
                "",
                MaintainInput {
                    job: "backup".into(),
                    agent_id: Some(A.into()),
                    ..Default::default()
                },
            );
            assert!(r.ok(), "{:?}", r.raw().error);
        }
        let (memories, cores) = (
            f.total(A),
            data::<IdentityShowOutput>(&f.agent(A, "IdentityShow", IdentityShowInput::default()))
                .core
                .len(),
        );
        assert!(!f.residue(A).is_empty(), "the names are there to begin with");
        // FP-9: a dry run counts and changes nothing.
        let meta = RequestMeta {
            agent: A.into(),
            dry_run: true,
            ..Default::default()
        };
        let revision = || f.engine.store(A).unwrap().unwrap().read().unwrap().knowledge_revision().unwrap();
        let initial_revision = revision();
        let dry = f.call(
            &Caller::admin("adm"),
            "Forget",
            meta,
            ForgetInput {
                target: Some(Target::Person(ForgetPerson {
                    person: "github:anaruiz".into(),
                    ..Default::default()
                })),
                ..Default::default()
            },
        );
        assert_eq!(revision(), initial_revision, "preview must not advance the knowledge clock");
        let p = &people(&dry)[0];
        assert!(
            p.memories >= 3 && p.details >= 1 && p.spans >= 3 && p.identities == 1 && p.aliases == 1,
            "{p:?}"
        );
        assert_eq!(dry.raw().meta.unwrap().status, ResponseStatus::DryRun as i32);
        let about = f.agent(
            A,
            "About",
            AboutInput {
                entity: "Ana Ruiz".into(),
                ..Default::default()
            },
        );
        assert!(about.ok(), "a dry run forgot nothing");
        // The request answers queued with the placeholder.
        let r = f.forget(A, "github:anaruiz");
        let p = people(&r).remove(0);
        assert_eq!((p.state.as_str(), p.label.as_str()), ("queued", "Person A (forgotten)"), "{p:?}");
        f.settle(A);
        // FP-1: no form anywhere.
        assert_eq!(f.residue(A), Vec::<String>::new(), "stored texts");
        assert_eq!(f.files_with_names(), Vec::<String>::new(), "files");
        // FP-2: everything kept; the relationship's counterpart is the placeholder.
        assert_eq!(f.total(A), memories);
        assert_eq!(
            data::<IdentityShowOutput>(&f.agent(A, "IdentityShow", IdentityShowInput::default()))
                .core
                .len(),
            cores
        );
        assert_eq!(
            code(&f.agent(
                A,
                "About",
                AboutInput {
                    entity: "Ana Ruiz".into(),
                    ..Default::default()
                }
            )),
            ErrorCode::NotFound as i32
        );
        assert_eq!(
            code(&f.agent(
                A,
                "About",
                AboutInput {
                    entity: "github:anaruiz".into(),
                    ..Default::default()
                }
            )),
            ErrorCode::NotFound as i32
        );
        let o: AboutOutput = data(&f.agent(
            A,
            "About",
            AboutInput {
                entity: "Person A (forgotten)".into(),
                ..Default::default()
            },
        ));
        let core = o.relationship.unwrap().core.unwrap();
        assert!(core.text.contains("Person A (forgotten) (lead)"), "{}", core.text);
        assert!(o
            .facts
            .unwrap()
            .items
            .iter()
            .any(|i| i.text.starts_with("Person A (forgotten) prefers small pull requests")));
        assert!(o
            .episodes
            .unwrap()
            .items
            .iter()
            .any(|i| i.text.contains("Reviewed the plan with Person A (forgotten)")));
        // FP-3: the claim edge is the placeholder's.
        let rel: RelationsOutput = data(&f.agent(
            A,
            "Relations",
            RelationsInput {
                entity: "Billing_Service".into(),
                ..Default::default()
            },
        ));
        assert!(rel
            .nodes
            .iter()
            .any(|n| n.node.as_ref().is_some_and(|x| x.name == "Person A (forgotten)")));
        // FP-8: the audit row holds the label, the counts and the requester, no name; one event.
        let store = f.engine.store(A).unwrap().unwrap();
        let logs = store.read().unwrap().forget_logs().unwrap();
        assert_eq!(logs.len(), 1);
        let l = &logs[0];
        assert_eq!(l.state, agent_memory_core::storage::ForgetState::Completed);
        assert_eq!((l.label.as_deref(), l.requested_by.as_str()), (Some("Person A (forgotten)"), "adm"));
        assert!(l.reason.contains("Person A (forgotten)") && l.checkpoint.is_none(), "{}", l.reason);
        assert!(l.counts.contains(&format!("\"backups_deleted\":{backups}")), "{}", l.counts);
        let done: Vec<_> = store
            .read()
            .unwrap()
            .events_since(agent_memory_core::storage::EventSeq(0), 100_000)
            .unwrap()
            .into_iter()
            .filter(|(_, e)| e.kind == EventKind::PersonForgotten as i32)
            .collect();
        assert_eq!(done.len(), 1);
        assert!(done[0]
            .1
            .data
            .iter()
            .all(|(_, v)| !NAMES.iter().any(|n| v.to_lowercase().contains(n))));
        // The registry no longer lists the identity; the person who interacts again is new.
        assert!(f.backend.registry().stores_knowing("github:anaruiz").unwrap().is_empty());
        // FP-5: a second person is Person B; labels never repeat.
        f.admin(
            "EntityLink",
            A,
            EntityLinkInput {
                identity: Some("github:bobchen".into()),
                name: Some("Bob Chen".into()),
                kind: Some("person".into()),
                ..Default::default()
            },
        );
        let b = people(&f.forget(A, "github:bobchen")).remove(0);
        assert_eq!(b.label, "Person B (forgotten)");
        f.settle(A);
        assert_eq!(f.engine.store(A).unwrap().unwrap().read().unwrap().forget_logs().unwrap().len(), 2);
        let _ = &f.clock;
    });
}

#[test]
fn scope_ambiguity_and_fan_out() {
    both(|k| {
        let f = fx(k, &[A, "agt_g", "agt_h"]);
        f.populate(A);
        f.populate("agt_g");
        // FP-7: an agent forgets only in its own store; names are refused in a fan-out; an agent may
        // not fan out; naming a missing person changes nothing.
        let other = f.agent(
            "agt_g",
            "Forget",
            ForgetInput {
                target: Some(Target::Person(ForgetPerson {
                    person: "github:anaruiz".into(),
                    agents: vec![A.into()],
                    ..Default::default()
                })),
                ..Default::default()
            },
        );
        assert_eq!(code(&other), ErrorCode::Forbidden as i32);
        let by_name = f.call(
            &Caller::admin("adm"),
            "Forget",
            RequestMeta::default(),
            ForgetInput {
                target: Some(Target::Person(ForgetPerson {
                    person: "Ana Ruiz".into(),
                    all_agents: true,
                    ..Default::default()
                })),
                ..Default::default()
            },
        );
        assert_eq!(code(&by_name), ErrorCode::InvalidInput as i32);
        assert_eq!(code(&f.forget(A, "Nobody Known")), ErrorCode::NotFound as i32);
        // An ambiguous name changes nothing.
        f.admin(
            "EntityLink",
            A,
            EntityLinkInput {
                identity: Some("github:otherana".into()),
                name: Some("Ana Ruiz".into()),
                kind: Some("person".into()),
                ..Default::default()
            },
        );
        assert_eq!(code(&f.forget(A, "Ana Ruiz")), ErrorCode::Ambiguous as i32);
        assert!(f
            .engine
            .store(A)
            .unwrap()
            .unwrap()
            .read()
            .unwrap()
            .forget_logs()
            .unwrap()
            .is_empty());
        // The agent forgets in its own store.
        let r = f.agent(
            "agt_g",
            "Forget",
            ForgetInput {
                target: Some(Target::Person(ForgetPerson {
                    person: "github:anaruiz".into(),
                    ..Default::default()
                })),
                ..Default::default()
            },
        );
        assert_eq!(people(&r)[0].state, "queued");
        f.settle("agt_g");
        assert!(f.residue("agt_g").is_empty());
        assert!(!f.residue(A).is_empty(), "another store is untouched");
        // Fan-out by identity reaches every store the index lists.
        f.populate("agt_h");
        let r = f.call(
            &Caller::admin("adm"),
            "Forget",
            RequestMeta::default(),
            ForgetInput {
                target: Some(Target::Person(ForgetPerson {
                    person: "github:anaruiz".into(),
                    all_agents: true,
                    ..Default::default()
                })),
                ..Default::default()
            },
        );
        let ps = people(&r);
        let mut ids: Vec<&str> = ps.iter().map(|p| p.agent_id.as_str()).collect();
        ids.sort();
        assert_eq!(ids, [A, "agt_h"], "{ps:?}");
        // A is ambiguous for this identity? No: the identity is exact. Both complete.
        assert!(ps.iter().all(|p| p.error.is_none()), "{ps:?}");
        f.settle(A);
        f.settle("agt_h");
        assert!(f.residue("agt_h").is_empty());
        assert!(f.backend.registry().stores_knowing("github:anaruiz").unwrap().is_empty());
    });
}

#[test]
fn a_memory_written_while_the_job_runs_is_redacted() {
    both(|k| {
        let f = fx(k, &[A]);
        f.populate(A);
        let p = people(&f.forget(A, "github:anaruiz")).remove(0);
        assert_eq!(p.state, "queued");
        // Two steps (re-point, spans), then a write that names the person.
        for _ in 0..2 {
            agent_memory_core::forget_person::run_round(&f.engine, &A.to_string()).unwrap();
        }
        f.remember(
            A,
            "Ana Ruiz said the rollout can start; anaruiz signed off.",
            MemoryKind::Event,
            &["github:anaruiz"],
            None,
            None,
        );
        f.settle(A);
        assert!(f.residue(A).is_empty());
        assert_eq!(f.files_with_names(), Vec::<String>::new());
        let l = f.agent(A, "List", ListInput::default());
        let o: ListOutput = data(&l);
        assert!(o.memories.iter().any(|m| m
            .text
            .contains("Person A (forgotten) said the rollout can start; Person A (forgotten) signed off")));
    });
}

/// Words that only the forgotten person's memories have are as missing as words that nobody ever told.
#[test]
fn recall_names_the_same_words_as_missing_as_if_the_person_had_never_been_known() {
    const NEVER: &str = "agt_never";
    both(|k| {
        let f = fx(k, &[A, NEVER]);
        for agent in [A, NEVER] {
            f.remember(agent, "The vault is painted green.", MemoryKind::Fact, &[], None, None);
        }
        let (gist, detail) = ("Ana Ruiz polishes the vault.", Some("With beeswax and a felt cloth."));
        f.remember(A, gist, MemoryKind::Fact, &["Ana Ruiz"], detail, None);
        let missing_in = |agent: &str, query: &str| {
            let recall = RecallInput {
                query: Some(query.into()),
                ..Default::default()
            };
            data::<RecallOutput>(&f.agent(agent, "Recall", recall)).unmatched_terms
        };
        let missing = |agent: &str| missing_in(agent, "Who polishes the green vault with beeswax, Ana Ruiz?");
        f.settle(A);
        f.settle(NEVER);
        assert_eq!(missing(A), Vec::<String>::new());
        assert_eq!(missing(NEVER), ["polishes", "beeswax", "Ana", "Ruiz"]);
        assert!(f.forget(A, "Ana Ruiz").ok());
        assert_eq!(missing(A), missing(NEVER), "queued");
        f.settle(A);
        assert_eq!(missing(A), missing(NEVER), "completed");
        // More words than are searched for, and the last one only in a memory that waits for the index.
        let fruit: String = (0..52).map(|n| format!(" fruit{n}")).collect();
        for agent in [A, NEVER] {
            f.remember(agent, &format!("We sell{fruit}."), MemoryKind::Fact, &[], None, None);
            f.settle(agent);
            f.remember(agent, "The hinge squeaks.", MemoryKind::Fact, &[], None, None);
            assert_eq!(
                missing_in(agent, &format!("Do we sell{fruit} hinge?")),
                Vec::<String>::new(),
                "{agent}"
            );
        }
    });
}

/// FP-10: the job stopped after any number of steps and resumed by a new engine ends as an
/// uninterrupted job does.
#[test]
fn a_job_resumed_after_any_step_ends_as_an_uninterrupted_one() {
    both(|k| {
        let end_state = |stop_after: Option<usize>| -> Vec<String> {
            let f = fx(k, &[A]);
            f.populate(A);
            assert_eq!(people(&f.forget(A, "github:anaruiz"))[0].state, "queued");
            let engine = match stop_after {
                Some(n) => {
                    for _ in 0..n {
                        agent_memory_core::forget_person::run_round(&f.engine, &A.to_string()).unwrap();
                    }
                    open(&f.inst, f.clock.clone())
                }
                None => open(&f.inst, f.clock.clone()),
            };
            agent_memory_core::pipeline::run_pending(&engine, &A.to_string(), true).unwrap();
            let store = engine.store(A).unwrap().unwrap();
            let r = store.read().unwrap();
            let meta = RequestMeta {
                agent: A.into(),
                ..Default::default()
            };
            let listed = engine.handle(&Caller::agent(A, "dev_f"), "List", &request(meta, ListInput::default()));
            let mut out: Vec<String> = data::<ListOutput>(&listed)
                .memories
                .into_iter()
                .map(|m| format!("g {}", m.text))
                .collect();
            let l = r.forget_logs().unwrap();
            out.push(format!("log {:?} {:?} {}", l[0].state, l[0].label, l[0].counts));
            out.sort();
            assert!(r.texts_containing(&NAMES.map(fold), TextKind::Gist, 0, 10).unwrap().is_empty());
            out
        };
        let want = end_state(None);
        assert!(want.len() > 5, "{want:?}");
        for n in 0..14 {
            assert_eq!(end_state(Some(n)), want, "stopped after {n} steps");
        }
    });
}

#[test]
fn forgetting_the_survivor_erases_every_merged_identity_without_reviving_watches() {
    both(|kind| {
        let f = fx(kind, &[A]);
        let old = "addressbook:athena";
        let result = f.admin(
            "EntityLink",
            A,
            EntityLinkInput {
                identity: Some(old.into()),
                name: Some("Vera Oak".into()),
                kind: Some("person".into()),
                aliases: vec!["VeronicaA".into()],
                ..Default::default()
            },
        );
        let old_ref = data::<EntityLinkOutput>(&result).node.unwrap().r#ref;
        f.remember(A, "VeronicaA requested a violet bookmark.", MemoryKind::Fact, &[old], None, None);
        f.remember(
            A,
            "Another version belongs to Coordinator_Two.",
            MemoryKind::Fact,
            &[],
            None,
            Some(("Coordinator_Two", "OWNS", "Volunteer_List")),
        );
        f.remember(A, "The project has a blue ledger.", MemoryKind::Fact, &[], None, None);
        f.settle(A);
        let canonical = data::<EntityLinkOutput>(&f.admin(
            "EntityLink",
            A,
            EntityLinkInput {
                entity: Some("Coordinator_Two".into()),
                kind: Some("person".into()),
                ..Default::default()
            },
        ))
        .node
        .unwrap();
        let watch = f.agent(
            A,
            "WatchAdd",
            WatchAddInput {
                text: "Review handoff for Vera Oak".into(),
                on_entity: Some(old.into()),
                due_at: Some(agent_memory_core::proto::time::ms_timestamp(T0)),
                ..Default::default()
            },
        );
        assert!(watch.ok(), "{:?}", watch.raw().error);
        let merged = f.admin(
            "EntityMerge",
            A,
            EntityMergeInput {
                from: old.into(),
                into: canonical.r#ref.clone(),
                reason: "confirmed duplicate".into(),
            },
        );
        assert!(merged.ok(), "{:?}", merged.raw().error);
        let forgotten = f.forget(A, &canonical.r#ref);
        assert!(forgotten.ok(), "{:?}", forgotten.raw().error);
        assert_eq!(people(&forgotten)[0].identities, 1);
        for settled in [false, true] {
            if settled {
                f.settle(A);
            }
            let undo = f.admin(
                "EntityUnmerge",
                A,
                EntityUnmergeInput {
                    entity: old_ref.clone(),
                    reason: "attempt to detach".into(),
                },
            );
            assert!(!undo.ok(), "unmerge must not detach a protected person");
            let list = data::<WatchListOutput>(&f.agent(A, "WatchList", WatchListInput::default()));
            assert!(list.watchpoints.is_empty());
            let got = data::<RecallOutput>(&f.agent(
                A,
                "Recall",
                RecallInput {
                    query: Some("violet bookmark".into()),
                    ..Default::default()
                },
            ));
            assert!(got.memories.iter().all(|m| !m.text.contains("bookmark")));
        }
        let store = f.engine.store(A).unwrap().unwrap();
        let txn = store.read().unwrap();
        assert!(txn.node_by_identity(old).unwrap().is_none());
        let forms = ["Vera Oak", "VeronicaA", old, "Coordinator_Two"].map(fold);
        for kind in TextKind::ALL {
            assert!(txn.texts_containing(&forms, kind, 0, 10).unwrap().is_empty(), "{kind:?}");
        }
        let rows = data::<ListOutput>(&f.agent(A, "List", ListInput::default()));
        assert!(rows.memories.iter().any(|m| m.text.contains("blue ledger")));
    });
}
