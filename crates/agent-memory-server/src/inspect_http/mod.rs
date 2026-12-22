//! The inspector (v2.2): an opt-in HTTP door for people looking at agents' memory, and the page
//! that uses it. Off by default (`[inspect_http] listen`), on its own listener.
//!
//! Every `/api/inspect/*` call carries a bearer credential or the page's cookie session
//! ([`session`]). An admin sees every bank; an agent's token or `amk_` key sees its own and gets
//! `403` for any other name, whether or not that bank exists. Everything goes through the
//! [`Gateway`] or the engine's read model, never to a store's file, and looking leaves no trace
//! in what agents recall or in the metrics.
//!
//! | Route | Answers |
//! | --- | --- |
//! | `GET overview?since=1h&agent=&cursor=&banks=0` | banks with counts, metrics, usage, model states |
//! | `GET agents/{id}/memories?kind=&status=&q=&entity=&as_of=&limit=&cursor=` | a page of memories |
//! | `GET agents/{id}/graph?limit=` | entities and what ties them |
//! | `GET agents/{id}/entities/{ref}` | one entity's dossier (`about`) |
//! | `GET agents/{id}/memories/{ref}/trace` | source turns, belief chain, rivals |
//! | `POST agents/{id}/recall` | what the agent would be told |
//! | `POST agents/{id}/actions` | `pin`, `unpin`, `reflect`, `forget` |
//! | `POST login`, `POST logout`, `GET session` | the page's session |

mod api;
mod assets;
pub mod session;
#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::Arc;

use crate::config_file::FileConfig;
use crate::gateway::Gateway;
use crate::http::{self, Cors, HttpConfig, HttpListener, Request, Response};
use crate::identity::TlsKey;
use crate::mcp_http::keys::McpKeyStore;

/// The configuration table of the door, and its thread names.
pub const TABLE: &str = "inspect_http";

#[derive(Debug, Clone)]
pub struct InspectHttpConfig {
    pub http: HttpConfig,
    /// The built page (`apps/memory-ui/dist`); without it the door serves the API alone.
    pub static_dir: Option<PathBuf>,
    /// The address people open, when it is not the one listened on; `ui login` prints it.
    pub public_url: Option<String>,
}

impl InspectHttpConfig {
    pub fn from_file(file: &FileConfig) -> Result<Option<Self>, String> {
        let static_dir = file.path("inspect_http.static_dir");
        let public_url = file.str("inspect_http.public_url").map(|u| u.trim_end_matches('/').to_string());
        Ok(HttpConfig::from_file(file, TABLE)?.map(|http| Self {
            http,
            static_dir,
            public_url,
        }))
    }
}

struct Inspect {
    gateway: Arc<Gateway>,
    keys: McpKeyStore,
    assets: Option<assets::Assets>,
    tls: bool,
}

/// Starts the inspector's listener.
pub fn start(gateway: Arc<Gateway>, cfg: InspectHttpConfig, keys: PathBuf, fallback: &TlsKey) -> Result<HttpListener, String> {
    let assets = cfg.static_dir.as_deref().map(assets::Assets::open).transpose()?;
    let tls = cfg.http.tls;
    let bound = http::bind(TABLE, cfg.http, fallback)?;
    gateway.ui().set_url(cfg.public_url.unwrap_or_else(|| bound.base_url()));
    let door = Inspect {
        gateway,
        keys: McpKeyStore::open(keys),
        assets,
        tls,
    };
    let cors = Cors {
        own_page: true,
        methods: "GET, POST, OPTIONS",
        headers: "Authorization, Content-Type",
        expose: "",
    };
    bound.serve(cors, Box::new(move |req, source| door.respond(req, source)))
}

impl Inspect {
    fn respond(&self, req: &Request, source: &str) -> Response {
        let response = match req.path.strip_prefix("/api/") {
            Some(route) => match route.strip_prefix("inspect/") {
                Some(route) => self.api(req, route, source).unwrap_or_else(|refusal| refusal),
                None => Response::error(404, "not_found", "no such endpoint"),
            }
            .with("Cache-Control", "no-store"),
            None if req.path == "/healthz" => Response::json(200, &serde_json::json!({"ok": true, "service": TABLE})),
            None => match &self.assets {
                Some(assets) if matches!(req.method.as_str(), "GET" | "HEAD") => assets.serve(&req.path),
                _ => Response::error(404, "not_found", "no page is configured: set inspect_http.static_dir"),
            },
        };
        response
            .with("X-Content-Type-Options", "nosniff")
            .with("Referrer-Policy", "no-referrer")
    }
}
