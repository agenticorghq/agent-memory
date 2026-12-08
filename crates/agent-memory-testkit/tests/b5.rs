//! P1b B5 through the engine on both backends: I-11 (`rule apply` to 100 agents, idempotent per
//! key, updates supersede everywhere, `rule retract --key` leaves nothing, an agent is refused),
//! the registry's `rule_index` and `identity_index`, and `entity link` with identities that
//! `remember` and `about` then resolve (FX-28).
#![forbid(unsafe_code)]

use std::sync::Arc;

use agent_memory_core::ports::{SeqIds, VirtualClock};
use agent_memory_core::proto::v1::*;
use agent_memory_core::storage::Backend;
use agent_memory_core::{Caller, Engine, EngineConfig, Reply};
use agent_memory_testkit::BackendKind;
use prost::Message;

const T0: i64 = 1_772_355_600_000;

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

struct Fx {
    engine: Engine,
    backend: Arc<dyn Backend>,
    _inst: agent_memory_testkit::backends::Instance,
}

fn fx(kind: BackendKind, agents: &[String]) -> Fx {
    let inst = kind.make().unwrap();
    let engine = Engine::open(
        EngineConfig::default(),
        inst.backend.clone(),
        Arc::new(VirtualClock::new(T0)),
        Arc::new(SeqIds::new(21)),
    );
    let f = Fx {
        engine,
        backend: inst.backend.clone(),
        _inst: inst,
    };
    for a in agents {
        let r = f.admin(
            "AgentCreate",
            "",
            AgentCreateInput {
                agent_id: Some(a.clone()),
                display_name: a.clone(),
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

    fn as_agent<I: Message>(&self, agent: &str, method: &str, input: I) -> Reply {
        let meta = RequestMeta {
            agent: agent.into(),
            ..Default::default()
        };
        self.call(&Caller::agent(agent, format!("dev_{agent}")), method, meta, input)
    }

    fn rules_with_key(&self, agent: &str, key: &str) -> Vec<Memory> {
        let o: RuleListOutput = data(&self.admin(
            "RuleList",
            agent,
            RuleListInput {
                key: Some(key.into()),
                ..Default::default()
            },
        ));
        o.rules
    }
}

fn spec(text: &str, key: &str) -> RuleSpec {
    RuleSpec {
        text: text.into(),
        polarity: Polarity::Forbid as i32,
        target: "Friday_Deploy".into(),
        scope: Some(RuleScope::OnMatch as i32),
        key: Some(key.into()),
        ..Default::default()
    }
}

fn names(n: usize) -> Vec<String> {
    (0..n).map(|i| format!("agt_{i:03}")).collect()
}

fn i11(kind: BackendKind) {
    let agents = names(100);
    let f = fx(kind, &agents);
    let key = "acme:rule/0193";
    let apply = |text: &str, meta: RequestMeta, list: &[String]| -> RuleApplyOutput {
        data(&f.call(
            &Caller::admin("adm"),
            "RuleApply",
            meta,
            RuleApplyInput {
                rule: Some(spec(text, key)),
                agents: list.to_vec(),
            },
        ))
    };
    // A dry run writes nothing and indexes nothing.
    let dry = apply(
        "Never deploy on a Friday.",
        RequestMeta {
            dry_run: true,
            ..Default::default()
        },
        &agents,
    );
    assert_eq!(dry.results.len(), 100);
    assert!(f.backend.registry().stores_with_rule(key).unwrap().is_empty());
    assert!(f.rules_with_key("agt_000", key).is_empty());
    let first = apply("Never deploy on a Friday.", RequestMeta::default(), &agents);
    assert!(first.results.iter().all(|r| r.effect == "created" && r.error.is_none()));
    assert_eq!(f.backend.registry().stores_with_rule(key).unwrap().len(), 100);
    // Idempotent per key: nothing changes the second time.
    let again = apply("Never deploy on a Friday.", RequestMeta::default(), &agents);
    assert!(again.results.iter().all(|r| r.effect == "unchanged"));
    for (a, b) in first.results.iter().zip(&again.results) {
        assert_eq!(a.r#ref, b.r#ref);
    }
    // An update supersedes in every store: one current rule with the new text.
    let updated = apply("Never deploy on a Friday or before a holiday.", RequestMeta::default(), &agents);
    assert!(updated.results.iter().all(|r| r.effect == "superseded"));
    for a in &agents {
        let rules = f.rules_with_key(a, key);
        assert_eq!(rules.len(), 1, "{a}");
        assert_eq!(rules[0].text, "Never deploy on a Friday or before a holiday.");
    }
    // An agent caller is refused.
    let refused = f.as_agent(
        "agt_001",
        "RuleApply",
        RuleApplyInput {
            rule: Some(spec("x", key)),
            agents: vec!["agt_001".into()],
        },
    );
    assert!(!refused.ok());
    assert_eq!(refused.raw().error.unwrap().code, ErrorCode::Forbidden as i32);
    // The retraction by key leaves no current rule with the key, and no index row.
    let gone: RuleRetractOutput = data(&f.admin(
        "RuleRetract",
        "",
        RuleRetractInput {
            key: Some(key.into()),
            all_holding: true,
            ..Default::default()
        },
    ));
    assert_eq!(gone.results.len(), 100);
    assert!(gone.results.iter().all(|r| r.effect == "retracted"));
    for a in &agents {
        assert!(f.rules_with_key(a, key).is_empty(), "{a}");
    }
    assert!(f.backend.registry().stores_with_rule(key).unwrap().is_empty());
}

#[test]
fn i11_rule_apply_to_100_agents_memory() {
    i11(BackendKind::Memory);
}

#[test]
fn i11_rule_apply_to_100_agents_sqlite() {
    i11(BackendKind::SqliteNormal);
}

fn links(kind: BackendKind) {
    let f = fx(kind, &["agt_l".to_string(), "agt_m".to_string()]);
    let link = |agent: &str, input: EntityLinkInput| f.admin("EntityLink", agent, input);
    // A remember about an identity no node holds is not_found (FX-28), until it is linked.
    let about = |identity: &str| {
        f.as_agent(
            "agt_l",
            "Remember",
            RememberInput {
                text: "Prefers asynchronous reviews.".into(),
                kind: Some(MemoryKind::Preference as i32),
                about: vec![identity.into()],
                ..Default::default()
            },
        )
    };
    let r = about("acme:member/0101");
    assert_eq!(r.raw().error.unwrap().code, ErrorCode::NotFound as i32);
    let sam: EntityLinkOutput = data(&link(
        "agt_l",
        EntityLinkInput {
            identity: Some("acme:member/0101".into()),
            name: Some("Sam_Lee".into()),
            kind: Some("person".into()),
            aliases: vec!["Sam".into()],
            ..Default::default()
        },
    ));
    let sam = sam.node.unwrap();
    assert_eq!((sam.name.as_str(), sam.kind.as_str()), ("Sam_Lee", "person"));
    assert_eq!(sam.identities, ["acme:member/0101"]);
    assert_eq!(sam.aliases, ["Sam"]);
    assert!(about("acme:member/0101").ok());
    let reg = f.backend.registry();
    assert_eq!(reg.stores_knowing("acme:member/0101").unwrap(), ["agt_l"]);
    // The same call again changes nothing (an update of the same node).
    let same: EntityLinkOutput = data(&link(
        "agt_l",
        EntityLinkInput {
            identity: Some("acme:member/0101".into()),
            name: Some("Sam_Lee".into()),
            aliases: vec!["Sam".into()],
            ..Default::default()
        },
    ));
    assert_eq!(same.node.unwrap().r#ref, sam.r#ref);
    // Two people with one name are two nodes.
    let other: EntityLinkOutput = data(&link(
        "agt_l",
        EntityLinkInput {
            identity: Some("acme:member/0202".into()),
            name: Some("Sam_Lee".into()),
            ..Default::default()
        },
    ));
    let other = other.node.unwrap();
    assert_ne!(other.r#ref, sam.r#ref);
    let amb = f.as_agent(
        "agt_l",
        "About",
        AboutInput {
            entity: "Sam_Lee".into(),
            ..Default::default()
        },
    );
    assert_eq!(amb.raw().error.unwrap().code, ErrorCode::Ambiguous as i32);
    // An identity another entity holds is a conflict; naming an entity by ref adds an identity.
    let clash = link(
        "agt_l",
        EntityLinkInput {
            entity: Some(other.r#ref.clone()),
            identity: Some("acme:member/0101".into()),
            ..Default::default()
        },
    );
    assert_eq!(clash.raw().error.unwrap().code, ErrorCode::Conflict as i32);
    let extra: EntityLinkOutput = data(&link(
        "agt_l",
        EntityLinkInput {
            entity: Some(other.r#ref.clone()),
            identity: Some("github:samlee2".into()),
            aliases: vec!["Sam L".into()],
            ..Default::default()
        },
    ));
    assert_eq!(extra.node.unwrap().identities.len(), 2);
    assert_eq!(reg.stores_knowing("github:samlee2").unwrap(), ["agt_l"]);
    // A rename keeps the old name findable as an alias.
    let renamed: EntityLinkOutput = data(&link(
        "agt_l",
        EntityLinkInput {
            identity: Some("acme:member/0202".into()),
            name: Some("Samuel_Lee".into()),
            ..Default::default()
        },
    ));
    let renamed = renamed.node.unwrap();
    assert_eq!(renamed.name, "Samuel_Lee");
    assert!(renamed.aliases.contains(&"Sam_Lee".to_string()));
    // A node that a mention created (no identity yet) is adopted, not duplicated.
    assert!(f
        .as_agent(
            "agt_m",
            "Remember",
            RememberInput {
                text: "Ana_Ruiz owns the billing service.".into(),
                about: vec!["Ana_Ruiz".into()],
                ..Default::default()
            },
        )
        .ok());
    agent_memory_core::pipeline::run_pending(&f.engine, &"agt_m".to_string(), true).unwrap();
    let ana: EntityLinkOutput = data(&link(
        "agt_m",
        EntityLinkInput {
            identity: Some("acme:member/0303".into()),
            name: Some("Ana_Ruiz".into()),
            kind: Some("person".into()),
            ..Default::default()
        },
    ));
    let ana = ana.node.unwrap();
    assert_eq!(ana.kind, "person");
    let one: AboutOutput = data(&f.as_agent(
        "agt_m",
        "About",
        AboutInput {
            entity: "Ana_Ruiz".into(),
            ..Default::default()
        },
    ));
    assert_eq!(one.entity.unwrap().r#ref, ana.r#ref, "one node, not two");
    // Refusals: no name for a new entity, no entity or identity, a bad identity, an agent caller.
    for (input, field) in [
        (
            EntityLinkInput {
                identity: Some("acme:member/9".into()),
                ..Default::default()
            },
            "name",
        ),
        (EntityLinkInput::default(), "entity"),
        (
            EntityLinkInput {
                identity: Some("Not An Identity".into()),
                name: Some("X".into()),
                ..Default::default()
            },
            "identity",
        ),
    ] {
        let r = link("agt_l", input);
        let e = r.raw().error.unwrap();
        assert_eq!((e.code, e.field.as_deref()), (ErrorCode::InvalidInput as i32, Some(field)));
    }
    let r = f.as_agent(
        "agt_l",
        "EntityLink",
        EntityLinkInput {
            identity: Some("acme:member/9".into()),
            name: Some("X".into()),
            ..Default::default()
        },
    );
    assert_eq!(r.raw().error.unwrap().code, ErrorCode::Forbidden as i32);
    // The other agent's store knows nothing of these identities.
    let unknown = f.as_agent(
        "agt_m",
        "Remember",
        RememberInput {
            text: "Prefers asynchronous reviews.".into(),
            about: vec!["acme:member/0101".into()],
            ..Default::default()
        },
    );
    assert_eq!(unknown.raw().error.unwrap().code, ErrorCode::NotFound as i32);
}

#[test]
fn entity_link_memory() {
    links(BackendKind::Memory);
}

#[test]
fn entity_link_sqlite() {
    links(BackendKind::SqliteNormal);
}
