//! agent-memory-server: `agent-memoryd` as a library (server and CLI §3 to §6). Threads and
//! blocking I/O, no async runtime: a reader and a writer thread per connection, a worker pool for
//! calls, a background pipeline thread. The Unix socket and the TLS listener (TLS 1.3, `rustls`
//! with `ring`, ALPN `amp/1`) carry the same AMP frames through the same connection state machine;
//! every operation but the server layer's own (`hello`, `schema`, enrollment, `whoami`, tokens)
//! goes through `Engine::handle`.
#![forbid(unsafe_code)]

pub mod admin_api;
pub mod admin_export;
pub mod admin_import;
pub mod admit;
pub mod auth;
pub mod config_file;
pub mod conn;
pub mod daemon;
pub mod dogfood;
pub mod export_json;
pub mod extract_worker;
pub mod fleet;
pub mod gateway;
pub mod hooks;
pub mod http;
pub mod identity;
pub mod init;
pub mod inproc;
pub mod inspect_http;
pub mod layout;
pub mod listener;
pub mod mcp_http;
pub mod model;
pub mod oneshot;
pub mod ops;
pub mod pipeline;
pub mod pool;
#[cfg(feature = "embed")]
pub mod rerank_loader;
pub mod review_worker;
pub mod runtime;
pub mod setup;
pub mod sweep;
pub mod tls_io;
pub mod util;

pub use conn::Limits;
pub use gateway::{ConnInfo, Credential, Gateway, Payload, ServerInfo, Transport};
pub use inspect_http::InspectHttpConfig;
pub use layout::{Layout, Settings};
pub use mcp_http::McpHttpConfig;
pub use runtime::{start, BackendChoice, Running, ServeConfig};

/// Opens a private (`0600`), unlinked (`nlink == 0`) scratch file via `agent-memory-platform`.
pub fn open_anonymous_temp(dir: &std::path::Path) -> std::io::Result<std::fs::File> {
    agent_memory_platform::open_anonymous_temp(dir)
}
