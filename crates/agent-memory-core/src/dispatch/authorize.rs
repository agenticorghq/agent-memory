//! Authorization (interfaces §4, access §2): two roles; an agent credential is bound to its agent
//! and naming another answers `not_found`; `act_as`, `content_trust` and `attribution` are for
//! admin connections only; trust follows the connection, never request text.

use agent_memory_proto::catalogue::MethodSpec;
use agent_memory_proto::v1::{ActAs, RequestMeta, Role};

use crate::error::ApiError;
use crate::model::enums::Trust;
use crate::storage::{AgentId, CredentialId};

/// Who is calling, as authenticated by the door (server) or built by the bench.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Caller {
    pub role: CallerRole,
    /// The agent an agent credential is bound to.
    pub agent: Option<AgentId>,
    /// The device, admin key or issued token: the idempotency caller (ingestion §3.7).
    pub credential: CredentialId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallerRole {
    /// Not authenticated: only role-`none` operations.
    Anonymous,
    Agent,
    Admin,
}

impl Caller {
    pub fn agent(agent: impl Into<AgentId>, credential: impl Into<CredentialId>) -> Self {
        Self {
            role: CallerRole::Agent,
            agent: Some(agent.into()),
            credential: credential.into(),
        }
    }

    pub fn admin(credential: impl Into<CredentialId>) -> Self {
        Self {
            role: CallerRole::Admin,
            agent: None,
            credential: credential.into(),
        }
    }

    pub fn anonymous() -> Self {
        Self {
            role: CallerRole::Anonymous,
            agent: None,
            credential: String::new(),
        }
    }
}

/// The role a call runs with, after `act_as`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effective {
    Agent,
    Admin,
}

/// What authorization decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    pub role: Effective,
    /// The trust of content this call writes.
    pub trust: Trust,
    /// The agent store the call is bound to, when it is agent-scoped.
    pub agent: Option<AgentId>,
}

// SPEC: the IDL marks roles but not which admin operations act on one agent store; E0 binds these
// to `meta.agent` (the others act on the server: agents, credentials, models, maintenance, ...).
const STORE_SCOPED_ADMIN: &[&str] = &[
    "SourceRead",
    "EntityLink",
    "EpochBump",
    "IdentityEdit",
    "IdentityRevert",
    "RuleAdd",
    "RuleRetract",
    "RuleConfirm",
    "Review",
    "EntityMerge",
];

/// Whether the method acts on the one agent store named by `meta.agent`.
pub fn store_scoped(spec: &MethodSpec) -> bool {
    spec.role == Role::Agent || STORE_SCOPED_ADMIN.contains(&spec.name)
}

/// Decides role, trust and agent binding, or refuses the call.
pub fn authorize(caller: &Caller, spec: &MethodSpec, meta: &RequestMeta) -> Result<Grant, ApiError> {
    if spec.role == Role::None {
        return Ok(Grant {
            role: Effective::Agent,
            trust: Trust::Agent,
            agent: None,
        });
    }
    let (role, trust) = match caller.role {
        CallerRole::Anonymous => {
            return Err(ApiError::new(
                agent_memory_proto::v1::ErrorCode::Unauthenticated,
                "no valid credential",
            ))
        }
        CallerRole::Agent => {
            // I-3: an agent connection cannot relay, broker or attribute.
            for (set, field) in [
                (meta.act_as.is_some(), "meta.act_as"),
                (meta.content_trust.is_some(), "meta.content_trust"),
                (meta.attribution.is_some(), "meta.attribution"),
            ] {
                if set {
                    return Err(ApiError::forbidden("only admin connections may set act_as, content_trust or attribution").field(field));
                }
            }
            (Effective::Agent, Trust::Agent)
        }
        CallerRole::Admin => match meta.act_as.and_then(|a| ActAs::try_from(a).ok()) {
            Some(ActAs::Agent) => {
                // act_as = agent runs the call exactly as the agent (access §2.3, FX-31).
                // SPEC: interfaces §3.1 does not combine act_as = agent with content_trust; E0
                // refuses the pair (`forbidden`), since the agent itself could not raise trust.
                if meta.content_trust.is_some() {
                    return Err(ApiError::forbidden("content_trust cannot be raised when acting as the agent").field("meta.content_trust"));
                }
                (Effective::Agent, Trust::Agent)
            }
            _ => {
                let trust = match meta.content_trust {
                    Some(t) => Trust::from_wire(t).ok_or_else(|| ApiError::invalid("meta.content_trust", "unknown trust"))?,
                    None => Trust::Admin,
                };
                (Effective::Admin, trust)
            }
        },
    };
    if spec.role == Role::Admin && role == Effective::Agent {
        let msg = format!("{} is an admin operation", spec.cli);
        return Err(ApiError::forbidden(msg).hint(format!("ask the admin to run: agent-memory {} ...", spec.cli)));
    }
    let agent = if store_scoped(spec) {
        bind_agent(caller, spec, meta)?
    } else {
        None
    };
    Ok(Grant { role, trust, agent })
}

fn bind_agent(caller: &Caller, spec: &MethodSpec, meta: &RequestMeta) -> Result<Option<AgentId>, ApiError> {
    match caller.role {
        CallerRole::Agent => {
            let own = caller
                .agent
                .clone()
                .ok_or_else(|| ApiError::internal("an agent credential without an agent"))?;
            // SPEC: interfaces §3.1 — an empty `meta.agent` from an agent credential means its own
            // agent (the light CLI fills it by identity resolution; a bare client may not).
            if meta.agent.is_empty() || meta.agent == own {
                Ok(Some(own))
            } else {
                // Never `forbidden` for naming another agent (FX-09).
                Err(ApiError::not_found("no such agent"))
            }
        }
        _ => {
            if meta.agent.is_empty() {
                if spec.fan_out && spec.role == Role::Admin {
                    return Ok(None);
                }
                return Err(ApiError::invalid("meta.agent", "no agent named: set meta.agent"));
            }
            Ok(Some(meta.agent.clone()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_memory_proto::catalogue::by_cli;
    use agent_memory_proto::v1::{Attribution, Trust as WireTrust};

    fn meta(agent: &str) -> RequestMeta {
        RequestMeta {
            agent: agent.into(),
            ..Default::default()
        }
    }

    #[test]
    fn agent_callers_are_bound_and_cannot_relay() {
        let c = Caller::agent("agt_a", "dev_a");
        let remember = by_cli("remember").unwrap();
        let g = authorize(&c, remember, &meta("agt_a")).unwrap();
        assert_eq!(
            (g.role, g.trust, g.agent.as_deref()),
            (Effective::Agent, Trust::Agent, Some("agt_a"))
        );
        assert_eq!(authorize(&c, remember, &meta("")).unwrap().agent.as_deref(), Some("agt_a"));
        let e = authorize(&c, remember, &meta("agt_b")).unwrap_err();
        assert_eq!(
            e.code,
            agent_memory_proto::v1::ErrorCode::NotFound,
            "naming another agent is not_found"
        );
        for m in [
            RequestMeta {
                act_as: Some(ActAs::Agent as i32),
                ..meta("agt_a")
            },
            RequestMeta {
                content_trust: Some(WireTrust::System as i32),
                ..meta("agt_a")
            },
            RequestMeta {
                attribution: Some(Attribution::default()),
                ..meta("agt_a")
            },
        ] {
            assert_eq!(
                authorize(&c, remember, &m).unwrap_err().code,
                agent_memory_proto::v1::ErrorCode::Forbidden
            );
        }
        let e = authorize(&c, by_cli("rule add").unwrap(), &meta("agt_a")).unwrap_err();
        assert_eq!(e.code, agent_memory_proto::v1::ErrorCode::Forbidden);
        assert_eq!(
            authorize(&c, by_cli("agent create").unwrap(), &meta("agt_a")).unwrap_err().code,
            agent_memory_proto::v1::ErrorCode::Forbidden
        );
    }

    #[test]
    fn admin_trust_act_as_and_binding() {
        let c = Caller::admin("adm");
        let remember = by_cli("remember").unwrap();
        assert_eq!(authorize(&c, remember, &meta("agt_a")).unwrap().trust, Trust::Admin);
        let relayed = RequestMeta {
            content_trust: Some(WireTrust::System as i32),
            ..meta("agt_a")
        };
        assert_eq!(authorize(&c, remember, &relayed).unwrap().trust, Trust::System);
        let act = RequestMeta {
            act_as: Some(ActAs::Agent as i32),
            ..meta("agt_a")
        };
        assert_eq!(authorize(&c, remember, &act).unwrap().trust, Trust::Agent);
        assert_eq!(
            authorize(&c, by_cli("rule add").unwrap(), &act).unwrap_err().code,
            agent_memory_proto::v1::ErrorCode::Forbidden,
            "FX-31"
        );
        assert_eq!(authorize(&c, remember, &meta("")).unwrap_err().field.as_deref(), Some("meta.agent"));
        assert_eq!(authorize(&c, by_cli("agent list").unwrap(), &meta("")).unwrap().agent, None);
        assert_eq!(
            authorize(&Caller::anonymous(), remember, &meta("a")).unwrap_err().code,
            agent_memory_proto::v1::ErrorCode::Unauthenticated
        );
        assert!(authorize(&Caller::anonymous(), by_cli("hello").unwrap(), &meta("")).is_ok());
    }
}
