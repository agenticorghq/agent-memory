//! Enrollment of this machine's key and `admin key add`: the commands that talk to the server
//! before (or to set up) a credential (access §6.3, §6.5).

use std::time::{Duration, Instant};

use agent_memory_proto::proof;
use agent_memory_proto::v1::{self, KeyProtection, Render};
use prost::Message;

use crate::account::{call_failure, device_name, error_failure, platform, typed_call, RawResp};
use crate::client::{self, Route};
use crate::commands::{print_failure, route, usage_error, with_env_defaults};
use crate::env::{Env, Io};
use crate::keys;
use crate::request::{self, MetaParts, Usage};
use crate::session::{self, Cred, Failure, Session};
use crate::tables::by_cli;

const ENROLL_WAIT: Duration = Duration::from_secs(600);

/// The metadata of a call that needs none (`render: none`, no agent).
fn bare_meta() -> MetaParts<'static> {
    MetaParts {
        thread: Default::default(),
        agent: "",
        render: Render::None,
        idempotency_key: None,
        session: None,
        parent_session: None,
        subagent: None,
        model: None,
        trajectory: None,
        workspace: None,
        dry_run: false,
        deadline_ms: None,
        act_as: None,
        content_trust: None,
    }
}

fn decode_data<O: Message + Default>(r: &v1::Result) -> Result<O, Failure> {
    let raw = RawResp::decode(r.response.as_slice()).map_err(|e| Failure::new("unavailable", e.to_string(), ""))?;
    if let Some(e) = raw.error {
        return Err(error_failure(&e));
    }
    O::decode(raw.data.unwrap_or_default().as_slice()).map_err(|e| Failure::new("unavailable", e.to_string(), ""))
}

/// What the owner's self-approval got as far as.
struct SelfApproval {
    server_id: String,
    started: v1::EnrollStartOutput,
    /// The poll that followed the approval, when the approval succeeded.
    polled: Option<v1::EnrollPollOutput>,
}

/// Access §6.3, round 18: when this machine holds an admin key the server knows as its owner key,
/// the CLI approves its own request: `enroll start`, `enrollment approve` with an admin token from
/// the key, `enroll poll`, on one connection (the server audits it as `enroll_auto` with the key's
/// id). `None`: no key here, or the server did not accept it; the request then waits for an admin.
fn self_approve(
    env: &Env,
    s: &Session,
    start_input: &v1::EnrollStartInput,
    key: &agent_memory_platform::signer::Signer,
) -> Option<Result<SelfApproval, Failure>> {
    let (server_id, cred_id, admin) = keys::owner_admin_key(env, &s.server_id)?;
    let route = Route {
        env,
        server_id: &server_id,
        targets: &s.targets,
        timeout: crate::commands::CALL_TIMEOUT,
    };
    let who = client::Who::Admin {
        credential_id: &cred_id,
        key: &admin,
    };
    let start_req = request::encode_request(&bare_meta(), &start_input.encode_to_vec());
    let start_method = by_cli("enroll start").map(|o| o.path()).unwrap_or_default();
    let approve_method = by_cli("enrollment approve").map(|o| o.path()).unwrap_or_default();
    let poll_method = by_cli("enroll poll").map(|o| o.path()).unwrap_or_default();
    let results: std::cell::RefCell<Vec<v1::Result>> = std::cell::RefCell::new(Vec::new());
    let mut next = |r: &v1::Result| -> Option<(String, Vec<u8>)> {
        let n = {
            let mut all = results.borrow_mut();
            all.push(r.clone());
            all.len()
        };
        match n {
            1 => {
                let started: v1::EnrollStartOutput = decode_data(r).ok()?;
                let input = v1::EnrollmentApproveInput {
                    user_code: started.user_code.clone(),
                };
                Some((
                    approve_method.clone(),
                    request::encode_request(&bare_meta(), &input.encode_to_vec()),
                ))
            }
            2 => {
                // The approval was refused (the key is not this server's, or was revoked): stop.
                if r.code != 0 {
                    return None;
                }
                let started: v1::EnrollStartOutput = decode_data(&results.borrow()[0]).ok()?;
                let message = proof::enroll_bytes(&started.enrollment_id, &started.nonce);
                let signature = key.sign(&message).ok()?;
                let input = v1::EnrollPollInput {
                    enrollment_id: started.enrollment_id,
                    signature: signature.to_vec(),
                };
                Some((poll_method.clone(), request::encode_request(&bare_meta(), &input.encode_to_vec())))
            }
            _ => None,
        }
    };
    let reply = match client::call_chain(&route, &who, (&start_method, &start_req), &mut next) {
        Ok(r) => r,
        // Offline or a wrong server: the plain path reports it.
        Err(_) => return None,
    };
    let all = results.borrow().clone();
    let first = all.first()?;
    let started: v1::EnrollStartOutput = match decode_data(first) {
        Ok(o) => o,
        Err(f) => return Some(Err(f)),
    };
    let polled = (all.len() == 3)
        .then(|| decode_data::<v1::EnrollPollOutput>(&all[2]).ok())
        .flatten();
    Some(Ok(SelfApproval {
        server_id: reply.server_id().to_string(),
        started,
        polled,
    }))
}

/// The enrollment of this machine's key: the owner's self-approval when this machine holds the
/// owner admin key, else `enroll start`; then `enroll poll` signed with the key until the server
/// approves (an admin approves the printed code), is refused or the code expires. Returns the
/// device id and the identity the server issued.
pub(crate) fn enroll(
    env: &Env,
    io: &mut Io,
    s: &Session,
    g: &request::Globals,
    key: &agent_memory_platform::signer::Signer,
    target: v1::enroll_start_input::Target,
    no_wait: bool,
) -> Result<(String, String, v1::AgentIdentity), Failure> {
    let spki =
        proof::spki_from_point(&key.public_point()).ok_or_else(|| Failure::new("internal", "the key's public point is malformed", ""))?;
    let start_input = v1::EnrollStartInput {
        device_name: device_name(env),
        platform: platform().into(),
        public_key: spki,
        protection: if key.hardware() { KeyProtection::Tpm } else { KeyProtection::File } as i32,
        fido2_credential: None,
        target: Some(target),
    };
    let approved = |out: v1::EnrollPollOutput, server_id: String| -> Result<(String, String, v1::AgentIdentity), Failure> {
        let device = out
            .device_id
            .ok_or_else(|| Failure::new("internal", "approved without a device id", ""))?;
        let identity = out
            .identity
            .ok_or_else(|| Failure::new("internal", "approved without an identity", ""))?;
        Ok((server_id, device, identity))
    };
    let (server_id, started) = match self_approve(env, s, &start_input, key) {
        Some(Ok(a)) => {
            if let Some(out) = a.polled.filter(|p| p.state == "approved") {
                return approved(out, a.server_id);
            }
            (a.server_id, a.started)
        }
        Some(Err(f)) => return Err(f),
        None => {
            // The first contact is anonymous: the server's id comes back in its `HelloOk`.
            let method = by_cli("enroll start").map(|o| o.path()).unwrap_or_default();
            let req = request::encode_request(&bare_meta(), &start_input.encode_to_vec());
            let reply = client::call(&route(env, s, g), &Cred::Anonymous.as_who(), &method, &req, None).map_err(call_failure)?;
            let started: v1::EnrollStartOutput = decode_data(&reply.result)?;
            (reply.server_id().to_string(), started)
        }
    };
    let mut printed = false;
    let deadline = Instant::now() + ENROLL_WAIT;
    loop {
        let message = proof::enroll_bytes(&started.enrollment_id, &started.nonce);
        let signature = key.sign(&message).map_err(|e| Failure::new("internal", e.to_string(), ""))?;
        let poll_input = v1::EnrollPollInput {
            enrollment_id: started.enrollment_id.clone(),
            signature: signature.to_vec(),
        };
        let req = request::encode_request(&bare_meta(), &poll_input.encode_to_vec());
        let method = by_cli("enroll poll").map(|o| o.path()).unwrap_or_default();
        let reply = client::call(&route(env, s, g), &Cred::Anonymous.as_who(), &method, &req, None).map_err(call_failure)?;
        let out: v1::EnrollPollOutput = decode_data(&reply.result)?;
        match out.state.as_str() {
            "approved" => return approved(out, server_id),
            "denied" => {
                return Err(Failure::new(
                    "forbidden",
                    "the admin denied this enrollment",
                    "ask the admin why, then run the command again",
                ))
            }
            "expired" => {
                return Err(Failure::new(
                    "unauthenticated",
                    "the enrollment code expired before it was approved",
                    "run the command again",
                ))
            }
            _ => {}
        }
        if !printed {
            io.say(&format!("approval needed: {}\n", started.approve_hint));
            printed = true;
        }
        if no_wait || Instant::now() >= deadline {
            return Err(Failure::new(
                "unauthenticated",
                "this machine is not enrolled yet: waiting for the admin's approval",
                format!("{}; then run: agent-memory login", started.approve_hint),
            ));
        }
        std::thread::sleep(Duration::from_secs(u64::from(started.interval_s.max(1))));
    }
}

/// `agent-memory admin key add --kind owner|service [--name <label>] [--out <file>]` (access §6.5):
/// makes the key pair here, registers its public half with an admin call, and keeps the private
/// half in a `0600` key file: an owner key under the keys directory (named by its id), a service
/// key at `--out` (with its id next to it in `<file>.id`).
pub fn admin_key_add(env: &Env, io: &mut Io, args: &[String]) -> i32 {
    let (mut kind, mut name, mut out): (Option<String>, Option<String>, Option<String>) = (None, None, None);
    let mut rest: Vec<String> = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let (flag, inline) = match a.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f, Some(v.to_string())),
            _ => (a.as_str(), None),
        };
        match flag {
            "--kind" | "--name" | "--out" => {
                let Some(v) = inline.or_else(|| it.next().cloned()) else {
                    return usage_error(io, &format!("{flag} needs a value"));
                };
                match flag {
                    "--kind" => kind = Some(v),
                    "--name" => name = Some(v),
                    _ => out = Some(v),
                }
            }
            _ => rest.push(a.clone()),
        }
    }
    let kind_value = match kind.as_deref() {
        Some("owner") => v1::AdminKeyKind::Owner,
        Some("service") => v1::AdminKeyKind::Service,
        _ => return usage_error(io, "admin key add needs --kind owner|service"),
    };
    if kind_value == v1::AdminKeyKind::Service && out.is_none() {
        return usage_error(io, "a service key needs --out <file>: where the host keeps it");
    }
    let mut parsed = match request::parse(None, 3, &rest) {
        Ok(p) => p,
        Err(Usage(m)) => return usage_error(io, &m),
    };
    with_env_defaults(env, &mut parsed.globals);
    let g = parsed.globals.clone();
    let s = match session::admin_session(env, &g) {
        Ok(s) => s,
        Err(f) => return print_failure(io, g.json, &f),
    };
    let tag = crate::util::ulid(env.now_ms());
    let (pending, point) = match keys::create_pending(env, &tag) {
        Ok(p) => p,
        Err(e) => return print_failure(io, g.json, &Failure::new("internal", e, "")),
    };
    let Some(spki) = proof::spki_from_point(&point) else {
        return print_failure(io, g.json, &Failure::new("internal", "the key's public point is malformed", ""));
    };
    let input = v1::AdminKeyAddInput {
        kind: kind_value as i32,
        name: name.unwrap_or_else(|| kind.clone().unwrap_or_default()),
        public_key: spki,
        fido2_credential: None,
    };
    let method = by_cli("admin key add").map(|o| o.path()).unwrap_or_default();
    let added: v1::AdminKeyAddOutput = match typed_call(env, &s, &g, &method, &input) {
        Ok(Ok(o)) => o,
        Ok(Err(e)) => {
            let _ = std::fs::remove_file(&pending);
            return print_failure(io, g.json, &error_failure(&e));
        }
        Err(e) => {
            let _ = std::fs::remove_file(&pending);
            return print_failure(io, g.json, &call_failure(e));
        }
    };
    let id = added.key.map(|k| k.credential_id).unwrap_or_default();
    let dest = match &out {
        Some(p) => std::path::PathBuf::from(p),
        None => keys::admin_key_path(env, &s.server_id, &id),
    };
    let moved = (|| -> Result<(), String> {
        let bytes = agent_memory_platform::fs::read_private(&pending, 4096).map_err(|e| e.to_string())?;
        if let Some(dir) = dest.parent() {
            agent_memory_platform::fs::ensure_private_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        agent_memory_platform::fs::write_private_atomic(&dest, &bytes, false).map_err(|e| format!("{}: {e}", dest.display()))?;
        let _ = std::fs::remove_file(&pending);
        if out.is_some() {
            let mut side = dest.as_os_str().to_os_string();
            side.push(".id");
            agent_memory_platform::fs::write_private_atomic(std::path::Path::new(&side), format!("{id}\n").as_bytes(), true)
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    })();
    if let Err(e) = moved {
        return print_failure(
            io,
            g.json,
            &Failure::new(
                "internal",
                e,
                format!("the server registered {id}; revoke it with: agent-memory admin key revoke {id}"),
            ),
        );
    }
    io.say(&format!("ok {id} {} (key file {})\n", kind.unwrap_or_default(), dest.display()));
    0
}
