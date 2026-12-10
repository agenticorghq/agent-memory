//! agent-memory-core: the engine (synchronous). One dispatcher entry ([`Engine::handle`]) for
//! every door; the model; the storage port (a backend implements it); the runtime (store manager,
//! writer lanes with group commit); the live pipeline with its testkit control; redaction,
//! sanitization and the memory-fence renderer as single choke-points.
//!
//! Milestone E0 built the contract path and the write side (`agent create|list|show`, `remember`,
//! `get`, `list`, `forget`, `rule add|list|retract`, `revise`); E1a the stages, the embedder and
//! the resident code index; E1b the read paths: `recall` (lexical with the frequent-term shape,
//! vector, graph spreading, fusion, packing, the memory fence), `about`, `relations`, `check`
//! and `context`. Every other operation is authorized like the rest and answers `unsupported`.
// The core's only `unsafe` is the run-time-selected popcount scan (runtime::codes::popcount),
// allowed there alone and listed in .github/unsafe.allow; everything else is denied.
#![deny(unsafe_code)]

pub mod appraisal;
pub mod config;
pub mod credentials;
pub mod dispatch;
pub mod engine;
pub mod error;
pub mod forget_person;
pub mod identity;
#[cfg(feature = "extraction")]
pub mod ingest;
pub mod model;
pub mod pipeline;
pub mod ports;
pub mod read;
pub mod redact;
pub mod render;
pub mod runtime;
pub mod sanitize;
pub mod storage;
pub mod text;
pub mod workspace;
pub mod write;

pub use agent_memory_proto as proto;
pub use dispatch::{Caller, CallerRole, Reply};
pub use engine::{Engine, EngineConfig};
pub use error::ApiError;
