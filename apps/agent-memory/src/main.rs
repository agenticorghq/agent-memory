//! agent-memory: the light CLI binary. Everything is in `agent-memory-cli`; this is the entry
//! point only (plan §2: main.rs at most 50 lines).
#![forbid(unsafe_code)]

use agent_memory_cli::{Env, Io};

fn main() {
    let env = Env::from_process();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (mut out, mut err, mut input) = (std::io::stdout(), std::io::stderr(), std::io::stdin());
    let mut io = Io {
        out: &mut out,
        err: &mut err,
        input: &mut input,
    };
    let code = agent_memory_cli::run(&env, args, &mut io);
    std::process::exit(code);
}
