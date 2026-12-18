//! Extraction (ingestion §7, §10): the worker protocol, the prompt input, the validator and
//! apply. The engine never calls a model; workers do (`agent-memory-extract`).

pub mod apply;
mod grounding;
pub mod input;
mod lease_guard;
pub mod projection;
pub mod projection_rules;
pub mod reflection;
pub mod schema;
pub mod validate;
pub mod worker;

#[cfg(test)]
mod tests;
