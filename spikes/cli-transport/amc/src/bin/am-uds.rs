// V1: AMP frame over a Unix socket. Blocking std I/O, no async runtime, no TLS.
use amc::{cli, config, frame};
use std::os::unix::net::UnixStream;

fn main() {
    let mut t = cli::Trace::start();
    let cmd = cli::parse();
    let req = frame::client_request(cmd.op.method(), cli::request(&cmd), cli::token());
    t.mark("args");
    let path = config::socket_path();
    let mut s = UnixStream::connect(&path).unwrap_or_else(|e| cli::die(&path.display().to_string(), e));
    t.mark("connect");
    let res = frame::call(&mut s, &req).unwrap_or_else(|e| cli::die("call", e));
    t.mark("rr");
    let code = cli::finish(&res);
    t.mark("print");
    t.done();
    std::process::exit(code)
}
