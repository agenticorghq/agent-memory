//! agent-memory-cli: the light CLI as a library (server and CLI §2, §4, §7, §10; access §3 to
//! §6). `apps/agent-memory` is a 20-line `main`. No database, no model, no async runtime, no JSON
//! library, no `aws-lc-rs`: the closure is budgeted and a test enforces it.
//!
//! One call is one process: parse the command line from the generated tables (`lexopt`), resolve
//! which agent this is (identity files, never a guess), connect (a Unix socket, or TLS 1.3 with
//! the server's key pinned), write the preface, `Hello` and `Call` in one write, print what the
//! server rendered. A write made while the server is offline is spooled and replayed later.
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
pub mod request;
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
