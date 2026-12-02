//! V4: AMP frame over plain TCP. A lower bound only: agent-memoryd has no plaintext TCP listener.
use amc::{cli, config::Config, frame};
use std::net::TcpStream;

fn main() {
    let mut t = cli::Trace::start();
    let cmd = cli::parse();
    let req = frame::client_request(cmd.op.method(), cli::request(&cmd), cli::token());
    let addr = Config::load().addr("127.0.0.1:7400");
    t.mark("args");
    let mut s = TcpStream::connect(&addr).unwrap_or_else(|e| cli::die(&addr, e));
    let _ = s.set_nodelay(true);
    t.mark("connect");
    let res = frame::call(&mut s, &req).unwrap_or_else(|e| cli::die("call", e));
    t.mark("rr");
    let code = cli::finish(&res);
    t.mark("print");
    t.done();
    std::process::exit(code)
}
