//! AC-3 (the same identity file on a second machine, `wrong_server`) and the device-code flow of
//! access §6.3 when enrollment is not automatic: the code is printed, an admin approves or denies
//! it, `enroll poll` proves possession of the key.
#![forbid(unsafe_code)]

mod support;

use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent_memory_cli::{Env, Io};
use support::*;

#[derive(Clone, Default)]
struct Shared(Arc<Mutex<Vec<u8>>>);

impl Write for Shared {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Shared {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

/// Runs the CLI on a thread, its output visible while it runs.
fn spawn_cli(env: Env, args: Vec<String>) -> (std::thread::JoinHandle<i32>, Shared, Shared) {
    let (out, err) = (Shared::default(), Shared::default());
    let (o, e) = (out.clone(), err.clone());
    let h = std::thread::spawn(move || {
        let (mut o, mut e) = (o, e);
        let mut input: &[u8] = b"";
        let mut io = Io {
            out: &mut o,
            err: &mut e,
            input: &mut input,
        };
        agent_memory_cli::run(&env, args, &mut io)
    });
    (h, out, err)
}

fn wait_for(shared: &Shared, needle: &str) -> String {
    let t = Instant::now();
    loop {
        let text = shared.text();
        if let Some(at) = text.find(needle) {
            return text[at + needle.len()..].split_whitespace().next().unwrap_or_default().to_string();
        }
        assert!(t.elapsed() < Duration::from_secs(10), "no {needle:?} in {text:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn the_same_identity_file_on_a_second_machine_reads_the_same_memory_ac_3() {
    let w = World::new();
    w.init_agent("backend");
    let wrote = w.cli(&["remember", "The invoice export job runs every night at 02:15"]);
    assert_eq!(wrote.code, 0);
    // A second machine: its own keystore, state and runtime directory; the repository (and so the
    // identity file) comes with the clone.
    let machine2 = temp_root("m2");
    let mut env2 = Env::isolated(&machine2, w.repo.clone());
    env2.default_socket = w.sock.clone();
    let before = run_cli(&env2, &["recall", "invoice export"]);
    assert_eq!(before.code, 1, "{}", before.all());
    assert!(
        before.err.contains("unauthenticated") && before.err.contains("agent-memory login"),
        "{}",
        before.err
    );
    // The second machine holds no admin key: the admin approves its code.
    let (login, out, _err) = spawn_cli(env2.clone(), vec!["login".into()]);
    let code = wait_for(&out, "enrollment approve ");
    assert_eq!(w.cli(&["enrollment", "approve", &code]).code, 0);
    assert_eq!(login.join().unwrap(), 0, "{}", out.text());
    let after = run_cli(&env2, &["recall", "invoice export"]);
    assert_eq!(after.code, 0, "{}", after.all());
    assert!(after.out.contains("invoice export job"), "same agent, same memory: {}", after.out);
    assert_eq!(w.running().gateway.auth.devices(None).len(), 2, "two devices of one agent");
    // A file whose server.id differs from the server's: wrong_server, and nothing is written.
    let clone = repo_dir(&w.root, "clone");
    let src = w.repo.join(".agents/agent-memory/backend");
    let dst = clone.join(".agents/agent-memory/backend");
    std::fs::create_dir_all(&dst).unwrap();
    let text = std::fs::read_to_string(src.join("agent-memory.json"))
        .unwrap()
        .replace(&w.server_id, "srv_01zzzzzzzzzzzzzzzzzzzzzzzz");
    std::fs::write(dst.join("agent-memory.json"), text).unwrap();
    let mut env3 = Env::isolated(&temp_root("m3"), clone);
    env3.default_socket = w.sock.clone();
    let wrong = run_cli(&env3, &["login"]);
    assert_eq!(wrong.code, 1, "{}", wrong.all());
    assert!(wrong.err.contains("wrong_server"), "{}", wrong.err);
    let _ = std::fs::remove_dir_all(machine2);
}

#[test]
fn an_admin_approves_or_denies_a_device_code_and_the_poll_proves_the_key() {
    // No owner admin key on the CLI's machine: every request waits for an admin.
    let w = World::start(Opts {
        admin: true,
        ..Opts::default()
    });
    // The agent's machine holds no admin key (a second config directory); the admin's does.
    let mut env = w.env.clone();
    env.config_dir = w.root.join("nokeys");
    env.state_dir = w.root.join("nokeys-state");
    // Approve.
    let (init, out, _err) = spawn_cli(
        env.clone(),
        vec!["init".into(), "backend".into(), "--name".into(), "Backend agent".into()],
    );
    let code = wait_for(&out, "enrollment approve ");
    assert_eq!(code.len(), 9, "a user code like WDJB-MJHT: {code}");
    let pending = w.cli(&["enrollment", "list"]);
    assert_eq!(pending.code, 0, "{}", pending.all());
    assert!(pending.out.contains("enr_"), "{}", pending.out);
    assert_eq!(
        w.cli(&["enrollment", "approve", "ZZZZ-ZZZZ"]).code,
        1,
        "a wrong code approves nothing"
    );
    // A leaked code alone enrolls nothing: the poll needs the key's signature (the CLI's own poll
    // carries it; an anonymous poll with a bad signature is refused).
    let approve = w.cli(&["enrollment", "approve", &code]);
    assert_eq!(approve.code, 0, "{}", approve.all());
    assert_eq!(init.join().unwrap(), 0);
    assert!(w.repo.join(".agents/agent-memory/backend/agent-memory.json").exists());
    let wrote = run_cli(&env, &["remember", "Enrolled by an admin, with a device code"]);
    assert_eq!(wrote.code, 0, "{}", wrote.all());
    // A code is single use.
    assert_eq!(w.cli(&["enrollment", "approve", &code]).code, 1);
    // Deny.
    let (init2, out2, err2) = spawn_cli(env.clone(), vec!["init".into(), "denied-one".into()]);
    let code2 = wait_for(&out2, "enrollment approve ");
    assert_eq!(w.cli(&["enrollment", "deny", &code2]).code, 0);
    assert_eq!(init2.join().unwrap(), 1);
    assert!(err2.text().contains("denied"), "{}", err2.text());
    assert!(!w.repo.join(".agents/agent-memory/denied-one").exists());
    // The audit records who approved and how.
    let log = w.audit();
    assert!(log.contains("enroll_approved") && log.contains("enroll_denied"), "{log}");
    assert!(
        !log.contains("enroll_auto"),
        "an admin approved these, not the owner key itself: {log}"
    );
}

#[test]
fn an_enroll_poll_without_the_keys_signature_never_returns_a_device() {
    use agent_memory_proto::v1;
    let w = World::start(Opts {
        admin: false,
        ..Opts::default()
    });
    let (init, out, _err) = spawn_cli(w.env.clone(), vec!["init".into(), "pending-one".into()]);
    let _ = wait_for(&out, "enrollment approve ");
    let enrollment = w.running().gateway.auth.pending_enrollments().remove(0);
    let mut c = Raw::connect(&w.sock);
    let poll = |sig: Vec<u8>| {
        request(
            v1::RequestMeta::default(),
            &v1::EnrollPollInput {
                enrollment_id: enrollment.id.clone(),
                signature: sig,
            },
        )
    };
    c.send(&[preface(), hello(None)].concat());
    for (id, sig) in [(1u64, vec![0u8; 64]), (2, vec![]), (3, vec![1u8; 70])] {
        c.send(&call_frame(id, &method("EnrollPoll"), poll(sig)));
    }
    let mut seen = 0;
    while seen < 3 {
        let f = c.recv(Duration::from_secs(3)).expect("results");
        if let Some(agent_memory_proto::v1::frame::Body::Result(r)) = &f.body {
            assert_eq!(r.code, v1::ErrorCode::Unauthenticated as i32, "id {}", f.id);
            seen += 1;
        }
    }
    // Let the pending init finish by approving it, so the thread ends.
    w.running().gateway.auth.deny_enrollment(&enrollment.id, "test").unwrap();
    assert_eq!(init.join().unwrap(), 1);
}

#[test]
fn five_wrong_codes_lock_approvals_for_five_minutes_ac_6() {
    let w = World::start(Opts {
        virtual_clock: true,
        ..Opts::default()
    });
    let mut env = w.env.clone();
    env.config_dir = w.root.join("nokeys");
    env.state_dir = w.root.join("nokeys-state");
    let (init, out, _err) = spawn_cli(env, vec!["init".into(), "locked".into()]);
    let code = wait_for(&out, "enrollment approve ");
    for i in 0..5 {
        let r = w.cli(&["enrollment", "approve", &format!("ZZZZ-ZZ{i}Z")]);
        assert_eq!(r.code, 1, "{}", r.all());
    }
    // The right code is refused while locked.
    let locked = w.cli(&["enrollment", "approve", &code]);
    assert_eq!(locked.code, 1, "{}", locked.all());
    assert!(locked.err.contains("busy") && locked.err.contains("five wrong"), "{}", locked.err);
    assert!(w.audit().contains("enroll_locked"), "{}", w.audit());
    // After five minutes it works (the enrollment itself lives ten).
    w.virtual_clock.as_ref().unwrap().advance(5 * 60 * 1000 + 1).unwrap();
    let ok = w.cli(&["enrollment", "approve", &code]);
    assert_eq!(ok.code, 0, "{}", ok.all());
    assert_eq!(init.join().unwrap(), 0);
    assert_eq!(w.running().gateway.auth.devices(None).len(), 1);
}
