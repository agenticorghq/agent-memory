//! Spike S-5 (Linux): keystore backends for the light CLI, one per cargo feature.
//!
//! Every `lc-*` binary is the S-1 light CLI (`amc`, AMP frame over TLS 1.3 with rustls + ring)
//! plus one keystore; its keystore subcommands (`ks-*`, `kr-*`, `ss-*`, `tpm-*`) are handled by
//! [`dispatch`] before the CLI's own argument parsing. The `ks-*` binaries are the same keystore code
//! without the CLI, i.e. what a helper binary would be.

use std::io::Write;
use std::time::Instant;

#[cfg(feature = "file")]
pub mod filekeys;
#[cfg(any(feature = "keyring", feature = "keyring-crate"))]
pub mod keyring;
#[cfg(any(feature = "ss-zbus", feature = "ss-dbus", feature = "ss-raw"))]
pub mod ss;
#[cfg(feature = "ss-raw")]
pub mod dbus_raw;
#[cfg(feature = "tpm")]
pub mod tpm;

/// Phase trace, same line format as S-1 (`trace main=<us> <phase>=<us>... end=<us>`), on stderr
/// when `AM_TRACE` is set. `AM_T0` (wall clock ns at spawn) gives exec→main.
pub struct Trace {
    on: bool,
    start: Instant,
    main_us: i64,
    marks: Vec<(&'static str, Instant)>,
}

impl Trace {
    pub fn start() -> Trace {
        let start = Instant::now();
        let on = std::env::var_os("AM_TRACE").is_some();
        let main_us = match std::env::var("AM_T0").ok().and_then(|v| v.parse::<i64>().ok()) {
            Some(t0) if on => (unix_ns() - t0) / 1000,
            _ => 0,
        };
        Trace { on, start, main_us, marks: Vec::with_capacity(8) }
    }
    pub fn mark(&mut self, phase: &'static str) {
        if self.on {
            self.marks.push((phase, Instant::now()));
        }
    }
    pub fn done(&self) {
        if !self.on {
            return;
        }
        let mut line = format!("trace main={}", self.main_us);
        let mut prev = self.start;
        for (phase, t) in &self.marks {
            line += &format!(" {phase}={}", (*t - prev).as_micros());
            prev = *t;
        }
        line += &format!(" end={}\n", self.main_us + self.start.elapsed().as_micros() as i64);
        let _ = std::io::stderr().write_all(line.as_bytes());
    }
}

pub fn unix_ns() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as i64).unwrap_or(0)
}

pub fn hex(b: &[u8]) -> String {
    const D: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(b.len() * 2);
    for x in b {
        s.push(D[(x >> 4) as usize] as char);
        s.push(D[(x & 15) as usize] as char);
    }
    s
}

pub fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

pub fn die(ctx: &str, e: impl std::fmt::Display) -> ! {
    let _ = writeln!(std::io::stderr(), "agent-memory: {ctx}: {e}");
    std::process::exit(1)
}

/// The 32-byte challenge to sign: from the argument (64 hex digits) or a fixed test value.
pub fn challenge(arg: Option<&String>) -> [u8; 32] {
    let mut c = [0x5au8; 32];
    if let Some(a) = arg {
        let v = unhex(a).filter(|v| v.len() == 32).unwrap_or_else(|| die("challenge", "need 64 hex digits"));
        c.copy_from_slice(&v);
    }
    c
}

pub fn out(line: &str) {
    let mut o = std::io::stdout().lock();
    let _ = o.write_all(line.as_bytes());
    let _ = o.write_all(b"\n");
}

/// Handle a keystore subcommand if argv[1] names one. Returns the exit code, or None to let the
/// light CLI run.
pub fn dispatch() -> Option<i32> {
    let args: Vec<String> = std::env::args().collect();
    let cmd = args.get(1)?.as_str();
    let rest = &args[2..];
    #[allow(unused_mut)]
    let mut t = Trace::start();
    let _ = rest;
    let code = match cmd {
        #[cfg(feature = "file")]
        c if c.starts_with("ks-") => filekeys::cli(c, rest, &mut t),
        #[cfg(any(feature = "keyring", feature = "keyring-crate"))]
        c if c.starts_with("kr-") => keyring::cli(c, rest, &mut t),
        #[cfg(any(feature = "ss-zbus", feature = "ss-dbus", feature = "ss-raw"))]
        c if c.starts_with("ss-") => ss::cli(c, rest, &mut t),
        #[cfg(feature = "tpm")]
        c if c.starts_with("tpm-") => tpm::cli(c, rest, &mut t),
        "--version" => {
            out("agent-memory spike-s5");
            0
        }
        _ => return None,
    };
    t.done();
    Some(code)
}

/// The S-1 light CLI's `main` (am-tls: AMP frame over TCP + TLS 1.3, rustls + ring, pinned key).
#[cfg(feature = "cli")]
pub fn cli_main() -> ! {
    use amc::{cli, config::Config, frame, tls_rustls};
    use std::sync::Arc;
    let mut t = cli::Trace::start();
    let cmd = cli::parse();
    let req = frame::client_request(cmd.op.method(), cli::request(&cmd), cli::token());
    let conf = Config::load();
    let addr = conf.addr("127.0.0.1:7443");
    let pin = conf.pin().unwrap_or_else(|| cli::die("agent-memory.json", "cert_sha256 missing or not 64 hex digits"));
    let tls = Arc::new(tls_rustls::client_config(pin, None));
    t.mark("args");
    let out = tls_rustls::call(&tls, &addr, conf.server_name(), &req, false, &mut t).unwrap_or_else(|e| cli::die(&addr, e));
    let code = cli::finish(&out.result);
    t.mark("print");
    t.done();
    std::process::exit(code)
}
