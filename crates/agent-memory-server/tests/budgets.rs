//! SC-3 and server and CLI §11: the light CLI's size and per-call budgets, measured on the real
//! binary built with the `cli` profile (opt-level z, fat LTO, stripped).
//!
//! * stripped size at most 3 MB;
//! * exec to exit, over the Unix socket and over loopback TLS, about 500 runs each, against a
//!   server that answers at once (a stub speaking the AMP frame with the real TLS identity), so
//!   the number is the CLI's own overhead: p50 at most 3 ms, p95 at most 6 ms;
//! * peak memory at most 10 MB.
//!
//! It builds in release mode, so it is ignored by default:
//! `cargo test -p agent-memory-server --test budgets -- --ignored --nocapture`.
#![forbid(unsafe_code)]

mod support;

use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use agent_memory_proto::frame::{self, Reader};
use agent_memory_proto::v1;
use agent_memory_proto::v1::frame::Body;
use agent_memory_server::identity::ServerIdentity;
use agent_memory_server::tls_io;
use support::*;

const RUNS: usize = 500;

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn build_cli() -> PathBuf {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let status = Command::new(cargo)
        .args(["build", "--profile", "cli", "-p", "agent-memory"])
        .current_dir(workspace_root())
        .status()
        .expect("cargo build");
    assert!(status.success());
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| workspace_root().join("target"));
    target.join("cli").join("agent-memory")
}

/// Answers every connection the way a server that costs nothing would: `HelloOk`, then a `Result`
/// for each call.
fn serve_frames<R: std::io::Read, W: std::io::Write>(r: R, mut w: W, server_id: &str) {
    let mut reader = Reader::new(r);
    if reader.read_preface().is_err() {
        return;
    }
    while let Ok(Some(f)) = reader.next() {
        let mut out = Vec::new();
        match f.body {
            Some(Body::Hello(_)) => frame::put(
                &mut out,
                0,
                Body::HelloOk(v1::HelloOk {
                    output: Some(v1::HelloOutput {
                        server_id: server_id.into(),
                        protocol_major: 1,
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
            ),
            Some(Body::Call(_)) => frame::put(
                &mut out,
                f.id,
                Body::Result(v1::Result {
                    rendered: b"ok\n".to_vec(),
                    exit: v1::ExitClass::Ok as i32,
                    ..Default::default()
                }),
            ),
            _ => {}
        }
        if !out.is_empty() && (w.write_all(&out).is_err() || w.flush().is_err()) {
            return;
        }
    }
}

fn percentile(sorted: &[Duration], p: f64) -> Duration {
    sorted[((sorted.len() as f64 * p) as usize).min(sorted.len() - 1)]
}

fn measure(mut run: impl FnMut() -> Duration) -> (Duration, Duration, Duration) {
    for _ in 0..30 {
        run();
    }
    let mut samples: Vec<Duration> = (0..RUNS).map(|_| run()).collect();
    samples.sort();
    (percentile(&samples, 0.5), percentile(&samples, 0.95), samples[0])
}

#[test]
#[ignore = "builds the CLI in release mode and takes a while; run it on purpose"]
fn the_light_cli_meets_its_size_and_latency_budgets() {
    let bin = build_cli();
    let size = std::fs::metadata(&bin).unwrap().len();
    println!("size: {size} bytes stripped ({:.2} MB)", size as f64 / 1e6);
    assert!(size <= 3_000_000, "the stripped light CLI is at most 3 MB: {size}");

    let w = World::new();
    let home = w.root.join("budget-home");
    let repo = repo_dir(&home, "repo");
    for d in ["config", "state", "run"] {
        std::fs::create_dir_all(home.join(d)).unwrap();
    }
    // World issued its owner key to the in-process CLI. Give this disposable home
    // the same config at the path the real binary resolves from XDG_CONFIG_HOME.
    std::fs::rename(&w.env.config_dir, home.join("config/agent-memory")).unwrap();
    std::fs::set_permissions(home.join("run"), std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let command = |args: &[&str], server: Option<(&str, &str)>| {
        let mut c = Command::new(&bin);
        c.args(args)
            .current_dir(&repo)
            .env_clear()
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", home.join("config"))
            .env("XDG_STATE_HOME", home.join("state"))
            .env("XDG_RUNTIME_DIR", home.join("run"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some((url, pin)) = server {
            c.env("AGENT_MEMORY_SERVER", url).env("AGENT_MEMORY_SERVER_PIN", pin);
        }
        c
    };
    // The real server: enroll an agent with the binary itself, and cache a token.
    let real = (format!("unix:{}", w.sock.display()), String::new());
    let status = command(&["init", "backend", "--server", &real.0, "--no-wait"], None)
        .status()
        .unwrap();
    assert!(status.success(), "init through the binary");
    let status = command(&["remember", "Budget measurements need a cached token"], Some((&real.0, "")))
        .status()
        .unwrap();
    assert!(status.success());

    // The stub: the same TLS identity and server id, answering at once.
    let identity = ServerIdentity::load(&w.layout).unwrap();
    let stub_sock = w.root.join("stub.sock");
    let listener = UnixListener::bind(&stub_sock).unwrap();
    let sid = identity.server_id.clone();
    std::thread::spawn(move || {
        for s in listener.incoming().flatten() {
            let sid = sid.clone();
            std::thread::spawn(move || {
                let r = s.try_clone().unwrap();
                serve_frames(r, s, &sid);
            });
        }
    });
    let tcp = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let tls_port = tcp.local_addr().unwrap().port();
    let config = identity.tls_config().unwrap();
    let sid = identity.server_id.clone();
    std::thread::spawn(move || {
        for s in tcp.incoming().flatten() {
            let (config, sid) = (config.clone(), sid.clone());
            std::thread::spawn(move || {
                if let Ok(a) = tls_io::accept(s, config, Duration::from_secs(2)) {
                    serve_frames(a.read, a.write, &sid);
                }
            });
        }
    });
    let pin = identity.pins().join(",");

    // The floor: a process that starts and exits (`--version` touches no network).
    let (f50, f95, _) = measure(|| {
        let t = Instant::now();
        assert!(command(&["--version"], None).status().unwrap().success());
        t.elapsed()
    });
    let unix_url = format!("unix:{}", stub_sock.display());
    let tls_url = format!("tls://127.0.0.1:{tls_port}");
    let (u50, u95, umin) = measure(|| {
        let t = Instant::now();
        assert!(command(&["recall", "deploy steps"], Some((&unix_url, &pin)))
            .status()
            .unwrap()
            .success());
        t.elapsed()
    });
    let (t50, t95, tmin) = measure(|| {
        let t = Instant::now();
        assert!(command(&["recall", "deploy steps"], Some((&tls_url, &pin)))
            .status()
            .unwrap()
            .success());
        t.elapsed()
    });
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    println!("exec floor (--version): p50 {:.2} ms, p95 {:.2} ms", ms(f50), ms(f95));
    println!(
        "unix socket:            p50 {:.2} ms, p95 {:.2} ms (min {:.2})",
        ms(u50),
        ms(u95),
        ms(umin)
    );
    println!(
        "loopback TLS:           p50 {:.2} ms, p95 {:.2} ms (min {:.2})",
        ms(t50),
        ms(t95),
        ms(tmin)
    );

    // Peak memory, where /usr/bin/time exists.
    if Path::new("/usr/bin/time").exists() {
        let out = Command::new("/usr/bin/time")
            .args(["-f", "%M", bin.to_str().unwrap(), "recall", "deploy steps"])
            .current_dir(&repo)
            .env_clear()
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", home.join("config"))
            .env("XDG_STATE_HOME", home.join("state"))
            .env("XDG_RUNTIME_DIR", home.join("run"))
            .env("AGENT_MEMORY_SERVER", &tls_url)
            .env("AGENT_MEMORY_SERVER_PIN", &pin)
            .output()
            .unwrap();
        let kb: u64 = String::from_utf8_lossy(&out.stderr)
            .lines()
            .last()
            .and_then(|l| l.trim().parse().ok())
            .unwrap_or(0);
        println!("peak memory over TLS:   {kb} KiB");
        assert!(kb > 0 && kb <= 10_000, "peak memory at most 10 MB: {kb} KiB");
    }
    assert!(
        u50 <= Duration::from_millis(3) && u95 <= Duration::from_millis(6),
        "the Unix socket budget: p50 {u50:?}, p95 {u95:?}"
    );
    assert!(
        t50 <= Duration::from_millis(3) && t95 <= Duration::from_millis(6),
        "the loopback TLS budget: p50 {t50:?}, p95 {t95:?}"
    );
}
