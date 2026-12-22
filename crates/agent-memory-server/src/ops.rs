//! The operations that belong to the server's own layer: `hello`, `schema`, `whoami`, `logout`,
//! enrollment, tokens and devices, which share the credential state. The rest go to the engine.

use agent_memory_core::{ApiError, Caller, CallerRole};
use agent_memory_proto::catalogue::{self, MethodSpec};
use agent_memory_proto::proof;
use agent_memory_proto::time::ms_timestamp;
use agent_memory_proto::v1::*;
use prost::Message;
// The generated `Result` frame body would shadow the standard one under the glob import.
use std::result::Result;

use crate::auth::{AuthError, EnrollState, NewEnrollment, Principal, ENROLL_INTERVAL_S, MAX_TOKEN_TTL_S};
use crate::gateway::{ConnInfo, Gateway, Who};

/// A finished server-layer operation: the encoded `XOutput` and its text rendering.
pub struct Done {
    pub data: Vec<u8>,
    pub text: String,
    /// The engine's response metadata when the layer answered through the engine (a hook capture):
    /// `pending`, `revision`, `warnings` and the other markers it set.
    pub meta: Option<ResponseMeta>,
}

pub(crate) fn done<M: Message>(m: &M, text: impl Into<String>) -> Result<Option<Done>, ApiError> {
    Ok(Some(Done {
        data: m.encode_to_vec(),
        text: text.into(),
        meta: None,
    }))
}

/// Whether the server's layer answers this method (some, like `schema`, may still pass a request
/// on to the engine).
pub fn handled(spec: &MethodSpec) -> bool {
    crate::model::handled(spec)
        || matches!(
            spec.name,
            "Hello"
                | "Schema"
                | "UiLogin"
                | "EnrollStart"
                | "EnrollPoll"
                | "Whoami"
                | "Logout"
                | "TokenIssue"
                | "TokenList"
                | "TokenRevoke"
                | "DeviceList"
                | "DeviceRevoke"
                | "EnrollmentList"
                | "EnrollmentApprove"
                | "EnrollmentDeny"
                | "AdminKeyList"
                | "AdminKeyAdd"
                | "AdminKeyRevoke"
                | "TlsRotate"
                | "AgentDelete"
                | "AgentExport"
                | "AgentUpload"
                | "AgentImport"
                | "AgentDetach"
                | "AgentAttach"
                | "Capture"
        )
}

/// A registry failure: the caller did nothing wrong.
pub(crate) fn store_err(e: AuthError) -> ApiError {
    ApiError::internal(e.message())
}

pub(crate) fn decode<M: Message + Default>(input: &[u8]) -> Result<M, ApiError> {
    M::decode(input).map_err(|_| ApiError::invalid("input", "the input does not decode"))
}

/// Runs one server-layer operation. `Ok(None)` hands the request to the engine.
pub fn run(
    gw: &Gateway,
    conn: &ConnInfo,
    who: &Who,
    spec: &'static MethodSpec,
    meta: &RequestMeta,
    input: &[u8],
) -> Result<Option<Done>, ApiError> {
    match spec.name {
        "Hello" => hello(gw, who, input),
        "Schema" => schema(input),
        "EnrollStart" => enroll_start(gw, conn, input),
        "EnrollPoll" => enroll_poll(gw, input),
        "Whoami" => whoami(gw, who, meta),
        "Logout" => logout(gw, who, meta),
        "TokenIssue" => token_issue(gw, who, input),
        "TokenList" => token_list(gw, input),
        "TokenRevoke" => token_revoke(gw, who, input),
        "DeviceList" => device_list(gw, input),
        "DeviceRevoke" => device_revoke(gw, who, input),
        "EnrollmentList" => enrollment_list(gw),
        "EnrollmentApprove" => enrollment_approve(gw, conn, who, input),
        "EnrollmentDeny" => enrollment_deny(gw, who, input),
        "AdminKeyList" => admin_key_list(gw),
        "AdminKeyAdd" => admin_key_add(gw, who, input),
        "AdminKeyRevoke" => admin_key_revoke(gw, who, input),
        "ModelList" | "ModelInstall" | "ModelUse" | "ModelGc" => crate::model::run(gw, spec, input),
        "TlsRotate" => tls_rotate(gw, who, input),
        "UiLogin" => crate::inspect_http::session::ui_login(gw, who),
        "AgentDelete" => crate::admin_api::agent_delete(gw, who, input),
        "AgentUpload" => crate::admin_import::upload(gw, who, input),
        "AgentImport" => crate::admin_import::import(gw, who, input),
        "AgentDetach" => crate::admin_api::agent_detach(gw, who, input),
        "AgentAttach" => crate::admin_api::agent_attach(gw, who, input),
        // A capture without a hook payload goes on to the engine (P1b B4).
        "Capture" => crate::hooks::capture(gw, conn, who, meta, input),
        _ => Ok(None),
    }
}

// ---- hello ----------------------------------------------------------------------------------------

/// The `HelloOk.output` of a connection with this principal (`None`: no valid credential).
pub fn hello_output(gw: &Gateway, principal: Option<&Principal>) -> HelloOutput {
    let vector = match gw.engine.embedder().map(|e| e.state()) {
        Some(agent_memory_core::ports::EmbedderState::Ready) => "ready".to_string(),
        Some(agent_memory_core::ports::EmbedderState::Loading) => "loading".to_string(),
        Some(agent_memory_core::ports::EmbedderState::Unloaded) => "ready".to_string(),
        Some(agent_memory_core::ports::EmbedderState::Missing) => "missing".to_string(),
        Some(agent_memory_core::ports::EmbedderState::Downloading { done, total }) => {
            format!("downloading {}/{} MB", done >> 20, total >> 20)
        }
        Some(agent_memory_core::ports::EmbedderState::Failed(why)) => format!("failed: {why}"),
        None => "unavailable".to_string(),
    };
    HelloOutput {
        server: gw.info.name.clone(),
        protocol_major: 1,
        protocol_minor: 3,
        role: principal.map_or(Role::None, |p| p.role) as i32,
        capabilities: Some(Capabilities {
            lexical: "ready".into(),
            vector,
            extraction: "none".into(),
            history: false,
            http: false,
            knowledge_revision: true,
            context_brief: true,
            scheduled_watches: true,
            credential_binding: true,
        }),
        server_id: gw.info.server_id.clone(),
        agent_id: principal.and_then(|p| p.agent.clone()),
    }
}

/// Whether the client's protocol majors include one the server speaks.
pub fn protocol_ok(protocol: &[u32]) -> bool {
    protocol.is_empty() || protocol.contains(&1)
}

fn hello(gw: &Gateway, who: &Who, input: &[u8]) -> Result<Option<Done>, ApiError> {
    let inp: HelloInput = decode(input)?;
    if !protocol_ok(&inp.protocol) {
        return Err(ApiError::new(ErrorCode::VersionUnsupported, "this server speaks protocol major 1").field("protocol"));
    }
    let out = hello_output(gw, who.principal.as_ref());
    let text = format!(
        "{} protocol {}.{} role {}\n",
        out.server,
        out.protocol_major,
        out.protocol_minor,
        Role::try_from(out.role).map_or("none", |r| r.as_str_name().trim_start_matches("ROLE_"))
    );
    done(&out, text.to_ascii_lowercase())
}

// ---- schema ---------------------------------------------------------------------------------------

fn schema(input: &[u8]) -> Result<Option<Done>, ApiError> {
    let inp: SchemaInput = decode(input)?;
    let name = inp.op.trim();
    let value = if name.is_empty() || name == "all" {
        agent_memory_proto::json::schema::all()
    } else if let Some(spec) = catalogue::by_cli(name).or_else(|| catalogue::by_method(name)) {
        agent_memory_proto::json::schema::operation(spec)
    } else {
        // Not an operation: an extraction schema id, which the engine knows.
        return Ok(None);
    };
    let text = serde_json::to_string(&value).unwrap_or_default();
    done(&SchemaOutput { json_schema: text.clone() }, text + "\n")
}

// ---- engine helpers -------------------------------------------------------------------------------

fn from_wire(e: Error) -> ApiError {
    let code = ErrorCode::try_from(e.code).unwrap_or(ErrorCode::Internal);
    let mut err = ApiError::new(code, e.message);
    if !e.hint.is_empty() {
        err = err.hint(e.hint);
    }
    err.field = e.field;
    err
}

/// Calls the engine as the server itself (an admin) for an operation the server composes.
pub(crate) fn engine_admin<M: Message>(gw: &Gateway, method: &str, meta: RequestMeta, input: &M) -> Result<Vec<u8>, ApiError> {
    let request = agent_memory_core::dispatch::reply::RawRequest {
        meta: Some(meta),
        input: Some(input.encode_to_vec()),
    }
    .encode_to_vec();
    let reply = gw.engine.handle(&Caller::admin("adm_server"), method, &request);
    let raw = reply.raw();
    match raw.error {
        Some(e) => Err(from_wire(e)),
        None => Ok(raw.data.unwrap_or_default()),
    }
}

fn agent_exists(gw: &Gateway, agent_id: &str) -> Result<AgentInfo, ApiError> {
    let data = engine_admin(
        gw,
        "AgentShow",
        RequestMeta::default(),
        &AgentShowInput {
            agent_id: agent_id.to_string(),
        },
    )?;
    let out: AgentShowOutput = decode(&data)?;
    out.agent.ok_or_else(|| ApiError::not_found("no such agent"))
}

fn create_agent(gw: &Gateway, handle: &str, display_name: &str) -> Result<AgentInfo, ApiError> {
    let data = engine_admin(
        gw,
        "AgentCreate",
        RequestMeta::default(),
        &AgentCreateInput {
            agent_id: None,
            display_name: display_name.to_string(),
            handle: Some(handle.to_string()),
            settings: Default::default(),
        },
    )?;
    let out: AgentCreateOutput = decode(&data)?;
    out.agent.ok_or_else(|| ApiError::internal("the agent was not created"))
}

fn identity(gw: &Gateway, handle: &str, agent_id: &str, display_name: &str) -> AgentIdentity {
    AgentIdentity {
        schema: "agent-memory/agent-identity/1".into(),
        handle: handle.to_string(),
        agent_id: agent_id.to_string(),
        display_name: display_name.to_string(),
        server: Some(ServerRef {
            id: gw.info.server_id.clone(),
            urls: gw.info.urls.clone(),
            tls_pins: gw.pins(),
        }),
        created_at: Some(ms_timestamp(gw.auth.now())),
    }
}

// ---- enrollment -----------------------------------------------------------------------------------

fn valid_handle(h: &str) -> bool {
    let b = h.as_bytes();
    !b.is_empty()
        && b.len() <= 32
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

fn enroll_start(gw: &Gateway, conn: &ConnInfo, input: &[u8]) -> Result<Option<Done>, ApiError> {
    let inp: EnrollStartInput = decode(input)?;
    let public_key = proof::point_from_spki(&inp.public_key)
        .ok_or_else(|| ApiError::invalid("public_key", "public_key must be a P-256 SubjectPublicKeyInfo"))?
        .to_vec();
    if inp.device_name.len() > 64 || inp.platform.len() > 64 {
        return Err(ApiError::invalid("device_name", "device_name and platform are at most 64 bytes"));
    }
    let mut spec = NewEnrollment {
        agent_id: None,
        create: None,
        admin_key: false,
        device_name: if inp.device_name.is_empty() {
            "device".into()
        } else {
            inp.device_name.clone()
        },
        platform: inp.platform.clone(),
        protection: inp.protection,
        public_key,
        source: conn.source.clone(),
    };
    match inp.target {
        Some(enroll_start_input::Target::AgentId(a)) => {
            agent_memory_core::dispatch::check_id_grammar("agent_id", &a)?;
            spec.agent_id = Some(a);
        }
        Some(enroll_start_input::Target::Create(c)) => {
            if !valid_handle(&c.handle) {
                return Err(ApiError::invalid("create.handle", "a handle is [a-z0-9][a-z0-9-]{0,31}"));
            }
            if c.display_name.is_empty() || c.display_name.len() > 64 {
                return Err(ApiError::invalid("create.display_name", "display_name is 1 to 64 bytes"));
            }
            spec.create = Some((c.handle, c.display_name));
        }
        Some(enroll_start_input::Target::AdminKey(true)) => spec.admin_key = true,
        _ => {
            return Err(ApiError::invalid(
                "target",
                "name an agent_id, create {handle, display_name} or admin_key",
            ))
        }
    }
    // Nothing is approved here: not by the peer uid, not by the listener, not by the address
    // (round 18, access §6.3). An owner key approves its own request through `enrollment
    // approve` on this same connection, which the audit records as `enroll_auto`.
    let started = gw.auth.start_enrollment(spec.clone(), conn.conn_id).map_err(|e| match e {
        AuthError::Limit(why) => ApiError::new(ErrorCode::Busy, why),
        AuthError::Store(_) => store_err(e),
        other => ApiError::new(ErrorCode::Unauthenticated, other.message()),
    })?;
    let approve_hint = format!("ask the admin to run: agent-memory enrollment approve {}", started.user_code);
    let out = EnrollStartOutput {
        enrollment_id: started.id.clone(),
        user_code: started.user_code.clone(),
        expires_in_s: (gw.auth.enroll_ttl_ms() / 1000) as u32,
        interval_s: ENROLL_INTERVAL_S,
        nonce: started.nonce.clone(),
        approve_hint: approve_hint.clone(),
    };
    done(
        &out,
        format!("enrollment {} code {}\n{}\n", started.id, started.user_code, approve_hint),
    )
}

fn enroll_poll(gw: &Gateway, input: &[u8]) -> Result<Option<Done>, ApiError> {
    let inp: EnrollPollInput = decode(input)?;
    let refused = || {
        ApiError::new(
            ErrorCode::Unauthenticated,
            "enroll poll needs a valid signature of the enrollment's device key",
        )
    };
    let e = gw.auth.enrollment(&inp.enrollment_id).ok_or_else(refused)?;
    let message = proof::enroll_bytes(&e.id, &e.nonce);
    if inp.signature.len() != proof::SIGNATURE_LEN
        || ring::signature::UnparsedPublicKey::new(&ring::signature::ECDSA_P256_SHA256_FIXED, &e.spec.public_key)
            .verify(&message, &inp.signature)
            .is_err()
    {
        return Err(refused());
    }
    let now = gw.auth.now();
    let state = match e.state {
        EnrollState::Approved => "approved",
        EnrollState::Denied => "denied",
        EnrollState::Pending if e.expires_at <= now => "expired",
        EnrollState::Pending => "pending",
    };
    let mut out = EnrollPollOutput {
        state: state.into(),
        device_id: None,
        identity: None,
        admin_credential_id: None,
    };
    if e.state == EnrollState::Approved {
        if e.spec.admin_key {
            out.admin_credential_id = e.device_id.clone();
        } else {
            out.device_id = e.device_id.clone();
            let agent = e.agent_result.clone().unwrap_or_default();
            let (handle, name) = e.spec.create.clone().unwrap_or_default();
            out.identity = Some(identity(gw, &handle, &agent, &name));
        }
    }
    done(&out, format!("{state}\n"))
}

fn device_info(d: &crate::auth::Device) -> DeviceInfo {
    DeviceInfo {
        device_id: d.id.clone(),
        agent_id: d.agent_id.clone(),
        name: d.name.clone(),
        platform: d.platform.clone(),
        protection: d.protection,
        enrolled_at: Some(ms_timestamp(d.enrolled_at)),
        last_used_at: d.last_used_at.map(ms_timestamp),
        state: if d.revoked { "revoked" } else { "active" }.into(),
    }
}

fn enrollment_list(gw: &Gateway) -> Result<Option<Done>, ApiError> {
    let enrollments: Vec<EnrollmentInfo> = gw
        .auth
        .pending_enrollments()
        .into_iter()
        .map(|e| EnrollmentInfo {
            enrollment_id: e.id.clone(),
            agent_id: e.spec.agent_id.clone(),
            create: e
                .spec
                .create
                .clone()
                .map(|(handle, display_name)| EnrollCreate { handle, display_name }),
            device_name: e.spec.device_name.clone(),
            platform: e.spec.platform.clone(),
            protection: e.spec.protection,
            source: e.spec.source.clone(),
            expires_at: Some(ms_timestamp(e.expires_at)),
        })
        .collect();
    let text: String = enrollments
        .iter()
        .map(|e| format!("{} {} {}\n", e.enrollment_id, e.device_name, e.source))
        .collect();
    done(&EnrollmentListOutput { enrollments }, text)
}

fn enrollment_approve(gw: &Gateway, conn: &ConnInfo, who: &Who, input: &[u8]) -> Result<Option<Done>, ApiError> {
    let inp: EnrollmentApproveInput = decode(input)?;
    // Five approvals with a wrong code lock approvals for five minutes (access 6.3).
    if let Some(ms) = gw.auth.approvals_locked() {
        return Err(ApiError::busy(ms.min(u64::from(u32::MAX)) as u32)
            .hint("five wrong user codes locked approvals for five minutes; check the code on the requesting machine"));
    }
    let Some(e) = gw
        .auth
        .enrollment_by_code(&inp.user_code)
        .filter(|e| e.state == EnrollState::Pending)
    else {
        gw.auth.note_wrong_code(&who.caller.credential);
        return Err(ApiError::not_found("no pending enrollment has this code").field("user_code"));
    };
    if e.spec.admin_key {
        return Err(ApiError::unsupported("admin key enrollment arrives with FIDO2 keys (P2)"));
    }
    let (handle, name) = e.spec.create.clone().unwrap_or_default();
    let agent_id = match (&e.spec.agent_id, &e.spec.create) {
        (Some(a), _) => {
            agent_exists(gw, a)?;
            a.clone()
        }
        (None, Some((h, n))) => create_agent(gw, h, n)?.agent_id,
        _ => return Err(ApiError::internal("no target")),
    };
    let by = who.caller.credential.clone();
    // The owner key approving a request it started itself, on the same connection (`init` and
    // `login` on the owner's machine, access §6.3): `enroll_auto`, with the key's id.
    let method = if gw.auth.admin_kind_of(&by) == Some("owner") && gw.auth.started_on(&e.id, conn.conn_id) {
        "auto"
    } else {
        "admin"
    };
    let rec = gw.auth.approve_enrollment(&e.id, &agent_id, &by, method).map_err(|err| match err {
        AuthError::Store(_) => store_err(err),
        other => ApiError::new(ErrorCode::Conflict, other.message()),
    })?;
    let device = rec
        .device_id
        .as_deref()
        .and_then(|id| gw.auth.device(id))
        .ok_or_else(|| ApiError::internal("no device"))?;
    done(
        &EnrollmentApproveOutput {
            device: Some(device_info(&device)),
            identity: Some(identity(gw, &handle, &agent_id, &name)),
        },
        format!("ok device {} agent {}\n", device.id, agent_id),
    )
}

fn enrollment_deny(gw: &Gateway, who: &Who, input: &[u8]) -> Result<Option<Done>, ApiError> {
    let inp: EnrollmentDenyInput = decode(input)?;
    let e = gw
        .auth
        .enrollment_by_code(&inp.user_code)
        .ok_or_else(|| ApiError::not_found("no enrollment has this code").field("user_code"))?;
    gw.auth.deny_enrollment(&e.id, &who.caller.credential).map_err(|err| match err {
        AuthError::Store(_) => store_err(err),
        other => ApiError::new(ErrorCode::Conflict, other.message()),
    })?;
    done(
        &EnrollmentDenyOutput {
            enrollment_id: e.id.clone(),
        },
        format!("ok denied {}\n", e.id),
    )
}

// ---- whoami, logout, devices ----------------------------------------------------------------------

fn whoami(gw: &Gateway, who: &Who, meta: &RequestMeta) -> Result<Option<Done>, ApiError> {
    let p = who.principal.clone().or_else(|| {
        // A trusted in-process caller has no token.
        Some(Principal {
            role: match who.caller.role {
                CallerRole::Admin => Role::Admin,
                _ => Role::Agent,
            },
            agent: who.caller.agent.clone(),
            credential_id: who.caller.credential.clone(),
            token_id: String::new(),
            expires_at_ms: 0,
            protection: 0,
        })
    });
    let p = p.ok_or_else(|| ApiError::new(ErrorCode::Unauthenticated, "no valid credential"))?;
    if let (Role::Agent, Some(own)) = (p.role, &p.agent) {
        if !meta.agent.is_empty() && &meta.agent != own {
            return Err(ApiError::not_found("no such agent"));
        }
    }
    let out = WhoamiOutput {
        role: p.role as i32,
        agent_id: p.agent.clone(),
        credential_id: p.credential_id.clone(),
        protection: p.protection,
        token_expires_at: (p.expires_at_ms > 0).then(|| ms_timestamp(p.expires_at_ms)),
        server_id: gw.info.server_id.clone(),
    };
    let text = format!(
        "role {} agent {} credential {}\n",
        p.role.as_str_name().trim_start_matches("ROLE_").to_ascii_lowercase(),
        p.agent.as_deref().unwrap_or("-"),
        p.credential_id
    );
    done(&out, text)
}

fn logout(gw: &Gateway, who: &Who, meta: &RequestMeta) -> Result<Option<Done>, ApiError> {
    let p = who
        .principal
        .clone()
        .ok_or_else(|| ApiError::new(ErrorCode::Unauthenticated, "no valid credential"))?;
    if let Some(own) = &p.agent {
        if !meta.agent.is_empty() && &meta.agent != own {
            return Err(ApiError::not_found("no such agent"));
        }
    }
    if p.credential_id.starts_with("dev_") {
        let (device, n) = gw
            .auth
            .revoke_device(&p.credential_id, &p.credential_id)
            .map_err(store_err)?
            .ok_or_else(|| ApiError::not_found("no such device"))?;
        return done(
            &LogoutOutput {
                device: Some(device_info(&device)),
                tokens_revoked: n as u32,
            },
            format!("ok logged out {}\n", device.id),
        );
    }
    // A host-issued token: revoke just that token.
    gw.auth.revoke_token(&p.token_id, &p.credential_id).map_err(store_err)?;
    done(
        &LogoutOutput {
            device: None,
            tokens_revoked: 1,
        },
        "ok token revoked\n",
    )
}

fn device_list(gw: &Gateway, input: &[u8]) -> Result<Option<Done>, ApiError> {
    let inp: DeviceListInput = decode(input)?;
    let devices: Vec<DeviceInfo> = gw.auth.devices(inp.agent_id.as_deref()).iter().map(device_info).collect();
    let text: String = devices
        .iter()
        .map(|d| format!("{} {} {} {}\n", d.device_id, d.agent_id, d.name, d.state))
        .collect();
    done(&DeviceListOutput { devices }, text)
}

fn device_revoke(gw: &Gateway, who: &Who, input: &[u8]) -> Result<Option<Done>, ApiError> {
    let inp: DeviceRevokeInput = decode(input)?;
    let (device, n) = gw
        .auth
        .revoke_device(&inp.device_id, &who.caller.credential)
        .map_err(store_err)?
        .ok_or_else(|| ApiError::not_found("no such device").field("device_id"))?;
    done(
        &DeviceRevokeOutput {
            device: Some(device_info(&device)),
            tokens_revoked: n as u32,
        },
        format!("ok revoked {}\n", device.id),
    )
}

// ---- tokens ---------------------------------------------------------------------------------------

fn token_info(t: &crate::auth::TokenRec) -> TokenInfo {
    TokenInfo {
        token_id: t.token_id.clone(),
        agent_id: t.agent.clone().unwrap_or_default(),
        credential_id: t.credential_id.clone(),
        label: t.label.clone(),
        expires_at: Some(ms_timestamp(t.expires_at)),
        revoked: t.revoked,
    }
}

fn token_issue(gw: &Gateway, who: &Who, input: &[u8]) -> Result<Option<Done>, ApiError> {
    let inp: TokenIssueInput = decode(input)?;
    if inp.agent_id.is_empty() {
        return Err(ApiError::invalid("agent_id", "name the agent the token is for"));
    }
    if inp.ttl_s == 0 || inp.ttl_s > MAX_TOKEN_TTL_S {
        return Err(ApiError::invalid("ttl_s", "ttl_s is 1 to 86,400"));
    }
    if inp.label.len() > 64 {
        return Err(ApiError::invalid("label", "label is at most 64 bytes"));
    }
    let session = match inp.session.as_deref() {
        Some(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() || trimmed.len() > 128 || trimmed.bytes().any(|b| b < 0x20 || b == 0x7f) {
                return Err(ApiError::invalid("session", "session must be 1 to 128 printable bytes").field("session"));
            }
            Some(trimmed)
        }
        None => None,
    };
    agent_exists(gw, &inp.agent_id).map_err(|e| if e.code == ErrorCode::NotFound { e.field("agent_id") } else { e })?;
    // When `session` is provided and `label` is empty, tag the token label with `session:<id>`
    // (capped to 64 bytes) and always record the validated session in the audit trail.
    let effective_label = if !inp.label.is_empty() {
        inp.label.clone()
    } else if let Some(sess) = session {
        let mut l = format!("session:{sess}");
        l.truncate(64);
        l
    } else {
        String::new()
    };
    let issued = gw
        .auth
        .issue_to_agent(&inp.agent_id, inp.ttl_s, &effective_label, &who.caller.credential)
        .map_err(store_err)?;
    if let Some(sess) = session {
        gw.auth.audit_row(
            "token_session_bound",
            &crate::auth::AuditRow {
                credential: &who.caller.credential,
                agent: Some(&inp.agent_id),
                source: None,
                detail: &format!("{} session={}", issued.token_id, sess),
            },
        );
    }
    done(
        &TokenIssueOutput {
            token_id: issued.token_id.clone(),
            token: issued.token.clone(),
            expires_at: Some(ms_timestamp(issued.expires_at_ms)),
        },
        format!("ok {}\n{}\n", issued.token_id, issued.token),
    )
}

fn token_list(gw: &Gateway, input: &[u8]) -> Result<Option<Done>, ApiError> {
    let inp: TokenListInput = decode(input)?;
    let tokens: Vec<TokenInfo> = gw.auth.tokens(inp.agent_id.as_deref()).iter().map(token_info).collect();
    let text: String = tokens
        .iter()
        .map(|t| format!("{} {} {}\n", t.token_id, t.agent_id, t.label))
        .collect();
    done(&TokenListOutput { tokens }, text)
}

fn token_revoke(gw: &Gateway, who: &Who, input: &[u8]) -> Result<Option<Done>, ApiError> {
    let inp: TokenRevokeInput = decode(input)?;
    let rec = gw
        .auth
        .revoke_token(&inp.token_id, &who.caller.credential)
        .map_err(store_err)?
        .ok_or_else(|| ApiError::not_found("no such token").field("token_id"))?;
    done(
        &TokenRevokeOutput {
            token: Some(token_info(&rec)),
        },
        format!("ok revoked {}\n", rec.token_id),
    )
}

// ---- admin keys -----------------------------------------------------------------------------------

fn admin_key_info(k: &crate::auth::AdminKey) -> AdminKeyInfo {
    AdminKeyInfo {
        credential_id: k.id.clone(),
        kind: k.kind,
        name: k.name.clone(),
        created_at: Some(ms_timestamp(k.created_at)),
        state: if k.revoked { "revoked" } else { "active" }.into(),
    }
}

fn admin_key_list(gw: &Gateway) -> Result<Option<Done>, ApiError> {
    let keys: Vec<AdminKeyInfo> = gw.auth.admin_keys().iter().map(admin_key_info).collect();
    let text: String = gw
        .auth
        .admin_keys()
        .iter()
        .map(|k| {
            format!(
                "{} {} {} {}\n",
                k.id,
                k.kind_word(),
                k.name,
                if k.revoked { "revoked" } else { "active" }
            )
        })
        .collect();
    done(&AdminKeyListOutput { keys }, text)
}

/// `admin key add`: an owner or service key from the public key the caller made (access §6.5).
fn admin_key_add(gw: &Gateway, who: &Who, input: &[u8]) -> Result<Option<Done>, ApiError> {
    let inp: AdminKeyAddInput = decode(input)?;
    let kind = match AdminKeyKind::try_from(inp.kind) {
        Ok(k @ (AdminKeyKind::Owner | AdminKeyKind::Service)) => k,
        Ok(AdminKeyKind::Fido2) => return Err(ApiError::unsupported("FIDO2 admin keys are a later option").field("kind")),
        _ => return Err(ApiError::invalid("kind", "kind is owner or service")),
    };
    if inp.name.is_empty() || inp.name.len() > 64 {
        return Err(ApiError::invalid("name", "name is 1 to 64 bytes"));
    }
    let point = proof::point_from_spki(&inp.public_key)
        .ok_or_else(|| ApiError::invalid("public_key", "public_key must be a P-256 SubjectPublicKeyInfo"))?
        .to_vec();
    let key = gw
        .auth
        .add_admin_key(kind as i32, &inp.name, point, &who.caller.credential)
        .map_err(store_err)?;
    done(
        &AdminKeyAddOutput {
            key: Some(admin_key_info(&key)),
        },
        format!("ok {} {}\n", key.id, key.kind_word()),
    )
}

fn admin_key_revoke(gw: &Gateway, who: &Who, input: &[u8]) -> Result<Option<Done>, ApiError> {
    let inp: AdminKeyRevokeInput = decode(input)?;
    let key = gw
        .auth
        .revoke_admin_key(&inp.credential_id, &who.caller.credential)
        .map_err(store_err)?
        .ok_or_else(|| ApiError::not_found("no such admin key").field("credential_id"))?;
    done(
        &AdminKeyRevokeOutput {
            key: Some(admin_key_info(&key)),
        },
        format!("ok revoked {}\n", key.id),
    )
}

/// `tls rotate` (server and CLI §4.3): the next key becomes current, a new next key is made, the
/// listener presents the new current key to new connections, and the pins come back for identity
/// files (which already carry the old next key's pin as their second one, so they keep working).
///
/// A second rotation inside the window (24 hours by default) is refused unless `--force` is given:
/// clients pinned to the previous key would match neither key (round 20); `input.force` overrides.
fn tls_rotate(gw: &Gateway, who: &Who, input: &[u8]) -> Result<Option<Done>, ApiError> {
    let inp: TlsRotateInput = decode(input)?;
    let tls = gw
        .tls()
        .ok_or_else(|| ApiError::unsupported("this server has no TLS identity to rotate"))?;
    let now = gw.auth.now();
    if let (Some(last), false) = (tls.last_rotated_ms(), inp.force) {
        let window = tls.window().as_millis() as i64;
        let age = now.saturating_sub(last).max(0);
        if age < window {
            let (ago, left) = (age / 60_000, (window - age) / 60_000);
            return Err(ApiError::new(
                ErrorCode::Conflict,
                format!(
                    "the TLS key was rotated {}h{:02}m ago: clients pinned to the previous key will fail; update identity-file pins first",
                    ago / 60,
                    ago % 60
                ),
            )
            .hint(format!(
                "put the two pins of the last rotation in the identity files and AGENT_MEMORY_SERVER_PIN, then run: agent-memory tls rotate --force (or wait {}h{:02}m)",
                left / 60,
                left % 60
            )));
        }
    }
    let pins = tls.rotate().map_err(ApiError::internal)?;
    tls.note_rotated(now);
    gw.auth.audit("tls_rotated", &who.caller.credential, &pins.join(" "));
    let text: String = pins.iter().map(|p| format!("{p}\n")).collect();
    done(&TlsRotateOutput { tls_pins: pins }, text)
}
