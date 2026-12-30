//! One-shot `agent-memoryd <op>` (server and CLI §2, §6.2): an operation word that is not one of
//! the daemon's own commands goes to the running server over its Unix socket, signed with the owner
//! admin key `init` wrote (`0600`, in the user's configuration directory), and prints what the
//! light CLI prints. The request building, the call and the rendering are the CLI's own; this
//! only says which socket and refuses to be anything but a client: no server running is an error
//! (exit 1), never a reason to open the stores or to start one, and a write is never spooled.

use agent_memory_cli::{Env, Io};

use crate::layout::{Layout, Settings};

/// Aims `env` at the socket the data root's server listens on, unless `AGENT_MEMORY_SERVER`
/// already says where the server is.
pub fn point_at_server(env: &mut Env, data_root: &std::path::Path) {
    if env.var("AGENT_MEMORY_SERVER").is_some() {
        return;
    }
    if let Ok(settings) = Settings::load(&Layout::new(data_root)) {
        env.default_socket = settings.socket_path();
    }
}

/// Forwards the command line `args` (an operation: `remember ...`, `agent list`); returns the
/// exit code: 0 ok, 1 refused or failed (no server running included), 2 not an operation.
pub fn forward(env: &Env, args: Vec<String>, io: &mut Io) -> i32 {
    if agent_memory_cli::commands::operation_of(&args).is_none() {
        let word = args.first().map_or("", String::as_str);
        io.warn(&format!(
            "agent-memoryd: unknown command {word:?}\ntry: agent-memoryd --help (commands), agent-memoryd schema all (operations)\n"
        ));
        return 2;
    }
    agent_memory_cli::commands::run_forwarded(env, args, io)
}
