//! Opt-in standalone HTTPS / loopback-HTTP Streamable HTTP MCP listener for `agent-memoryd`.
//!
//! Runs on its own dedicated listener (off by default, completely decoupled from the AMP v1
//! socket), using blocking `std::net` + `rustls` (zero async runtime, zero new crates).
//! Plaintext HTTP (`tls = false`) is fail-closed limited to loopback (`127.0.0.1` / `::1`) for
//! reverse-proxy termination (Caddy, Tailscale Serve, nginx).

pub mod keys;
pub mod protocol;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::json;

use crate::gateway::Gateway;
use crate::http::{self, Cors, HttpConfig, HttpListener, Request, Response};
use crate::identity::TlsKey;

use protocol::{authenticate, handle_jsonrpc, oauth_protected_resource_json, AuthOutcome, McpSessions, SessionErr};

/// The configuration table of the door, and its thread names.
const TABLE: &str = "mcp_http";
const METHODS: &str = "POST, DELETE, OPTIONS";

/// Configuration for the standalone Streamable HTTP MCP listener.
#[derive(Debug, Clone)]
pub struct McpHttpConfig {
    pub listen: SocketAddr,
    /// Present direct TLS (`rustls`). Setting `false` is permitted ONLY on loopback addresses.
    pub tls: bool,
    /// Optional PEM certificate chain (e.g. `tailscale cert` / Let's Encrypt fullchain).
    pub tls_cert: Option<PathBuf>,
    /// Optional PEM private key matching `tls_cert`.
    pub tls_key: Option<PathBuf>,
    /// Explicit CORS / DNS-rebinding allowed `Origin` values (exact string match).
    pub allowed_origins: Vec<String>,
    /// Public HTTPS origin (e.g. `https://memory.example.com`) for RFC 9728 metadata.
    pub public_url: Option<String>,
    /// Optional OAuth 2.1 issuer URL for RFC 9728 `/.well-known/oauth-protected-resource`.
    pub oauth_issuer: Option<String>,
    /// Maximum concurrent TCP connections handled by the MCP HTTP listener.
    pub max_connections: usize,
}

impl McpHttpConfig {
    /// Parses `[mcp_http]` from `config.toml`; returns `Ok(None)` when `mcp_http.listen` is unset or `"off"`.
    pub fn from_file(file: &crate::config_file::FileConfig) -> Result<Option<Self>, String> {
        Ok(HttpConfig::from_file(file, TABLE)?.map(|h| Self {
            listen: h.listen,
            tls: h.tls,
            tls_cert: h.tls_cert,
            tls_key: h.tls_key,
            allowed_origins: h.allowed_origins,
            public_url: file.str("mcp_http.public_url").map(str::to_string),
            oauth_issuer: file.str("mcp_http.oauth_issuer").map(str::to_string),
            max_connections: h.max_connections,
        }))
    }

    /// Fail-closed validation: plaintext HTTP is strictly restricted to loopback binds.
    pub fn validate(&self) -> Result<(), String> {
        self.http().validate(TABLE)
    }

    fn http(&self) -> HttpConfig {
        HttpConfig {
            listen: self.listen,
            tls: self.tls,
            tls_cert: self.tls_cert.clone(),
            tls_key: self.tls_key.clone(),
            allowed_origins: self.allowed_origins.clone(),
            max_connections: self.max_connections,
        }
    }
}

struct SharedMcp {
    gateway: Arc<Gateway>,
    cfg: McpHttpConfig,
    keys: keys::McpKeyStore,
    sessions: McpSessions,
}

/// Starts the standalone Streamable HTTP MCP listener.
pub fn start(gateway: Arc<Gateway>, cfg: McpHttpConfig, keys_path: PathBuf, fallback_key: &TlsKey) -> Result<HttpListener, String> {
    let bound = http::bind(TABLE, cfg.http(), fallback_key)?;
    let shared = SharedMcp {
        gateway,
        cfg,
        keys: keys::McpKeyStore::open(keys_path),
        sessions: McpSessions::default(),
    };
    let cors = Cors {
        own_page: false,
        methods: METHODS,
        headers: "Authorization, Content-Type, Accept, mcp-session-id, mcp-protocol-version",
        expose: "mcp-session-id, mcp-protocol-version",
    };
    bound.serve(cors, Box::new(move |req, source| shared.respond(req, source)))
}

impl SharedMcp {
    fn respond(&self, req: &Request, source: &str) -> Response {
        let oauth = self.cfg.public_url.as_deref().zip(self.cfg.oauth_issuer.as_deref());
        match (req.method.as_str(), req.path.as_str()) {
            ("GET", "/healthz") => return Response::json(200, &json!({"ok": true, "protocol": "mcp-streamable-http"})),
            ("GET", "/.well-known/oauth-protected-resource") => {
                return match oauth {
                    Some((url, issuer)) => Response::body(200, "application/json", oauth_protected_resource_json(url, issuer)),
                    None => Response::json(404, &json!({"error": "not_configured"})),
                }
            }
            ("POST" | "DELETE", "/mcp") => {}
            (_, "/mcp") => {
                return Response::error(
                    405,
                    "method_not_allowed",
                    "use POST /mcp for JSON-RPC requests or DELETE /mcp to close a session",
                )
                .with("Allow", METHODS)
            }
            _ => return Response::json(404, &json!({"error": "not_found"})),
        }

        // A bearer token or a revocable MCP API key.
        let auth = match authenticate(&self.gateway, &self.keys, req.header("authorization")) {
            AuthOutcome::Ok(a) => a,
            AuthOutcome::Unauthorized(why) => {
                let resource = oauth.map_or(String::new(), |(url, _)| {
                    let url = url.trim_end_matches('/');
                    format!(", resource_metadata=\"{url}/.well-known/oauth-protected-resource\"")
                });
                return Response::error(401, "unauthorized", why)
                    .with("WWW-Authenticate", format!("Bearer realm=\"agent-memory\"{resource}"));
            }
            AuthOutcome::Forbidden(why) => return Response::error(403, "forbidden", why),
        };
        let session = req.header("mcp-session-id").filter(|s| !s.is_empty());

        if req.method == "DELETE" {
            let Some(sid) = session else {
                return Response::json(400, &json!({"error": "missing_session_id"}));
            };
            return match self.sessions.delete(sid, &auth) {
                Ok(()) => Response::empty(204),
                Err(SessionErr::NotFound) => Response::json(404, &json!({"error": "session_not_found"})),
                Err(SessionErr::Forbidden) => Response::json(403, &json!({"error": "session_forbidden"})),
            };
        }
        if !req.is_json() {
            return Response::error(415, "unsupported_media_type", "Content-Type must be application/json");
        }

        let version = req.header("mcp-protocol-version");
        let outcome = handle_jsonrpc(&self.gateway, &self.sessions, &auth, source, session, version, &req.body);
        let accept = req.header("accept").unwrap_or("application/json").to_ascii_lowercase();
        let wants_sse = accept.contains("text/event-stream") && !accept.contains("application/json") && !accept.contains("*/*");
        let response = match outcome.body {
            Some(body) if wants_sse && outcome.status == 200 => {
                Response::body(200, "text/event-stream", format!("event: message\ndata: {body}\n\n"))
            }
            Some(body) => Response::body(outcome.status, "application/json", body),
            None => Response::empty(outcome.status),
        }
        .with("mcp-protocol-version", outcome.protocol_version)
        .with("Cache-Control", "no-store");
        match outcome.new_session_id.or(session.map(str::to_string)) {
            Some(sid) => response.with("mcp-session-id", sid),
            None => response,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negotiate_version_handles_all_supported_mcp_versions() {
        for &v in protocol::SUPPORTED_VERSIONS {
            assert_eq!(protocol::negotiate_version(Some(v)), v);
        }
        assert_eq!(protocol::negotiate_version(Some("1999-01-01")), protocol::DEFAULT_VERSION);
        assert_eq!(protocol::negotiate_version(None), protocol::DEFAULT_VERSION);
    }
}
