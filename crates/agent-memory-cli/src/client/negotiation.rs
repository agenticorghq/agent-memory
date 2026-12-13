use agent_memory_proto::v1::{self, ErrorCode, Role};
use prost::encoding::{decode_key, decode_varint, skip_field, DecodeContext, WireType};
use prost::Message;

use super::{CallError, Who};
use crate::tables::{self, Op};

pub(super) fn operation(method: &str) -> Option<&'static Op> {
    let name = method.strip_prefix("agentmemory.v1.AgentMemory/").unwrap_or(method);
    if name.contains('/') {
        return None;
    }
    tables::by_method(name)
}

/// Read the length-delimited fields of an envelope without copying its input.
fn message_fields(mut request: &[u8]) -> impl Iterator<Item = (u32, &[u8])> {
    std::iter::from_fn(move || {
        while !request.is_empty() {
            let (tag, wire) = decode_key(&mut request).ok()?;
            if wire == WireType::LengthDelimited {
                let len = usize::try_from(decode_varint(&mut request).ok()?).ok()?;
                let (message, rest) = request.split_at_checked(len)?;
                request = rest;
                return Some((tag, message));
            }
            skip_field(wire, tag, &mut request, DecodeContext::default()).ok()?;
        }
        None
    })
}

pub(super) fn meta(request: &[u8]) -> v1::RequestMeta {
    let mut meta = v1::RequestMeta::default();
    for (tag, message) in message_fields(request) {
        if tag == 1 && meta.merge(message).is_err() {
            return v1::RequestMeta::default();
        }
    }
    meta
}

pub(super) struct Requirement {
    pub field: &'static str,
    present: fn(&v1::Capabilities) -> bool,
}

impl Requirement {
    pub fn supported_by(&self, hello: &v1::HelloOutput) -> bool {
        hello.capabilities.as_ref().is_some_and(self.present)
    }
}

/// Determine which capability the encoded typed input needs. Every listed field has
/// explicit presence, including values encoded as false, zero or an empty string.
pub(super) fn requirement(operation: Option<&Op>, request: &[u8]) -> Option<Requirement> {
    let op = operation?;
    let (fields, test): (&[&str], fn(&v1::Capabilities) -> bool) = match op.name {
        "Recall" => (&["known_at_revision"], |caps| caps.knowledge_revision),
        "Context" => (&["brief", "bound_user", "task", "max_tokens"], |caps| caps.context_brief),
        "WatchAdd" => (&["due_at"], |caps| caps.scheduled_watches),
        "WatchDone" => (&["action", "defer_until", "delivery_key"], |caps| caps.scheduled_watches),
        "WatchList" => (&["due_only", "after_ref", "limit"], |caps| caps.scheduled_watches),
        "EntityLink" => (&["bind_credential"], |caps| caps.credential_binding),
        _ => return None,
    };
    for (tag, mut input) in message_fields(request) {
        if tag != 2 {
            continue;
        }
        while !input.is_empty() {
            let (tag, wire) = decode_key(&mut input).ok()?;
            if let Some(field) = op.input.iter().find(|f| f.number == tag && fields.contains(&f.name)) {
                return Some(Requirement {
                    field: field.name,
                    present: test,
                });
            }
            skip_field(wire, tag, &mut input, DecodeContext::default()).ok()?;
        }
    }
    None
}

pub(super) fn check_server(hello: &v1::HelloOk, expected: &str) -> Result<(), CallError> {
    if expected.is_empty() {
        return Ok(());
    }
    let actual = hello.output.as_ref().map_or("", |out| out.server_id.as_str());
    if actual.is_empty() {
        Err(CallError::WrongServer("the server did not report its expected id".into()))
    } else if actual != expected {
        Err(CallError::WrongServer(
            "the server reported a different id from the configured server id".into(),
        ))
    } else {
        Ok(())
    }
}

fn auth_error(code: ErrorCode, message: &str) -> v1::Error {
    v1::Error {
        code: code as i32,
        message: message.into(),
        ..Default::default()
    }
}

pub(super) fn check_call(
    hello: &v1::HelloOk,
    who: &Who,
    operation: Option<&Op>,
    require_agent: bool,
    requirement: Option<&Requirement>,
    meta: &v1::RequestMeta,
) -> Result<(), v1::Error> {
    if let Some(error) = &hello.error {
        return Err(error.clone());
    }
    let Some(output) = hello.output.as_ref().filter(|out| out.protocol_major == 1) else {
        return Err(auth_error(
            ErrorCode::VersionUnsupported,
            "the server did not negotiate protocol major 1",
        ));
    };
    let agent = output.agent_id.as_deref().filter(|id| !id.is_empty());
    let role = output.role();
    let public = operation.is_some_and(|op| op.role == tables::ROLE_NONE);
    let credential_matches = match who {
        Who::Device { agent_id, device_id, .. } => {
            role == Role::Agent
                && agent == Some(*agent_id)
                && hello.grant.as_ref().is_none_or(|grant| {
                    grant.role() == Role::Agent && grant.agent_id.as_deref() == agent && grant.credential_id == *device_id
                })
        }
        Who::Admin { .. } => role == Role::Admin && output.agent_id.is_none(),
        Who::Host(_) => (role == Role::Agent && agent.is_some()) || (role == Role::Admin && output.agent_id.is_none()),
        Who::Anonymous => public && role == Role::None && output.agent_id.is_none(),
    };
    if !credential_matches {
        return Err(auth_error(
            ErrorCode::Unauthenticated,
            "the server did not authenticate the expected credential",
        ));
    }
    if (require_agent && role != Role::Agent) || (role == Role::Agent && operation.is_some_and(|op| op.role == tables::ROLE_ADMIN)) {
        return Err(auth_error(ErrorCode::Forbidden, "the credential does not have the required role"));
    }
    if require_agent && output.server_id.is_empty() {
        return Err(auth_error(ErrorCode::Unauthenticated, "the server did not report its id"));
    }
    if role == Role::Agent && !meta.agent.is_empty() && agent != Some(meta.agent.as_str()) {
        return Err(auth_error(ErrorCode::NotFound, "no such agent"));
    }
    if let Some(need) = requirement.filter(|need| !need.supported_by(output)) {
        return Err(v1::Error {
            code: ErrorCode::Unsupported as i32,
            message: format!("the server does not support {}", need.field),
            hint: "upgrade the memory server to use this option".into(),
            field: Some(need.field.into()),
            ..Default::default()
        });
    }
    Ok(())
}
