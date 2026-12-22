//! The inspector's read model (`Engine::inspect`), pins, and reads that leave no trace.
#![forbid(unsafe_code)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use agent_memory_core::pipeline::PipelineControl;
use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::proto::v1::*;
use agent_memory_core::read::inspect::{EdgeKind, Listing, Show, View};
use agent_memory_core::storage::{Link, LinkType, WriteOpts};
use agent_memory_core::{Caller, Engine, EngineConfig, Reply};
use agent_memory_store_memory::MemoryBackend;
use prost::Message;

const T0: i64 = 1_772_355_600_000;
const HOUR: i64 = 3_600_000;
const A: &str = "agt_i";

struct Fx {
    engine: Engine,
    clock: Arc<VirtualClock>,
}

fn data<O: Message + Default>(r: &Reply) -> O {
    assert!(r.ok(), "{:?}", r.raw().error);
    O::decode(r.raw().data.unwrap_or_default().as_slice()).unwrap()
}

fn refs(rows: &[View]) -> Vec<&str> {
    rows.iter().map(|v| v.memory.r#ref.as_str()).collect()
}

impl Fx {
    fn new() -> Fx {
        let clock = Arc::new(VirtualClock::new(T0));
        let engine = Engine::open(
            EngineConfig::default(),
            Arc::new(MemoryBackend::new()),
            clock.clone(),
            Arc::new(SeqIds::new(3)),
        );
        let f = Fx { engine, clock };
        let made = f.call(
            &Caller::admin("adm"),
            "AgentCreate",
            RequestMeta::default(),
            AgentCreateInput {
                agent_id: Some(A.into()),
                display_name: "inspected".into(),
                ..Default::default()
            },
        );
        assert!(made.ok());
        f
    }

    fn call<I: Message>(&self, c: &Caller, method: &str, meta: RequestMeta, input: I) -> Reply {
        let mut b = Vec::new();
        prost::encoding::message::encode(1, &meta, &mut b);
        prost::encoding::message::encode(2, &input, &mut b);
        self.engine.handle(c, method, &b)
    }

    fn agent<I: Message>(&self, method: &str, dry_run: bool, input: I) -> Reply {
        let meta = RequestMeta {
            agent: A.into(),
            dry_run,
            session: Some(Session {
                id: "s1".into(),
                title: Some("Release planning".into()),
                kind: Some("thread".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        self.call(&Caller::agent(A, "dev_i"), method, meta, input)
    }

    /// Remembers a claim about the service and waits for the pipeline.
    fn claim(&self, predicate: &str, object: &str, replaces: Option<&str>) -> String {
        self.clock.advance(HOUR).unwrap();
        let input = RememberInput {
            text: format!("Checkout {} {object} in production.", predicate.to_lowercase().replace('_', " ")),
            triple: Some(Triple {
                subject: "Checkout".into(),
                predicate: predicate.into(),
                object: object.into(),
            }),
            replaces: replaces.map(str::to_string),
            ..Default::default()
        };
        let out: RememberOutput = data(&self.agent("Remember", false, input));
        self.engine
            .drain(Some(&A.to_string()), Instant::now() + Duration::from_secs(10))
            .unwrap();
        out.written[0].r#ref.clone()
    }

    fn list(&self, show: Show, as_of: Option<i64>) -> Vec<View> {
        let l = Listing {
            show,
            as_of,
            limit: 50,
            ..Default::default()
        };
        self.engine.inspect(A).unwrap().list(&l).unwrap().0
    }
}

#[test]
fn a_replaced_belief_keeps_its_place_in_history() {
    let f = Fx::new();
    let old = f.claim("RUNS_ON", "Heroku", None);
    let mid = f.claim("RUNS_ON", "Fly", Some(&old));
    let new = f.claim("RUNS_ON", "Kubernetes", Some(&mid));
    assert_eq!(refs(&f.list(Show::Current, None)), [&new]);
    let past = f.list(Show::Current, Some(T0 + HOUR + HOUR / 2));
    assert_eq!(refs(&past), [&old], "what was true before the first correction");
    assert_eq!(past[0].superseded_by[0].r#ref, mid);
    assert_eq!(refs(&f.list(Show::Superseded, None)), [&mid, &old]);

    let chain = f.engine.inspect(A).unwrap().lineage(&mid).unwrap().chain;
    assert_eq!(refs(&chain), [&old, &mid, &new], "both directions, oldest first");
    assert_eq!(chain[1].supersedes[0].r#ref, old);
    assert_eq!(chain[1].superseded_by[0].text, chain[2].memory.text);
    let session = chain[0].session.as_ref().unwrap();
    assert_eq!(session.name(), "thread 'Release planning'");
    let counts = f.engine.inspect(A).unwrap().counts().unwrap();
    assert_eq!((counts.current, counts.superseded, counts.conflicts), (1, 2, 0));
}

#[test]
fn the_graph_ties_entities_by_claims_and_rival_answers() {
    let f = Fx::new();
    let pg = f.claim("STORES_IN", "Postgres", None);
    let my = f.claim("STORES_IN", "MySQL", None);
    f.claim("DEPENDS_ON", "Billing", None);
    let store = f.engine.store(A).unwrap().unwrap();
    let mut w = store.write(WriteOpts::default()).unwrap();
    let (a, b) = (w.by_ref(&my).unwrap()[0], w.by_ref(&pg).unwrap()[0]);
    // As the curator flags it: both ways.
    let links = [(a, b), (b, a)].map(|(from, to)| Link {
        from,
        kind: LinkType::Contradicts,
        to,
        weight: 1.0,
        created_at: T0,
    });
    w.put_links(&links).unwrap();
    w.commit().unwrap();

    let conflicts = f.list(Show::Conflicts, None);
    assert_eq!(refs(&conflicts), [&my, &pg]);
    assert_eq!(conflicts[0].contradicts[0].r#ref, pg);
    let g = f.engine.inspect(A).unwrap().graph(50).unwrap();
    assert_eq!((g.sampled, g.total), (3, 3));
    let name = |rid| g.nodes.iter().find(|n| n.node.rid == rid).unwrap().node.name.as_str();
    let top = &g.nodes[0];
    assert_eq!((top.node.name.as_str(), top.memories, top.conflicts), ("Checkout", 3, 2));
    let mut edges: Vec<_> = g
        .edges
        .iter()
        .filter(|e| e.kind != EdgeKind::Mentions)
        .map(|e| (e.kind, name(e.from), e.label.as_str(), name(e.to)))
        .collect();
    edges.sort();
    assert_eq!(
        edges,
        [
            (EdgeKind::RelatesTo, "Checkout", "DEPENDS_ON", "Billing"),
            (EdgeKind::RelatesTo, "Checkout", "STORES_IN", "MySQL"),
            (EdgeKind::RelatesTo, "Checkout", "STORES_IN", "Postgres"),
            (EdgeKind::Contradicts, "Postgres", "STORES_IN", "MySQL"),
        ]
    );
    let small = f.engine.inspect(A).unwrap().graph(1).unwrap();
    assert!(small.nodes.len() == 1 && small.edges.is_empty(), "no edge leads out of the graph");
}

#[test]
fn a_pin_toggles_and_a_forgotten_person_stays_hidden() {
    let f = Fx::new();
    let m = f.claim("OWNED_BY", "Marguerite Oduya", None);
    let pinned = |on| {
        f.engine.pin(A, &m, on).unwrap();
        f.engine.pin(A, &m, on).unwrap();
        let v = f.list(Show::Current, None).remove(0);
        (v.pinned, v.memory.tags.len())
    };
    assert_eq!(pinned(true), (true, 1), "pinning twice leaves one tag");
    assert_eq!(pinned(false), (false, 0));
    assert!(f.engine.pin(A, "m-0000000000", true).is_err());
    assert!(f.engine.inspect("agt_other").is_err());

    let person = forget_input::Target::Person(ForgetPerson {
        person: "Marguerite Oduya".into(),
        ..Default::default()
    });
    let input = ForgetInput {
        target: Some(person),
        ..Default::default()
    };
    assert!(f.agent("Forget", false, input).ok());
    assert!(f.list(Show::All, None).is_empty(), "hidden from the moment of the request");
    let named = Listing {
        show: Show::All,
        text: Some("Marguerite".into()),
        limit: 50,
        ..Default::default()
    };
    assert_eq!(f.engine.inspect(A).unwrap().list(&named).unwrap().1, 0, "nor does the total tell");
    assert!(f.engine.inspect(A).unwrap().lineage(&m).is_err());
    assert!(f.engine.pin(A, &m, true).is_err());
    let g = f.engine.inspect(A).unwrap().graph(50).unwrap();
    assert!(g.nodes.iter().all(|n| !n.node.name.contains("Marguerite")));
}

#[test]
fn a_dry_run_read_leaves_no_trace() {
    let f = Fx::new();
    let m = f.claim("RUNS_ON", "Kubernetes", None);
    let reads = |dry_run| {
        let recall = RecallInput {
            query: Some("What does Checkout run on?".into()),
            ..Default::default()
        };
        let r = f.agent("Recall", dry_run, recall);
        assert_eq!(data::<RecallOutput>(&r).memories.len(), 1);
        let get = GetInput {
            refs: vec![m.clone()],
            ..Default::default()
        };
        assert!(f.agent("Get", dry_run, get).ok());
        let about = AboutInput {
            entity: "Checkout".into(),
            ..Default::default()
        };
        assert!(f.agent("About", dry_run, about).ok());
        let effects = f.engine.side_effects().agents().len();
        let metrics = f.engine.telemetry().snapshot(Some(A), 0, 0, "", "", false);
        let counted = |v: &str| metrics.verbs.iter().any(|x| x.verb == v);
        (effects, counted("Recall"), counted("Get"), counted("About"))
    };
    assert_eq!(reads(true), (0, false, false, false));
    assert_eq!(reads(false), (1, true, true, true));
}
