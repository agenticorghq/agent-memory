//! The operation catalogue (interfaces §7), generated from the `OpSpec` option of every method of
//! `service AgentMemory` (§14.1, §14.8).

use crate::v1::{Audience, Role};

/// The package-qualified service name used in method paths.
pub const SERVICE: &str = "agentmemory.v1.AgentMemory";

/// One operation: its method name, `OpSpec` options and message names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MethodSpec {
    /// The rpc name (`Remember`, `RuleAdd`).
    pub name: &'static str,
    /// CLI words (`remember`, `rule add`); also the HTTP route words.
    pub cli: &'static str,
    /// The positional CLI argument: a dotted input field path, or "".
    pub primary_field: &'static str,
    /// Who may call it (interfaces §4).
    pub role: Role,
    /// Whether it writes (idempotency applies to writes).
    pub writes: bool,
    pub audience: Audience,
    /// Delivery phase (`P0`, `P1a`, ...).
    pub phase: &'static str,
    /// May touch several agent stores; fans out only for an admin caller.
    pub fan_out: bool,
    /// Server-streaming response.
    pub streaming: bool,
    /// ADMIN methods only: acts on the one agent store named by `meta.agent` (interfaces §4,
    /// `OpSpec.store_scoped`); AGENT methods are store-scoped by their role.
    pub store_scoped: bool,
    /// Full names of `XInput`, `XOutput` ("" when streaming), `XRequest`, and the response type.
    pub input: &'static str,
    pub output: &'static str,
    pub request: &'static str,
    pub response: &'static str,
}

include!("gen/catalogue.rs");

impl MethodSpec {
    /// The frame's method path: `agentmemory.v1.AgentMemory/Remember`.
    pub fn path(&self) -> String {
        format!("{SERVICE}/{}", self.name)
    }

    /// The HTTP route: `/v1/` plus the CLI words joined by `-` (interfaces §2.3).
    pub fn route(&self) -> String {
        format!("/v1/{}", self.cli.replace(' ', "-"))
    }
}

/// A method by rpc name (`Remember`) or full path (`agentmemory.v1.AgentMemory/Remember`).
pub fn by_method(method: &str) -> Option<&'static MethodSpec> {
    let name = match method.rsplit_once('/') {
        Some((service, name)) if service == SERVICE => name,
        Some(_) => return None,
        None => method,
    };
    METHODS.iter().find(|m| m.name == name)
}

/// A method by its CLI words (`rule add`).
pub fn by_cli(cli: &str) -> Option<&'static MethodSpec> {
    METHODS.iter().find(|m| m.cli == cli)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalogue_shape() {
        assert_eq!(METHODS.len(), 80, "interfaces §14.8: 80 methods");
        let none: Vec<_> = METHODS.iter().filter(|m| m.role == Role::None).map(|m| m.cli).collect();
        assert_eq!(none, ["hello", "schema", "enroll start", "enroll poll"], "I-16");
        assert!(METHODS.iter().all(|m| m.role != Role::Unspecified), "I-16: every method has a role");
        let mut routes: Vec<_> = METHODS.iter().map(MethodSpec::route).collect();
        routes.sort();
        routes.dedup();
        assert_eq!(routes.len(), METHODS.len(), "I-18: routes are unique");
        assert_eq!(by_method("agentmemory.v1.AgentMemory/RuleAdd").map(|m| m.cli), Some("rule add"));
        assert_eq!(by_cli("note append").map(|m| m.route()), Some("/v1/note-append".to_string()));
        assert!(by_method("other.Service/RuleAdd").is_none());
        let scoped: Vec<_> = METHODS.iter().filter(|m| m.store_scoped).map(|m| m.name).collect();
        assert_eq!(scoped.len(), 12, "round 13 + C6b entity unmerge: twelve store-scoped admin methods");
        assert!(scoped.contains(&"IngestManifests"));
        assert!(METHODS.iter().filter(|m| m.store_scoped).all(|m| m.role == Role::Admin));
    }
}
