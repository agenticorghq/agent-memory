//! V2-ossl: AMP frame over TCP + TLS 1.3 (system OpenSSL). `AGENT_MEMORY_TLS_RESUME=off|on|0rtt`:
//! full handshake, resumption from a session file, or resumption with idempotent reads in 0-RTT.
use amc::{cli, config::Config, frame, tls_ossl};

fn main() {
    let mut t = cli::Trace::start();
    let cmd = cli::parse();
    let req = frame::client_request(cmd.op.method(), cli::request(&cmd), cli::token());
    let conf = Config::load();
    let addr = conf.addr("127.0.0.1:7443");
    let pin = conf
        .pin()
        .unwrap_or_else(|| cli::die("agent-memory.json", "cert_sha256 missing or not 64 hex digits"));
    let resume = tls_ossl::Resume::from_env();
    let cache = tls_ossl::cache_path(conf.server_name());
    let (ctx, fresh) = tls_ossl::context(pin, resume != tls_ossl::Resume::Off).unwrap_or_else(|e| cli::die("tls", e));
    t.mark("args");
    let out = tls_ossl::call(
        &ctx,
        &fresh,
        &addr,
        conf.server_name(),
        &req,
        resume,
        &cache,
        cmd.op.idempotent(),
        &mut t,
    )
    .unwrap_or_else(|e| cli::die(&addr, e));
    let code = cli::finish(&out.result);
    t.mark("print");
    if std::env::var_os("AM_TRACE").is_some() {
        eprintln!("tls resumed={} early={}", out.resumed, out.early_accepted);
    }
    t.done();
    std::process::exit(code)
}
