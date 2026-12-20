//! A blocking, in-process client for an agent's turn lifecycle.
//!
//! Open one [`Client`] per host session. Use [`Client::context`] for hydration and
//! [`Client::recall`] for additional evidence. Submit the ordered turn with [`Client::capture`]
//! and use [`Client::remember`] for explicit assertions or corrections.
//!
//! The host owns the write journal. Persist each operation's key, input and scope before sending
//! if the write must survive a lost response. Retry an uncertain write with the same key and input
//! in the same server, agent, session and credential scope within the daemon's 24-hour deduplication
//! window. The client shares the transport's device renewal and endpoint failover.

use std::fmt;
use std::time::{Duration, Instant};

use prost::Message;

use crate::client::{self, Reply, Route};
use crate::request::Globals;
use crate::{session, Env};

pub use crate::client::CallError;
pub use agent_memory_proto::v1;

/// A daemon receipt, including the response status, warnings, degradation and revision.
pub struct Response<T> {
    pub meta: v1::ResponseMeta,
    pub data: T,
    /// Public identity and capabilities from the authenticated connection.
    pub server: v1::HelloOutput,
}

impl<T> fmt::Debug for Response<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Response")
            .field("status", &self.meta.status())
            .field("revision", &self.meta.revision)
            .finish_non_exhaustive()
    }
}

/// The daemon's structured refusal and any accompanying response metadata.
pub struct Refusal {
    pub error: v1::Error,
    pub meta: Option<v1::ResponseMeta>,
    pub exit: i32,
}

impl fmt::Debug for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Refusal")
            .field("code", &self.error.code)
            .field("exit", &self.exit)
            .finish_non_exhaustive()
    }
}

/// The outcome of a call that did not produce a successful typed receipt.
pub enum Error {
    InvalidInput {
        field: &'static str,
        message: &'static str,
    },
    Resolve(session::Failure),
    /// A transport interruption can leave a write's outcome uncertain.
    Transport(CallError),
    Refused(Box<Refusal>),
    Protocol(&'static str),
}

impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInput { field, message } => write!(f, "{field} {message}"),
            Self::Resolve(failure) => write!(f, "could not resolve agent session ({})", failure.code),
            Self::Transport(CallError::Offline(_)) => f.write_str("the server was unreachable or the response was interrupted"),
            Self::Transport(CallError::WrongServer(_)) => f.write_str("the server identity differed from the configured identity"),
            Self::Transport(CallError::Protocol(_)) => f.write_str("the AMP connection failed"),
            Self::Refused(refusal) => match v1::ErrorCode::try_from(refusal.error.code) {
                Ok(code) => write!(f, "the daemon refused the call ({})", code.as_str_name()),
                Err(_) => write!(f, "the daemon refused the call (code {})", refusal.error.code),
            },
            Self::Protocol(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for Error {}

/// Time budgets for every call on a [`Client`].
#[derive(Debug, Clone, Copy)]
pub struct ClientOptions {
    /// End-to-end timeout across connection, authentication, operation and transport retries.
    pub timeout: Duration,
    /// Operation budget sent to the daemon as `RequestMeta.deadline_ms`.
    pub deadline_ms: u32,
}

impl Default for ClientOptions {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(5),
            deadline_ms: 2_000,
        }
    }
}

/// An authenticated route and one immutable host conversation scope.
///
/// The client resolves its credential when opened. Open a new client after host token rotation or
/// enrollment changes. Use distinct session IDs for subagents that share an agent credential.
pub struct Client {
    env: Env,
    session: session::Session,
    conversation: v1::Session,
    options: ClientOptions,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client").field("options", &self.options).finish_non_exhaustive()
    }
}

macro_rules! operation {
    ($(#[$doc:meta])* $name:ident, $rpc:literal, $request:ident, $response:ident, $input:ident, $output:ident $(; $key:ident)?) => {
        $(#[$doc])*
        pub fn $name(&self, input: v1::$input $(, $key: &str)?) -> Result<Response<v1::$output>, Error> {
            let request = v1::$request {
                meta: Some(self.request_meta(operation!(@key $($key)?))?),
                input: Some(input),
            };
            let reply = self.call(concat!("agentmemory.v1.AgentMemory/", $rpc), &request.encode_to_vec())?;
            let response = v1::$response::decode(reply.result.response.as_slice())
                .map_err(|_| Error::Protocol("the daemon returned an invalid response envelope"))?;
            finish(reply, response.meta, response.error, response.data)
        }
    };
    (@key) => { None };
    (@key $key:ident) => { Some($key) };
}

impl Client {
    /// Resolve the agent, server and credential using the CLI's agent identity rules.
    ///
    /// Supply the host's session ID and any parent or thread metadata on `conversation`. Use an
    /// enrolled identity or supply the expected server ID through `AGENT_MEMORY_SERVER_ID`. A
    /// supplied `agent` takes precedence over `AGENT_MEMORY_AGENT` for identity resolution.
    pub fn open(env: Env, agent: Option<&str>, conversation: v1::Session, options: ClientOptions) -> Result<Self, Error> {
        if conversation.id.trim().is_empty() {
            return Err(Error::InvalidInput {
                field: "session.id",
                message: "requires a nonempty host session ID",
            });
        }
        if options.timeout.is_zero() || Instant::now().checked_add(options.timeout).is_none() {
            return Err(Error::InvalidInput {
                field: "timeout",
                message: "requires a positive supported duration",
            });
        }
        if options.deadline_ms == 0 {
            return Err(Error::InvalidInput {
                field: "deadline_ms",
                message: "requires a positive operation budget",
            });
        }
        let globals = Globals {
            agent: agent.map(str::to_string),
            ..Default::default()
        };
        let session = session::agent_session(&env, &globals).map_err(Error::Resolve)?;
        if session.server_id.trim().is_empty() {
            return Err(Error::InvalidInput {
                field: "server_id",
                message: "requires an enrolled identity or AGENT_MEMORY_SERVER_ID",
            });
        }
        Ok(Self {
            env,
            session,
            conversation,
            options,
        })
    }

    operation!(
        /// Load the current turn context. A bound user is selected by the host and checked by the daemon.
        ///
        /// Set `if_etag` only when retaining the exact pinned text and rules for this client and
        /// otherwise identical inputs. Reuse those bytes only when the successful response confirms
        /// the tag. Use the new dynamic fields on every turn.
        context,
        "Context",
        ContextRequest,
        ContextResponse,
        ContextInput,
        ContextOutput
    );
    operation!(
        /// Retrieve evidence, keeping its decision, citations, conflicts and response metadata intact.
        recall,
        "Recall",
        RecallRequest,
        RecallResponse,
        RecallInput,
        RecallOutput
    );
    operation!(
        /// Submit source events. Check the returned acceptance of each event and any pending work.
        capture, "Capture", CaptureRequest, CaptureResponse, CaptureInput, CaptureOutput; key
    );
    operation!(
        /// Record an explicit assertion. Supply the previous assertion's ref in `replaces` for a correction.
        remember, "Remember", RememberRequest, RememberResponse, RememberInput, RememberOutput; key
    );
    operation!(
        /// Reconcile an observation, procedure, or relationship update through the configured curator.
        reconcile, "Reconcile", ReconcileRequest, ReconcileResponse, ReconcileInput, ReconcileOutput; key
    );
    operation!(
        /// Retrieve everything known about one person, agent, project, repository or service.
        about,
        "About",
        AboutRequest,
        AboutResponse,
        AboutInput,
        AboutOutput
    );
    operation!(
        /// Record task outcome, lesson, and feedback on recalled memories.
        reflect, "Reflect", ReflectRequest, ReflectResponse, ReflectInput, ReflectOutput; key
    );
    operation!(
        /// Retract one or more wrong or outdated memories.
        forget, "Forget", ForgetRequest, ForgetResponse, ForgetInput, ForgetOutput; key
    );
    operation!(
        /// Check active rules for conflicts before adopting a library, tool or service.
        check,
        "Check",
        CheckRequest,
        CheckResponse,
        CheckInput,
        CheckOutput
    );
    operation!(
        /// Create a touch-triggered watchpoint or a confirmed scheduled commitment.
        watch_add, "WatchAdd", WatchAddRequest, WatchAddResponse, WatchAddInput, WatchAddOutput; key
    );
    operation!(
        /// List visible watchpoints and retain `next_ref` to continue a paginated listing.
        watch_list,
        "WatchList",
        WatchListRequest,
        WatchListResponse,
        WatchListInput,
        WatchListOutput
    );
    operation!(
        /// Acknowledge, defer, complete or cancel a watchpoint. Retain the delivery key for its occurrence.
        watch_done, "WatchDone", WatchDoneRequest, WatchDoneResponse, WatchDoneInput, WatchDoneOutput; key
    );

    fn request_meta(&self, key: Option<&str>) -> Result<v1::RequestMeta, Error> {
        if key.is_some_and(|key| key.trim().is_empty()) {
            return Err(Error::InvalidInput {
                field: "meta.idempotency_key",
                message: "requires a stable nonempty key for writes",
            });
        }
        Ok(v1::RequestMeta {
            agent: self.session.agent_id.clone(),
            session: Some(self.conversation.clone()),
            idempotency_key: key.unwrap_or_default().to_string(),
            deadline_ms: Some(self.options.deadline_ms),
            render: Some(v1::Render::None as i32),
            ..Default::default()
        })
    }

    fn call(&self, method: &str, request: &[u8]) -> Result<Reply, Error> {
        let route = Route {
            env: &self.env,
            server_id: &self.session.server_id,
            targets: &self.session.targets,
            timeout: self.options.timeout,
        };
        client::call_as_agent(&route, &self.session.cred.as_who(), method, request).map_err(Error::Transport)
    }
}

fn finish<T>(reply: Reply, meta: Option<v1::ResponseMeta>, error: Option<v1::Error>, data: Option<T>) -> Result<Response<T>, Error> {
    if let Some(error) = error.or(reply.hello_ok.error) {
        return Err(Error::Refused(Box::new(Refusal {
            error,
            meta,
            exit: reply.result.exit,
        })));
    }
    if reply.result.code != 0 || reply.result.exit != v1::ExitClass::Ok as i32 {
        return Err(Error::Protocol("the failed call lacked a daemon error envelope"));
    }
    let server = reply
        .hello_ok
        .output
        .filter(|hello| {
            hello.role() == v1::Role::Agent && !hello.server_id.is_empty() && hello.agent_id.as_ref().is_some_and(|agent| !agent.is_empty())
        })
        .ok_or(Error::Protocol("the response lacked the authenticated agent identity"))?;
    Ok(Response {
        meta: meta.ok_or(Error::Protocol("the response lacked receipt metadata"))?,
        data: data.ok_or(Error::Protocol("the response lacked operation data"))?,
        server,
    })
}
