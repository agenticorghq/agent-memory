//! The offline spool and the server's lifecycle as the light CLI sees them: SC-6 (waiting), SC-7
//! (offline: spool, replay exactly once, with the client's own credential; a symlinked or
//! foreign-owned spool file is rejected), SC-8 (graceful shutdown under load loses no acknowledged
//! write) and the spool's limits. Durable (SQLite) backend where a server restarts.
#![forbid(unsafe_code)]

mod support;

use std::io::{Read, Write};
use std::os::unix::net::UnixListener;
use std::time::{Duration, Instant};

use agent_memory_cli::spool::{Spool, SpoolError};
use agent_memory_proto::frame;
use agent_memory_proto::v1;
use agent_memory_proto::v1::frame::Body;
use agent_memory_server::BackendChoice;
use support::*;

fn durable() -> World {
    World::start(Opts {
        backend: BackendChoice::Sqlite,
        tls: false,
        ..Opts::default()
    })
}

fn count(w: &World) -> String {
    let out = w.cli(&["list", "--mode", "count", "--format", "json"]);
    assert_eq!(out.code, 0, "{}", out.all());
    let at = out.out.find("\"total\":").unwrap_or_else(|| panic!("{}", out.out));
    out.out[at + 8..].chars().take_while(char::is_ascii_digit).collect()
}

#[test]
fn a_write_made_while_the_server_is_down_is_spooled_and_replayed_exactly_once() {
    let mut w = durable();
    w.init_agent("backend");
    w.stop();
    let t = Instant::now();
    let spooled = w.cli(&["remember", "The staging database is rebuilt every night at 02:00"]);
    assert!(
        t.elapsed() < Duration::from_millis(500),
        "a missing socket is offline at once: {:?}",
        t.elapsed()
    );
    assert_eq!(spooled.code, 0, "{}", spooled.all());
    assert!(spooled.out.starts_with("ok spooled sp-"), "{}", spooled.out);
    let json = w.cli(&["remember", "The nightly rebuild takes about twelve minutes", "--format", "json"]);
    assert_eq!(json.code, 0);
    assert!(
        json.out.contains("\"status\":\"spooled\"") && json.out.contains("server_offline"),
        "{}",
        json.out
    );
    // Reads and everything else fail fast with the fix.
    let read = w.cli(&["recall", "staging database"]);
    assert_eq!(read.code, 1, "{}", read.all());
    assert!(
        read.err.contains("unavailable") && read.err.contains("agentmemoryd serve"),
        "{}",
        read.err
    );
    let listed = w.cli(&["spool", "list"]);
    assert_eq!(listed.out.lines().count(), 2, "{}", listed.out);
    // Records are durable files `0600` in a `0700` maildir that holds no credential.
    let spool_dir = w.env.state_dir.join("spool");
    for sub in ["tmp", "new", "rejected"] {
        assert_eq!(agent_memory_platform::fs::mode_of(&spool_dir.join(sub)).unwrap(), 0o700);
    }
    for e in std::fs::read_dir(spool_dir.join("new")).unwrap().flatten() {
        assert_eq!(agent_memory_platform::fs::mode_of(&e.path()).unwrap(), 0o600);
        let bytes = std::fs::read(e.path()).unwrap();
        assert!(!bytes.windows(4).any(|w| w == b"amt_"), "no token in a spool record");
    }
    // The server returns; the next call of any kind replays both records, then exactly once.
    w.restart();
    let recall = w.cli(&["recall", "staging database rebuilt"]);
    assert_eq!(recall.code, 0, "{}", recall.all());
    assert_eq!(w.cli(&["spool", "list"]).out.trim(), "spool empty (0 rejected)");
    assert_eq!(count(&w), "2", "two writes, each applied once");
    // Replaying again changes nothing.
    assert_eq!(w.cli(&["spool", "flush"]).code, 0);
    assert_eq!(count(&w), "2");
}

#[test]
fn a_record_whose_call_had_already_reached_the_server_is_applied_once() {
    let mut w = durable();
    w.init_agent("backend");
    w.stop();
    assert!(w
        .cli(&["remember", "Only one of these may ever exist in the store"])
        .out
        .starts_with("ok spooled"));
    let sp = Spool::open(&w.env);
    let records = sp.list();
    assert_eq!(records.len(), 1);
    w.restart();
    // The original call frame "had been sent": apply the very same request, under the same
    // idempotency key, through the agent's own credential.
    let id = agent_memory_cli::identity::find_all(&w.repo).remove(0).1.unwrap();
    let dev = agent_memory_cli::keys::load_device(&w.env, &id.server_id, &id.agent_id)
        .unwrap()
        .unwrap();
    let targets = [agent_memory_cli::transport::Target::Unix(w.sock.clone())];
    let route = agent_memory_cli::client::Route {
        env: &w.env,
        server_id: &id.server_id,
        targets: &targets,
        timeout: Duration::from_secs(5),
    };
    let who = agent_memory_cli::client::Who::Device {
        agent_id: &id.agent_id,
        device_id: &dev.device_id,
        key: &dev.key,
    };
    let first = agent_memory_cli::client::call(&route, &who, &records[0].call.method, &records[0].call.request, None).unwrap();
    assert_eq!(first.result.code, 0);
    assert_eq!(count(&w), "1");
    let flushed = w.cli(&["spool", "flush"]);
    assert_eq!(flushed.code, 0, "{}", flushed.all());
    assert!(flushed.out.contains("replayed 1, 0 left"), "{}", flushed.out);
    assert_eq!(count(&w), "1", "the stored response was returned, nothing was written twice");
}

#[test]
fn a_symlinked_or_foreign_owned_spool_file_is_rejected_unread() {
    let mut w = durable();
    w.init_agent("backend");
    w.stop();
    assert!(w
        .cli(&["remember", "A legitimate spooled write that stays in the spool"])
        .out
        .starts_with("ok spooled"));
    let new = w.env.state_dir.join("spool/new");
    std::os::unix::fs::symlink("/etc/passwd", new.join("00000000000000000000000000.amp")).unwrap();
    let foreign = new.join("00000000000000000000000001.amp");
    std::fs::write(&foreign, b"not ours").unwrap();
    std::fs::set_permissions(&foreign, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    if agent_memory_platform::effective_uid() == 0 {
        std::os::unix::fs::chown(&foreign, Some(65534), Some(65534)).unwrap();
    } else {
        // Without root, a wide mode stands in for a foreign owner.
        std::fs::set_permissions(&foreign, std::os::unix::fs::PermissionsExt::from_mode(0o666)).unwrap();
    }
    let sp = Spool::open(&w.env);
    let records = sp.list();
    assert_eq!(records.len(), 1, "only the legitimate record is read");
    assert!(sp.rejected_count() >= 1);
    let rejected = w.env.state_dir.join("spool/rejected");
    assert!(rejected.join("00000000000000000000000000.amp.reason").exists());
    assert!(rejected.join("00000000000000000000000001.amp.reason").exists());
    assert!(!new.join("00000000000000000000000000.amp").exists() && !new.join("00000000000000000000000001.amp").exists());
    // Nothing was followed: /etc/passwd is untouched and unread (no record came from it).
    assert!(std::fs::read_to_string("/etc/passwd").unwrap().contains("root"));
}

#[test]
fn the_spool_has_limits_and_a_full_spool_says_so() {
    let w = durable();
    w.init_agent("backend");
    let sp = Spool::open(&w.env);
    let big = v1::SpooledCall {
        method: "agentmemory.v1.AgentMemory/Remember".into(),
        request: vec![0u8; 300 * 1024],
        agent: "agt_x".into(),
        ..Default::default()
    };
    assert!(matches!(sp.add(big, &w.env), Err(SpoolError::Full)), "a record is at most 256 KiB");
    let small = v1::SpooledCall {
        method: "agentmemory.v1.AgentMemory/Remember".into(),
        request: vec![1u8; 10],
        agent: "agt_x".into(),
        ..Default::default()
    };
    for _ in 0..1000 {
        sp.add(small.clone(), &w.env).unwrap();
    }
    assert!(matches!(sp.add(small, &w.env), Err(SpoolError::Full)), "at most 1,000 records");
}

/// A server that accepts, waits `lag`, then answers `HelloOk` and a result.
fn slow_server(path: &std::path::Path, lag: Duration) -> std::thread::JoinHandle<()> {
    let l = UnixListener::bind(path).unwrap();
    std::thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        let mut buf = [0u8; 4096];
        let _ = s.read(&mut buf);
        std::thread::sleep(lag);
        let mut out = Vec::new();
        frame::put(&mut out, 0, Body::HelloOk(v1::HelloOk::default()));
        frame::put(
            &mut out,
            1,
            Body::Result(v1::Result {
                rendered: b"ok slow server\n".to_vec(),
                exit: v1::ExitClass::Ok as i32,
                ..Default::default()
            }),
        );
        let _ = s.write_all(&out);
        std::thread::sleep(Duration::from_millis(200));
    })
}

#[test]
fn a_server_that_is_starting_answers_inside_the_two_second_wait_sc_6() {
    let root = temp_root("slow");
    let sock = root.join("slow.sock");
    let server = slow_server(&sock, Duration::from_millis(900));
    let mut env = agent_memory_cli::Env::isolated(&root.join("cli"), repo_dir(&root, "repo"));
    env.set("AGENT_MEMORY_SERVER", &format!("unix:{}", sock.display()));
    let out = run_cli(&env, &["hello"]);
    assert_eq!(out.code, 0, "{}", out.all());
    assert_eq!(out.out, "ok slow server\n");
    server.join().unwrap();
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn no_hello_ok_within_two_seconds_counts_as_offline() {
    let root = temp_root("mute");
    let sock = root.join("mute.sock");
    let server = slow_server(&sock, Duration::from_millis(3500));
    let mut env = agent_memory_cli::Env::isolated(&root.join("cli"), repo_dir(&root, "repo"));
    env.set("AGENT_MEMORY_SERVER", &format!("unix:{}", sock.display()));
    let t = Instant::now();
    let out = run_cli(&env, &["hello"]);
    assert_eq!(out.code, 1, "{}", out.all());
    assert!(out.err.contains("unavailable"), "{}", out.err);
    assert!(
        t.elapsed() >= Duration::from_millis(1900) && t.elapsed() < Duration::from_millis(3000),
        "{:?}",
        t.elapsed()
    );
    server.join().unwrap();
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_graceful_shutdown_under_load_loses_no_acknowledged_write_sc_8() {
    let mut w = durable();
    w.init_agent("backend");
    let env = w.env.clone();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let workers: Vec<_> = (0..4)
        .map(|t| {
            let (env, stop) = (env.clone(), stop.clone());
            std::thread::spawn(move || {
                let mut acked = Vec::new();
                let mut i = 0;
                while !stop.load(std::sync::atomic::Ordering::SeqCst) {
                    let out = run_cli(&env, &["remember", &format!("Load test memory number {i} from worker {t}")]);
                    if out.code == 0 && out.out.starts_with("ok m-") {
                        acked.push(out.written_ref());
                    }
                    i += 1;
                }
                acked
            })
        })
        .collect();
    std::thread::sleep(Duration::from_millis(600));
    w.stop();
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    let acked: Vec<String> = workers.into_iter().flat_map(|h| h.join().unwrap()).collect();
    assert!(acked.len() >= 10, "the load produced acknowledged writes: {}", acked.len());
    w.restart();
    // Every write the server acknowledged survived the shutdown (the spooled ones replay on the
    // next call, and are not counted as acknowledged here).
    for r in &acked {
        let got = w.cli(&["get", r]);
        assert_eq!(got.code, 0, "acknowledged {r} lost: {}", got.all());
        assert!(got.out.contains(r), "{}", got.out);
    }
    let total: usize = count(&w).parse().unwrap();
    assert!(total >= acked.len(), "{total} stored, {} acknowledged", acked.len());
}

#[test]
fn replay_keeps_a_record_on_a_transient_answer_and_rejects_only_a_permanent_one() {
    use prost::Message;
    let mut w = durable();
    w.init_agent("backend");
    w.stop();
    assert!(w.cli(&["remember", "A seed write"]).out.starts_with("ok spooled"));
    let sp = Spool::open(&w.env);
    let seed = sp.list().remove(0);
    let meta = v1::RememberRequest::decode(seed.call.request.as_slice()).unwrap().meta;
    sp.remove(&seed);
    // A forget of a ref that does not exist answers `not_found`: kept (the agent may be detached).
    let forget = v1::ForgetRequest {
        meta: meta.clone(),
        input: Some(v1::ForgetInput {
            target: Some(v1::forget_input::Target::Refs(v1::RefList {
                refs: vec!["m-ffffffffff".into()],
            })),
            ..Default::default()
        }),
    };
    let transient = v1::SpooledCall {
        method: "Forget".into(),
        request: forget.encode_to_vec(),
        idempotency_key: String::new(),
        ..seed.call.clone()
    };
    // A remember without text answers `invalid_input`: rejected.
    let invalid = v1::SpooledCall {
        request: v1::RememberRequest {
            meta,
            input: Some(v1::RememberInput::default()),
        }
        .encode_to_vec(),
        idempotency_key: String::new(),
        ..seed.call.clone()
    };
    let kept_id = sp.add(transient, &w.env).unwrap();
    sp.add(invalid, &w.env).unwrap();
    w.restart();
    let flushed = w.cli(&["spool", "flush"]);
    assert!(flushed.out.contains("replayed 0, 1 left"), "{}", flushed.all());
    let sp = Spool::open(&w.env);
    let left = sp.list();
    assert_eq!(left.len(), 1, "the not_found record is still spooled");
    assert_eq!(left[0].id, kept_id);
    assert_eq!(sp.rejected_count(), 1, "only the invalid_input record was rejected");
}
