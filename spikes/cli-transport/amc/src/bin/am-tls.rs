// V2: AMP frame over TCP + TLS 1.3 (rustls, ring), blocking I/O, pinned server certificate.
// Every process does a full handshake: rustls cannot persist a ticket across processes.
use amc::{cli, config::Config, frame, tls_rustls};
use std::sync::Arc;

fn main() {
    let mut t = cli::Trace::start();
    let cmd = cli::parse();
    let req = frame::client_request(cmd.op.method(), cli::request(&cmd), cli::token());
    let conf = Config::load();
    let addr = conf.addr("127.0.0.1:7443");
    let pin = conf
        .pin()
        .unwrap_or_else(|| cli::die("agent-memory.json", "cert_sha256 missing or not 64 hex digits"));
    let tls = Arc::new(tls_rustls::client_config(pin, None));
    t.mark("args");
    let out = tls_rustls::call(&tls, &addr, conf.server_name(), &req, false, &mut t).unwrap_or_else(|e| cli::die(&addr, e));
    let code = cli::finish(&out.result);
    t.mark("print");
    t.done();
    std::process::exit(code)
}
