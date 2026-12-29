//! The light CLI and typed Rust client for the authenticated Agent Memory daemon.
//!
//! Both clients share credential resolution and AMP transport over Unix sockets and pinned TLS.
//! The CLI parses commands, prints daemon-rendered output and can spool eligible offline writes.
//! The [SDK](sdk) makes blocking calls with typed requests and responses for one host session.
#![forbid(unsafe_code)]

pub mod account;
pub mod agent_admin;
pub mod agent_move;
pub mod client;
pub mod commands;
mod enroll;
pub mod env;
pub mod help;
pub mod hook;
pub mod identity;
pub mod json;
pub mod keys;
pub mod mcp;
pub mod mcp_forget;
pub mod request;
pub mod sdk;
pub mod session;
mod source_flag;
pub mod spool;
pub mod tables;
pub mod transport;
pub mod util;

pub use env::{Env, Io};

/// Runs the command line `args` (without the program name) and returns the exit code: 0 ok,
/// 1 refused or failed, 2 unusable command line.
pub fn run(env: &Env, args: Vec<String>, io: &mut Io) -> i32 {
    commands::run(env, args, io)
}
