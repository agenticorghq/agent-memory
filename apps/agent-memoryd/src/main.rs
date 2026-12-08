//! agent-memoryd: the server binary. Everything is in `agent-memory-server`; this is the
//! entry point only (plan §2: main.rs at most 50 lines).
#![forbid(unsafe_code)]

fn main() {
    let code = agent_memory_server::daemon::run(std::env::args_os().skip(1).collect());
    std::process::exit(code);
}
